import AVFoundation
import UIKit

/// Writes the new video beside the original. Its frames are copied when nothing that was cut would stay among
/// them, and encoded once when it would, or when they change.
enum FilmRenderer {
    enum Failure: Error { case unreadable, storageFull, failed, interrupted }

    private static let mostRestarts = 20

    /// How the new video ends: by the name the core gave it.
    static func ending(_ edit: Centraid_Core_V1_ShellRenderEdit) -> String {
        edit.name.lowercased().hasSuffix(".mov") ? "mov" : "mp4"
    }

    static func write(
        _ edit: Centraid_Core_V1_ShellRenderEdit, to target: URL, progress: @escaping @Sendable (UInt32) -> Void
    ) async throws {
        guard let asset = await original(edit), let facts = try? await FilmFacts.read(asset) else {
            throw Failure.unreadable
        }
        let film = try await Film(asset, facts, edit)
        try await film.checkRoom(at: target)
        var restarts = 0
        while true {
            do {
                if edit.copyFrames, let kept = try await film.copied() {
                    try await FilmCopy.write(film, kept, to: target, progress: progress)
                } else {
                    try await encode(film, edit, to: target, progress: progress)
                }
                return
            } catch Failure.interrupted where restarts < mostRestarts {
                restarts += 1
                try? FileManager.default.removeItem(at: target)
                try await foreground()
            }
        }
    }

    /// A stop that leaving the app caused; the work starts again when the member is back.
    static func stopped(_ error: Error?) -> Failure {
        guard let error = error as NSError? else { return .failed }
        if error.domain == AVFoundationErrorDomain {
            switch AVError.Code(rawValue: error.code) {
            case .operationInterrupted?, .sessionWasInterrupted?, .mediaServicesWereReset?: return .interrupted
            case .diskFull?: return .storageFull
            default: break
            }
        }
        return EffectReason.ofWrite(error, otherwise: "") == EffectReason.storageFull ? .storageFull : .failed
    }

    @MainActor private static func foreground() async throws {
        let back = NotificationCenter.default.notifications(named: UIApplication.didBecomeActiveNotification)
        guard UIApplication.shared.applicationState != .active else { return }
        for await _ in back.map({ _ in true }) { break }
        try Task.checkCancellation()
    }

    private static func original(_ edit: Centraid_Core_V1_ShellRenderEdit) async -> AVAsset? {
        guard edit.osRef.isEmpty else {
            guard let item = PhotoEditRenderer.asset(edit.osRef) else { return nil }
            return await FilmSource.asset(of: item)
        }
        return MediaPlayback.localAsset(URL(fileURLWithPath: edit.path), mediaType: edit.mediaType)
    }

    private static func encode(
        _ film: Film, _ edit: Centraid_Core_V1_ShellRenderEdit, to target: URL,
        progress: @escaping @Sendable (UInt32) -> Void
    ) async throws {
        let (cut, track) = try film.composed()
        let facts = film.facts
        let plan = PhotoEditPlan(edit)
        let finished = edit.outWidth > 0 && edit.outHeight > 0
            ? PhotoEditPlan.Pixels(width: Int(edit.outWidth), height: Int(edit.outHeight))
            : plan.saved(facts.upright, video: true)
        let placed = facts.standing.concatenating(plan.placement(facts.upright, onto: finished))
        let colours = PhotoColours(edit.colours)
        var timed = facts
        timed.track = track.trackID
        let pictures = colours.unchanged
            ? AVMutableVideoComposition.film(timed, size: finished.size, placed: placed, over: track)
            : AVMutableVideoComposition.film(
                timed, size: finished.size, look: FilmLook(track: track.trackID, placed: placed, colours: colours)
            )
        let modern = facts.highDynamicRange || facts.codec == .hevc
        let preset = modern ? AVAssetExportPresetHEVCHighestQuality : AVAssetExportPresetHighestQuality
        guard let session = AVAssetExportSession(asset: cut, presetName: preset) else { throw Failure.failed }
        session.outputURL = target
        session.outputFileType = ending(edit) == "mov" ? .mov : .mp4
        session.videoComposition = pictures
        if !film.whole { session.audioMix = mixed(cut) }
        session.metadata = film.metadata
        let running = Running(session: session)
        let watch = Task {
            while !Task.isCancelled {
                progress(UInt32((min(max(running.session.progress, 0), 1) * 1_000).rounded(.down)))
                try await Task.sleep(for: .milliseconds(250))
            }
        }
        defer { watch.cancel() }
        await withTaskCancellationHandler {
            await running.session.export()
        } onCancel: {
            running.session.cancelExport()
        }
        try Task.checkCancellation()
        guard running.session.status == .completed else { throw stopped(running.session.error) }
    }

    /// A mix that changes nothing. Without one the session copies the sound's packets, and the first and last of them
    /// hold sound from outside the cut.
    private static func mixed(_ cut: AVMutableComposition) -> AVAudioMix {
        let mix = AVMutableAudioMix()
        mix.inputParameters = cut.tracks(withMediaType: .audio).map {
            let level = AVMutableAudioMixInputParameters(track: $0)
            level.setVolume(1, at: .zero)
            return level
        }
        return mix
    }

    private struct Running: @unchecked Sendable {
        let session: AVAssetExportSession
    }
}

/// The original and the part of it the new video keeps.
struct Film {
    let facts: FilmFacts
    let picture: AVAssetTrack
    let sound: AVAssetTrack?
    /// In milliseconds of the original.
    let kept: ClosedRange<Int64>
    let metadata: [AVMetadataItem]

    var whole: Bool { kept == 0...Int64(facts.milliseconds) }

    init(_ asset: AVAsset, _ facts: FilmFacts, _ edit: Centraid_Core_V1_ShellRenderEdit) async throws {
        guard let picture = try await asset.loadTracks(withMediaType: .video).first else {
            throw FilmRenderer.Failure.unreadable
        }
        var sound: AVAssetTrack?
        if edit.cut.keepSound {
            let tracks = try await asset.loadTracks(withMediaType: .audio)
            for track in tracks where sound == nil {
                if try await track.load(.isEnabled) { sound = track }
            }
            sound = sound ?? tracks.first
        }
        let length = Int64(facts.milliseconds)
        let start = min(Int64(edit.cut.startMs), length)
        let end = edit.cut.endMs == 0 ? length : min(Int64(edit.cut.endMs), length)
        guard start < end else { throw FilmRenderer.Failure.failed }
        self.facts = facts
        self.picture = picture
        self.sound = sound
        kept = start...end
        let taken = try? await asset.load(.creationDate)?.load(.dateValue)
        metadata = (taken ?? nil).map { [Self.date($0)] } ?? []
    }

    var range: CMTimeRange { Self.range(kept, facts) }

    /// The whole length exactly, when the end is the original's own.
    static func range(_ span: ClosedRange<Int64>, _ facts: FilmFacts) -> CMTimeRange {
        let start = CMTime(value: span.lowerBound, timescale: 1_000)
        let whole = span.upperBound == Int64(facts.milliseconds)
        return CMTimeRange(start: start, end: whole ? facts.length : CMTime(value: span.upperBound, timescale: 1_000))
    }

    func copied() async throws -> ClosedRange<Int64>? {
        whole ? kept : try await FilmCut.copied(picture, kept, length: Int64(facts.milliseconds))
    }

    /// Only the kept part, on a timeline of its own.
    func composed() throws -> (AVMutableComposition, AVMutableCompositionTrack) {
        let cut = AVMutableComposition()
        guard let pictures = cut.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid)
        else { throw FilmRenderer.Failure.failed }
        try pictures.insertTimeRange(range, of: picture, at: .zero)
        if let sound {
            let sounds = cut.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
            try sounds?.insertTimeRange(range, of: sound, at: .zero)
        }
        return (cut, pictures)
    }

    /// Twice the new video, because the vault takes a copy of it, and some to spare.
    func checkRoom(at target: URL) async throws {
        let bits = try await picture.load(.estimatedDataRate) + (sound?.load(.estimatedDataRate) ?? 0)
        let bytes = Double(bits) / 8 * Double(kept.upperBound - kept.lowerBound) / 1_000
        let left = try? target.deletingLastPathComponent()
            .resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
            .volumeAvailableCapacityForImportantUsage
        if let left, Double(left) < bytes * 2 + Double(PhotoEditRenderer.leastRoom) {
            throw FilmRenderer.Failure.storageFull
        }
    }

    private static func date(_ taken: Date) -> AVMetadataItem {
        let item = AVMutableMetadataItem()
        item.identifier = .commonIdentifierCreationDate
        item.dataType = kCMMetadataBaseDataType_UTF8 as String
        item.value = taken.formatted(.iso8601) as NSString
        return item
    }
}

/// Copies the kept frames as they are. Sound that is cut is encoded again, so none from outside the cut stays in it.
enum FilmCopy {
    private struct Lane {
        let output: AVAssetReaderOutput
        let input: AVAssetWriterInput
        let copies: Bool
        var reached = CMTime.zero
        var done = false
    }

    static func write(
        _ film: Film, _ kept: ClosedRange<Int64>, to target: URL, progress: @Sendable (UInt32) -> Void
    ) async throws {
        guard let asset = film.picture.asset else { throw FilmRenderer.Failure.unreadable }
        let range = Film.range(kept, film.facts)
        let reader = try AVAssetReader(asset: asset)
        reader.timeRange = range
        let writer = try AVAssetWriter(outputURL: target, fileType: target.pathExtension == "mov" ? .mov : .mp4)
        writer.metadata = film.metadata
        var lanes = [try await copying(film.picture, turn: film.facts.turn)]
        if let sound = film.sound {
            lanes.append(film.whole ? try await copying(sound, turn: nil) : try await encoding(sound))
        }
        for lane in lanes {
            guard reader.canAdd(lane.output), writer.canAdd(lane.input) else { throw FilmRenderer.Failure.failed }
            reader.add(lane.output)
            writer.add(lane.input)
        }
        guard reader.startReading() else { throw FilmRenderer.stopped(reader.error) }
        guard writer.startWriting() else { throw FilmRenderer.stopped(writer.error) }
        writer.startSession(atSourceTime: range.start)
        do {
            try await move(&lanes, range, writer, progress)
            guard reader.status != .failed else { throw FilmRenderer.stopped(reader.error) }
        } catch {
            reader.cancelReading()
            writer.cancelWriting()
            throw error
        }
        writer.endSession(atSourceTime: range.end)
        await writer.finishWriting()
        guard writer.status == .completed else { throw FilmRenderer.stopped(writer.error) }
        try Task.checkCancellation()
    }

    private static func move(
        _ lanes: inout [Lane], _ range: CMTimeRange, _ writer: AVAssetWriter, _ progress: @Sendable (UInt32) -> Void
    ) async throws {
        while true {
            try Task.checkCancellation()
            let open = lanes.indices.filter { !lanes[$0].done }
            if open.isEmpty { return }
            let ready = open.filter { lanes[$0].input.isReadyForMoreMediaData }
            guard let next = ready.min(by: { lanes[$0].reached < lanes[$1].reached }) else {
                guard writer.status == .writing else { throw FilmRenderer.stopped(writer.error) }
                try await Task.sleep(for: .milliseconds(4))
                continue
            }
            try autoreleasepool {
                guard let sample = lanes[next].output.copyNextSampleBuffer() else {
                    lanes[next].input.markAsFinished()
                    lanes[next].done = true
                    return
                }
                let time = CMSampleBufferGetPresentationTimeStamp(sample)
                guard CMSampleBufferGetNumSamples(sample) > 0, time.isNumeric else { return }
                lanes[next].reached = time
                if lanes[next].copies, time < range.start || time >= range.end { return }
                guard lanes[next].input.append(sample) else { throw FilmRenderer.stopped(writer.error) }
                if next == 0 {
                    let share = (time - range.start).seconds / max(range.duration.seconds, 0.001)
                    progress(UInt32(min(max(share, 0), 1) * 1_000))
                }
            }
        }
    }

    private static func copying(_ track: AVAssetTrack, turn: CGAffineTransform?) async throws -> Lane {
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: nil)
        output.alwaysCopiesSampleData = false
        let format = try await track.load(.formatDescriptions).first
        let input = AVAssetWriterInput(mediaType: track.mediaType, outputSettings: nil, sourceFormatHint: format)
        if let turn {
            input.transform = turn
            input.mediaTimeScale = try await track.load(.naturalTimeScale)
        }
        return Lane(output: output, input: input, copies: true)
    }

    private static func encoding(_ track: AVAssetTrack) async throws -> Lane {
        let format = try await track.load(.formatDescriptions).first
        let told = format?.audioStreamBasicDescription
        let channels = min(max(Int(told?.mChannelsPerFrame ?? 2), 1), 2)
        let rate = told.map(\.mSampleRate).flatMap { (8_000...48_000).contains($0) ? $0 : nil } ?? 48_000
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
            AVSampleRateKey: rate,
            AVNumberOfChannelsKey: channels,
        ])
        output.alwaysCopiesSampleData = false
        let input = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: rate,
            AVNumberOfChannelsKey: channels,
            AVEncoderBitRateKey: rate < 32_000 ? 32_000 * channels : 96_000 * channels,
        ])
        return Lane(output: output, input: input, copies: false)
    }
}
