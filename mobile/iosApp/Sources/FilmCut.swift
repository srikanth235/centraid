import AVFoundation

/// Where a video's frames can be copied as they are, with nothing that was cut left among them.
enum FilmCut {
    struct Sample: Equatable, Sendable {
        var time: Int64
        var full: Bool
    }

    /// A copy may be shorter by this at each end, in milliseconds, never longer.
    static let give: Int64 = 100
    private static let around = 64

    /// The first full frame at or just after `start` with no frame of before it still to come. `samples` are in the
    /// order they are decoded.
    static func start(_ samples: [Sample], from start: Int64) -> Int64? {
        for (index, sample) in samples.enumerated() {
            guard sample.full, sample.time >= start, sample.time <= start + give else { continue }
            if samples[index...].allSatisfy({ $0.time >= sample.time }) { return sample.time }
        }
        return nil
    }

    /// The last time at or just before `end` that no frame of before it needs a frame of after it.
    static func end(_ samples: [Sample], to end: Int64) -> Int64? {
        let near = samples.map(\.time).filter { $0 < end && $0 >= end - give }.sorted(by: >)
        return ([end] + near).first { time in
            let kept = samples.prefix(while: { $0.time < time }).count
            return kept > 0 && samples[kept...].allSatisfy { $0.time >= time }
        }
    }

    /// The part of `track` to copy for `span`, or nil when its frames must be encoded again.
    static func copied(_ track: AVAssetTrack, _ span: ClosedRange<Int64>, length: Int64) async throws -> ClosedRange<Int64>? {
        guard try await track.load(.canProvideSampleCursors) else { return nil }
        var first: Int64 = 0
        var last = span.upperBound
        if span.lowerBound > 0 {
            guard let found = start(samples(track, near: span.lowerBound), from: span.lowerBound) else { return nil }
            first = found
        }
        if span.upperBound < length {
            guard let found = end(samples(track, near: span.upperBound), to: span.upperBound) else { return nil }
            last = found
        }
        return first < last ? first...last : nil
    }

    private static func samples(_ track: AVAssetTrack, near milliseconds: Int64) -> [Sample] {
        let time = CMTime(value: milliseconds, timescale: 1_000)
        guard let cursor = track.makeSampleCursor(presentationTimeStamp: time) else { return [] }
        cursor.stepInDecodeOrder(byCount: -Int64(around))
        var found: [Sample] = []
        repeat {
            let shown = cursor.presentationTimeStamp
            guard shown.isNumeric else { continue }
            found.append(Sample(
                time: CMTimeConvertScale(shown, timescale: 1_000, method: .roundTowardNegativeInfinity).value,
                full: cursor.currentSampleSyncInfo.sampleIsFullSync.boolValue
            ))
        } while found.count < around * 2 && cursor.stepInDecodeOrder(byCount: 1) == 1
        return found
    }
}
