import AVFoundation
import Combine
import Photos
import SwiftUI
import UIKit

@MainActor
final class PhotoVideoModel: ObservableObject {
    let player: AVPlayer
    @Published private(set) var playing = false
    @Published private(set) var position: Double = 0
    @Published private(set) var duration: Double = 0
    @Published var scrubbing: Double?

    private var observer: Any?
    private var bag: Set<AnyCancellable> = []
    private var ended = false

    nonisolated static func playerItem(for location: PhotoContentLocation) async -> AVPlayerItem? {
        if let path = location.path, !path.isEmpty {
            // A retained original is named by its hash, so AVFoundation cannot infer its container.
            let file = URL(fileURLWithPath: path)
            let options = location.videoMediaType.map { [AVURLAssetOverrideMIMETypeKey: $0] }
            return AVPlayerItem(asset: AVURLAsset(url: file, options: options))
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

    init(item: AVPlayerItem) {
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
        item.publisher(for: \.duration)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] time in
                let seconds = time.seconds
                self?.duration = seconds.isFinite ? max(0, seconds) : 0
            }
            .store(in: &bag)
        NotificationCenter.default.publisher(for: .AVPlayerItemDidPlayToEndTime, object: item)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.ended = true }
            .store(in: &bag)
    }

    var progress: Double { PhotoVideoMath.progress(position: scrubbing ?? position, duration: duration) }

    var clock: String {
        let shown = scrubbing.map { $0 * duration } ?? position
        return "\(MediaClock.of(seconds: shown)) / \(MediaClock.of(seconds: duration))"
    }

    func toggle() {
        if playing {
            player.pause()
            return
        }
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .moviePlayback)
        try? AVAudioSession.sharedInstance().setActive(true)
        if ended {
            ended = false
            player.seek(to: .zero)
        }
        player.play()
    }

    func pause() {
        player.pause()
    }

    func seek(toFraction fraction: Double) {
        guard duration > 0 else { return }
        let target = duration * min(max(fraction, 0), 1)
        ended = false
        position = target
        player.seek(to: CMTime(seconds: target, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
    }

    func teardown() {
        player.pause()
        if let observer { player.removeTimeObserver(observer) }
        observer = nil
        bag.removeAll()
        player.replaceCurrentItem(with: nil)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }
}

enum PhotoVideoMath {
    static func progress(position: Double, duration: Double) -> Double {
        guard duration > 0, position.isFinite else { return 0 }
        return min(max(position / duration, 0), 1)
    }
}

struct PhotoVideoSurface: UIViewRepresentable {
    let player: AVPlayer

    func makeUIView(context: Context) -> PlayerLayerView {
        let view = PlayerLayerView()
        view.playerLayer.videoGravity = .resizeAspect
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

/// The foot of a video: the play or pause key, the scrubber and "0:25 / 1:00".
struct PhotoVideoTransport: View {
    @ObservedObject var video: PhotoVideoModel

    var body: some View {
        HStack(spacing: 8) {
            Button { video.toggle() } label: {
                CentraidIconView(iconKey: video.playing ? "Pause" : "Play", tint: Surface.ink, size: 20)
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(video.playing ? KitWords.PAUSE : KitWords.PLAY)
            .accessibilityIdentifier("photo-video-toggle")

            PhotoVideoScrubber(
                progress: video.progress,
                enabled: video.duration > 0,
                onScrub: { video.scrubbing = $0 },
                onCommit: {
                    if let target = video.scrubbing { video.seek(toFraction: target) }
                    video.scrubbing = nil
                }
            )
            .accessibilityLabel(KitWords.VIDEO_POSITION)
            .accessibilityValue(video.clock)
            .accessibilityIdentifier("photo-video-scrubber")

            Text(video.clock)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .monospacedDigit()
                .lineLimit(1)
                .fixedSize()
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .accessibilityIdentifier("photo-video-transport")
    }
}

private struct PhotoVideoScrubber: View {
    let progress: Double
    let enabled: Bool
    let onScrub: (Double) -> Void
    let onCommit: () -> Void

    var body: some View {
        GeometryReader { geo in
            let width = max(geo.size.width, 1)
            ZStack(alignment: .leading) {
                Capsule().fill(Surface.border).frame(height: 2)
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
