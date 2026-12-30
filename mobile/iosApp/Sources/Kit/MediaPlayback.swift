import AVFoundation
import Combine
import Photos
import SwiftUI
import UIKit

@MainActor
final class MediaPlayback: ObservableObject {
    let player: AVPlayer
    let showsVideo: Bool
    @Published private(set) var failed = false
    @Published private(set) var playing = false
    @Published private(set) var position: Double = 0
    @Published private(set) var duration: Double = 0
    @Published var scrubbing: Double?

    private var observer: Any?
    private var bag: Set<AnyCancellable> = []
    private var ended = false
    private var ownsSession = false

    nonisolated static func playerItem(for location: PhotoContentLocation) async -> AVPlayerItem? {
        if let path = location.path, !path.isEmpty {
            let file = URL(fileURLWithPath: path)
            return AVPlayerItem(asset: localAsset(file, mediaType: location.videoMediaType))
        }
        guard let identifier = location.assetIdentifier,
              let asset = PHAsset.fetchAssets(withLocalIdentifiers: [identifier], options: nil).firstObject
        else { return nil }
        return await withCheckedContinuation { continuation in
            PHImageManager.default().requestPlayerItem(forVideo: asset, options: nil) { item, _ in
                nonisolated(unsafe) let item = item
                continuation.resume(returning: item)
            }
        }
    }

    nonisolated static func localAsset(_ file: URL, mediaType: String?) -> AVURLAsset {
        var options: [String: Any] = [
            AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue
        ]
        if let mediaType, !mediaType.isEmpty {
            options[AVURLAssetOverrideMIMETypeKey] = mediaType
        }
        return AVURLAsset(url: file, options: options)
    }

    static func attachment(at file: URL, mediaType: String) async -> MediaPlayback? {
        guard file.isFileURL, file.host?.isEmpty != false else { return nil }
        let asset = localAsset(file, mediaType: file.pathExtension.isEmpty ? mediaType : nil)
        guard let (playable, tracks) = try? await asset.load(.isPlayable, .tracks),
              playable, !Task.isCancelled else { return nil }
        let video = tracks.contains { $0.mediaType == .video }
        guard video || tracks.contains(where: { $0.mediaType == .audio }) else { return nil }
        return MediaPlayback(item: AVPlayerItem(asset: asset), showsVideo: video)
    }

    init(item: AVPlayerItem, showsVideo: Bool = true) {
        self.showsVideo = showsVideo
        player = AVPlayer(playerItem: item)
        observer = player.addPeriodicTimeObserver(
            forInterval: CMTime(value: 1, timescale: 4),
            queue: .main
        ) { [weak self] time in
            let seconds = time.seconds
            MainActor.assumeIsolated { self?.position = seconds.isFinite ? max(0, seconds) : 0 }
        }
        player.publisher(for: \.timeControlStatus)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] status in self?.playing = status != .paused }
            .store(in: &bag)
        item.publisher(for: \.status)
            .filter { $0 == .failed }
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.failed = true }
            .store(in: &bag)
        NotificationCenter.default.publisher(for: .AVPlayerItemFailedToPlayToEndTime, object: item)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.failed = true }
            .store(in: &bag)
        item.publisher(for: \.duration)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] time in
                let seconds = time.seconds
                self?.duration = seconds.isFinite ? max(0, seconds) : 0
            }
            .store(in: &bag)
        NotificationCenter.default.publisher(for: .AVPlayerItemDidPlayToEndTime, object: item)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                self?.ended = true
                self?.pause()
            }
            .store(in: &bag)
        NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)
            .sink { [weak self] _ in self?.pause() }
            .store(in: &bag)
    }

    var progress: Double { scrubbing ?? MediaPlaybackMath.progress(position: position, duration: duration) }

    var clock: String {
        let shown = scrubbing.map { $0 * duration } ?? position
        return "\(MediaClock.of(seconds: shown)) / \(MediaClock.of(seconds: duration))"
    }

    func toggle() {
        guard player.currentItem != nil, !failed else { return }
        if player.timeControlStatus != .paused {
            pause()
            return
        }
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: showsVideo ? .moviePlayback : .default)
        ownsSession = (try? session.setActive(true)) != nil
        if ended {
            ended = false
            player.seek(to: .zero)
        }
        player.play()
    }

    func pause() {
        player.pause()
        if ownsSession {
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
            ownsSession = false
        }
    }

    func seek(toFraction fraction: Double) {
        guard duration > 0, fraction.isFinite else { return }
        let target = duration * min(max(fraction, 0), 1)
        // A paused seek to the end sends no end-of-playback notification until Play is pressed.
        ended = target == duration
        position = target
        player.seek(to: CMTime(seconds: target, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
    }

    func teardown() {
        pause()
        if let observer { player.removeTimeObserver(observer) }
        observer = nil
        bag.removeAll()
        player.replaceCurrentItem(with: nil)
    }
}

enum MediaPlaybackMath {
    static func progress(position: Double, duration: Double) -> Double {
        guard duration > 0, position.isFinite else { return 0 }
        return min(max(position / duration, 0), 1)
    }
}

struct MediaVideoSurface: UIViewRepresentable {
    let player: AVPlayer
    var gravity = AVLayerVideoGravity.resizeAspect

    func makeUIView(context: Context) -> PlayerLayerView {
        let view = PlayerLayerView()
        view.playerLayer.videoGravity = gravity
        view.playerLayer.player = player
        return view
    }

    func updateUIView(_ view: PlayerLayerView, context: Context) {
        if view.playerLayer.player !== player { view.playerLayer.player = player }
    }

    static func dismantleUIView(_ view: PlayerLayerView, coordinator: ()) {
        view.playerLayer.player = nil
    }

    final class PlayerLayerView: UIView {
        override class var layerClass: AnyClass { AVPlayerLayer.self }
        var playerLayer: AVPlayerLayer { layer as! AVPlayerLayer }
    }
}

struct MediaPlayKey: View {
    let identifier: String
    let play: () -> Void
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Button(action: play) {
            CentraidIconView(iconKey: "Play", tint: .white, size: 28)
                .frame(width: 64, height: 64)
                .background(Theme.color("stage", scheme).opacity(0.5), in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(KitWords.PLAY)
        .accessibilityIdentifier(identifier)
    }
}

struct MediaTransport: View {
    @ObservedObject var playback: MediaPlayback
    let identifier: String

    var body: some View {
        HStack(spacing: 8) {
            Button { playback.toggle() } label: {
                CentraidIconView(iconKey: playback.playing ? "Pause" : "Play", tint: Surface.ink, size: 20)
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(playback.playing ? KitWords.PAUSE : KitWords.PLAY)
            .accessibilityIdentifier("\(identifier)-toggle")

            MediaScrubber(
                progress: playback.progress,
                enabled: playback.duration > 0,
                onScrub: { playback.scrubbing = $0 },
                onCommit: {
                    if let target = playback.scrubbing { playback.seek(toFraction: target) }
                    playback.scrubbing = nil
                }
            )
            .accessibilityLabel(playback.showsVideo ? KitWords.VIDEO_POSITION : KitWords.AUDIO_POSITION)
            .accessibilityValue(playback.clock)
            .accessibilityIdentifier("\(identifier)-scrubber")

            Text(playback.clock)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .monospacedDigit()
                .lineLimit(1)
                .fixedSize()
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .accessibilityIdentifier("\(identifier)-transport")
    }
}

private struct MediaScrubber: View {
    let progress: Double
    let enabled: Bool
    let onScrub: (Double) -> Void
    let onCommit: () -> Void

    var body: some View {
        GeometryReader { geo in
            let width = max(geo.size.width, 1)
            ZStack(alignment: .leading) {
                Capsule().fill(Surface.meta).frame(height: 2)
                Capsule().fill(Surface.ink).frame(width: width * progress, height: 2)
                Circle().fill(Surface.ink).frame(width: 12, height: 12)
                    .offset(x: width * progress - 6)
            }
            .frame(maxHeight: .infinity)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { value in
                        guard enabled else { return }
                        onScrub(min(max(value.location.x / width, 0), 1))
                    }
                    .onEnded { _ in
                        guard enabled else { return }
                        onCommit()
                    }
            )
        }
        .frame(height: CentraidGeometry.targetMinCoarse)
        .accessibilityAdjustableAction { direction in
            guard enabled else { return }
            let step = direction == .increment ? 0.1 : -0.1
            onScrub(min(max(progress + step, 0), 1))
            onCommit()
        }
    }
}
