import AVFoundation
import VideoToolbox
import XCTest

/// A small video whose every frame says its own number and whose sound says which part it is of.
enum FilmSample {
    static let width = 320
    static let height = 192
    static let rate: Int32 = 30
    static let soundRate = 48_000.0
    private static let columns = 8

    struct Tone {
        var hertz: Double
        /// In seconds.
        var until: Double
    }

    static func write(
        to target: URL, frames: Int, fullEvery: Int, reorders: Bool = false, high: Bool = false, tones: [Tone] = [],
        taken: String? = nil
    ) async throws {
        let writer = try AVAssetWriter(outputURL: target, fileType: target.pathExtension == "mov" ? .mov : .mp4)
        if let taken {
            let date = AVMutableMetadataItem()
            date.identifier = .commonIdentifierCreationDate
            date.value = taken as NSString
            writer.metadata = [date]
        }
        var pressed: [String: Any] = [
            AVVideoAverageBitRateKey: 4_000_000,
            AVVideoMaxKeyFrameIntervalKey: fullEvery,
            AVVideoAllowFrameReorderingKey: reorders,
        ]
        if high { pressed[AVVideoProfileLevelKey] = kVTProfileLevel_HEVC_Main10_AutoLevel as String }
        let pictures = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: high ? AVVideoCodecType.hevc : AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
            AVVideoColorPropertiesKey: high ? highColours : plainColours,
            AVVideoCompressionPropertiesKey: pressed,
        ])
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: pictures, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String:
                high ? kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange : kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: width,
            kCVPixelBufferHeightKey as String: height,
        ])
        writer.add(pictures)
        let sounds = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: soundRate,
            AVNumberOfChannelsKey: 1,
            AVEncoderBitRateKey: 96_000,
        ])
        if !tones.isEmpty { writer.add(sounds) }
        XCTAssertTrue(writer.startWriting())
        writer.startSession(atSourceTime: .zero)
        var frame = 0
        var heard = 0
        let total = tones.isEmpty ? 0 : Int(Double(frames) / Double(rate) * soundRate)
        while frame < frames || heard < total {
            if frame < frames, pictures.isReadyForMoreMediaData, let pool = adaptor.pixelBufferPool {
                adaptor.append(try high ? highPicture(frame, pool) : picture(frame, pool), withPresentationTime: CMTime(value: Int64(frame), timescale: rate))
                frame += 1
                if frame == frames { pictures.markAsFinished() }
            } else if heard < total, sounds.isReadyForMoreMediaData {
                let count = min(4_800, total - heard)
                sounds.append(try sound(from: heard, count, tones))
                heard += count
                if heard == total { sounds.markAsFinished() }
            } else {
                try await Task.sleep(for: .milliseconds(2))
            }
        }
        await writer.finishWriting()
        XCTAssertEqual(writer.status, .completed, "\(String(describing: writer.error))")
    }

    private static let plainColours = [
        AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
        AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
        AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
    ]
    private static let highColours = [
        AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_2020,
        AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_2100_HLG,
        AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_2020,
    ]

    /// The same count in ten bits, all of it grey.
    private static func highPicture(_ frame: Int, _ pool: CVPixelBufferPool) throws -> CVPixelBuffer {
        var made: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made)
        let buffer = try XCTUnwrap(made)
        CVPixelBufferLockBaseAddress(buffer, [])
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        for plane in 0..<2 {
            let base = try XCTUnwrap(CVPixelBufferGetBaseAddressOfPlane(buffer, plane))
            for row in 0..<CVPixelBufferGetHeightOfPlane(buffer, plane) {
                let line = base.advanced(by: row * CVPixelBufferGetBytesPerRowOfPlane(buffer, plane))
                    .assumingMemoryBound(to: UInt16.self)
                for column in 0..<width {
                    let level: UInt16 = frame >> (column * columns / width) & 1 == 1 ? 900 : 80
                    line[column] = (plane == 1 ? 512 : row < height / 2 ? level : 500) << 6
                }
            }
        }
        return buffer
    }

    /// The top half counts in black and white; the bottom half holds four colours.
    private static func picture(_ frame: Int, _ pool: CVPixelBufferPool) throws -> CVPixelBuffer {
        var made: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made)
        let buffer = try XCTUnwrap(made)
        CVPixelBufferLockBaseAddress(buffer, [])
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        let base = try XCTUnwrap(CVPixelBufferGetBaseAddress(buffer)).assumingMemoryBound(to: UInt8.self)
        let colours: [[UInt8]] = [[60, 90, 190], [80, 170, 70], [190, 110, 60], [150, 150, 150]]
        for row in 0..<height {
            let line = base.advanced(by: row * CVPixelBufferGetBytesPerRow(buffer))
            for column in 0..<width {
                let level: UInt8 = frame >> (column * columns / width) & 1 == 1 ? 235 : 20
                let pixel = row < height / 2 ? [level, level, level] : colours[column * 4 / width]
                for channel in 0..<3 { line[column * 4 + channel] = pixel[channel] }
                line[column * 4 + 3] = 255
            }
        }
        return buffer
    }

    private static func sound(from first: Int, _ count: Int, _ tones: [Tone]) throws -> CMSampleBuffer {
        let levels = (first..<first + count).map { at in
            let time = Double(at) / soundRate
            let tone = tones.first { time < $0.until } ?? tones[tones.count - 1]
            return Int16(12_000 * sin(2 * .pi * tone.hertz * time))
        }
        var told = AudioStreamBasicDescription(
            mSampleRate: soundRate, mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
            mBytesPerPacket: 2, mFramesPerPacket: 1, mBytesPerFrame: 2, mChannelsPerFrame: 1, mBitsPerChannel: 16,
            mReserved: 0
        )
        var format: CMAudioFormatDescription?
        CMAudioFormatDescriptionCreate(
            allocator: nil, asbd: &told, layoutSize: 0, layout: nil, magicCookieSize: 0, magicCookie: nil,
            extensions: nil, formatDescriptionOut: &format
        )
        var block: CMBlockBuffer?
        CMBlockBufferCreateWithMemoryBlock(
            allocator: nil, memoryBlock: nil, blockLength: count * 2, blockAllocator: nil, customBlockSource: nil,
            offsetToData: 0, dataLength: count * 2, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block
        )
        let bytes = try XCTUnwrap(block)
        levels.withUnsafeBytes { raw in
            _ = CMBlockBufferReplaceDataBytes(
                with: raw.baseAddress!, blockBuffer: bytes, offsetIntoDestination: 0, dataLength: count * 2
            )
        }
        var sample: CMSampleBuffer?
        CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: nil, dataBuffer: bytes, formatDescription: try XCTUnwrap(format), sampleCount: count,
            presentationTimeStamp: CMTime(value: Int64(first), timescale: Int32(soundRate)), packetDescriptions: nil,
            sampleBufferOut: &sample
        )
        return try XCTUnwrap(sample)
    }

    /// A copy of the file whose edit lists and lengths hide nothing, so a reader is handed every sample it holds.
    static func bared(_ file: URL) throws -> URL {
        var bytes = try Data(contentsOf: file)
        for list in places("elst", in: bytes) {
            XCTAssertEqual(bytes[list], 0, "an edit list of the plain kind")
            write(1, at: list + 4, in: &bytes)
            write(long, at: list + 8, in: &bytes)
            write(0, at: list + 12, in: &bytes)
            write(0x1_0000, at: list + 16, in: &bytes)
        }
        for (name, length) in [("mvhd", 16), ("tkhd", 20)] {
            for box in places(name, in: bytes) {
                XCTAssertEqual(bytes[box], 0, "a \(name) of the plain kind")
                write(long, at: box + length, in: &bytes)
            }
        }
        let bare = file.deletingLastPathComponent().appendingPathComponent("bare-\(UUID().uuidString).\(file.pathExtension)")
        try bytes.write(to: bare)
        return bare
    }

    private static let long: UInt32 = 1_000_000

    private static func write(_ value: UInt32, at place: Int, in bytes: inout Data) {
        withUnsafeBytes(of: value.bigEndian) { bytes.replaceSubrange(place..<place + 4, with: $0) }
    }

    private static func number(at place: Int, in bytes: Data) -> Int {
        bytes[place..<place + 4].reduce(0) { $0 << 8 | Int($1) }
    }

    /// Where the contents of each box of this name begin.
    private static func places(_ name: String, in bytes: Data) -> [Int] {
        var found: [Int] = []
        var from = bytes.startIndex
        while let next = bytes.range(of: Data(name.utf8), in: from..<bytes.endIndex) {
            found.append(next.upperBound)
            from = next.upperBound
        }
        return found
    }

    /// The file's outermost boxes, by name.
    static func boxes(_ file: URL) throws -> [(name: String, bytes: Data)] {
        let bytes = try Data(contentsOf: file)
        var found: [(name: String, bytes: Data)] = []
        var at = 0
        while at + 8 <= bytes.count {
            let short = number(at: at, in: bytes)
            let name = String(decoding: bytes[at + 4..<at + 8], as: UTF8.self)
            let long = short == 1 ? number(at: at + 8, in: bytes) << 32 | number(at: at + 12, in: bytes) : short
            let end = short == 0 ? bytes.count : at + long
            found.append((name, bytes[at + (short == 1 ? 16 : 8)..<end]))
            at = end
        }
        return found
    }

    /// How many samples the file says it holds of one kind: "vide" or "soun".
    static func count(_ kind: String, in file: URL) throws -> Int {
        let bytes = try Data(contentsOf: file)
        let handler = places("hdlr", in: bytes).first { bytes[$0 + 8..<$0 + 12] == Data(kind.utf8) }
        guard let handler, let sizes = places("stsz", in: bytes).first(where: { $0 > handler }) else { return 0 }
        return number(at: sizes + 8, in: bytes)
    }

    static func buffers(_ file: URL) async throws -> [CVPixelBuffer] {
        let settings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
        return try await samples(file, .video, settings).compactMap { CMSampleBufferGetImageBuffer($0) }
    }

    /// The numbers the frames say of themselves.
    static func numbers(_ file: URL) async throws -> [Int] {
        try await buffers(file).map { buffer in
            CVPixelBufferLockBaseAddress(buffer, .readOnly)
            defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
            let base = CVPixelBufferGetBaseAddress(buffer)!.assumingMemoryBound(to: UInt8.self)
            let wide = CVPixelBufferGetWidth(buffer)
            let line = base.advanced(by: CVPixelBufferGetHeight(buffer) / 4 * CVPixelBufferGetBytesPerRow(buffer))
            return (0..<columns).reduce(0) { sum, bit in
                sum + (line[(wide * (bit * 2 + 1) / (columns * 2)) * 4 + 1] > 128 ? 1 << bit : 0)
            }
        }
    }

    static func levels(_ file: URL) async throws -> Levels {
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false,
        ]
        let read = try await samples(file, .audio, settings)
        let told = read.first.flatMap(CMSampleBufferGetFormatDescription)?.audioStreamBasicDescription
        let rate = try XCTUnwrap(told?.mSampleRate)
        XCTAssertEqual(told?.mChannelsPerFrame, 1)
        let all = read.flatMap { sample -> [Double] in
            guard let block = CMSampleBufferGetDataBuffer(sample) else { return [] }
            var levels = [Int16](repeating: 0, count: CMBlockBufferGetDataLength(block) / 2)
            levels.withUnsafeMutableBytes { raw in
                _ = CMBlockBufferCopyDataBytes(
                    block, atOffset: 0, dataLength: raw.count, destination: raw.baseAddress!
                )
            }
            return levels.map { Double($0) / 12_000 }
        }
        return Levels(all: all, rate: rate)
    }

    struct Levels {
        let all: [Double]
        let rate: Double
    }

    /// How loud a tone is at its loudest, as a share of the sample's own, over windows of 20 ms.
    static func loudest(_ hertz: Double, in sound: Levels) -> Double {
        let levels = sound.all
        let window = Int(sound.rate / 50)
        return stride(from: 0, to: max(levels.count - window, 1), by: window / 4).reduce(0) { most, first in
            var across = 0.0
            var down = 0.0
            for at in first..<min(first + window, levels.count) {
                let turn = 2 * Double.pi * hertz * Double(at) / sound.rate
                across += levels[at] * cos(turn)
                down += levels[at] * sin(turn)
            }
            return max(most, (across * across + down * down).squareRoot() * 2 / Double(window))
        }
    }

    /// The samples as the file holds them, still encoded.
    static func packets(_ file: URL, _ kind: AVMediaType) async throws -> [Data] {
        try await samples(file, kind, nil).compactMap { sample in
            guard let block = CMSampleBufferGetDataBuffer(sample) else { return nil }
            var bytes = Data(count: CMBlockBufferGetDataLength(block))
            bytes.withUnsafeMutableBytes { raw in
                _ = CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: raw.count, destination: raw.baseAddress!)
            }
            return bytes
        }
    }

    private static func samples(_ file: URL, _ kind: AVMediaType, _ settings: [String: Any]?) async throws -> [CMSampleBuffer] {
        let asset = AVURLAsset(url: file)
        guard let track = try await asset.loadTracks(withMediaType: kind).first else { return [] }
        let reader = try AVAssetReader(asset: asset)
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: settings)
        reader.add(output)
        XCTAssertTrue(reader.startReading())
        var found: [CMSampleBuffer] = []
        while let sample = output.copyNextSampleBuffer() { found.append(sample) }
        XCTAssertEqual(reader.status, .completed, "\(String(describing: reader.error))")
        return found
    }
}
