import AVFoundation
import Combine
import SwiftUI

/// The video being edited, opened once and shown by the stage and by the filmstrip under it.
@MainActor
@Observable
final class FilmPreview {
    private(set) var facts: FilmFacts?
    private(set) var player: AVPlayer?
    private(set) var playing = false
    /// The frame on the stage, in milliseconds of the original.
    private(set) var position: Double = 0
    private(set) var frames: [CGImage] = []

    @ObservationIgnored private var asset: AVAsset?
    @ObservationIgnored private var playback: MediaPlayback?
    @ObservationIgnored private var bag: Set<AnyCancellable> = []
    @ObservationIgnored private var clock: Any?
    @ObservationIgnored private var look: FilmLook?
    @ObservationIgnored private var colours = PhotoColours()
    @ObservationIgnored private var kept: ClosedRange<Double> = 0...0
    @ObservationIgnored private var wanted: Double?
    @ObservationIgnored private var seeking = false

    private static let mostEdge: CGFloat = 1_600

    private var frame: Double { max((facts?.frame.seconds ?? 0) * 1_000, 1) }
    /// Where the last kept frame starts.
    private var lastFrame: Double { max(kept.lowerBound, kept.upperBound - frame) }

    func open(_ place: PhotoContentLocation?) async -> FilmFacts? {
        close()
        guard let place, let asset = await FilmSource.asset(at: place),
              let facts = try? await FilmFacts.read(asset), !Task.isCancelled else { return nil }
        let item = AVPlayerItem(asset: asset)
        item.seekingWaitsForVideoCompositionRendering = true
        let playback = MediaPlayback(item: item)
        self.asset = asset
        self.facts = facts
        self.playback = playback
        player = playback.player
        playback.$playing
            .sink { [weak self] now in self?.playing = now }
            .store(in: &bag)
        clock = playback.player.addPeriodicTimeObserver(
            forInterval: CMTime(value: 1, timescale: 30), queue: .main
        ) { [weak self] time in
            let seconds = time.seconds
            MainActor.assumeIsolated {
                guard let self, self.playing, seconds.isFinite else { return }
                self.position = min(max(seconds * 1_000, self.kept.lowerBound), self.kept.upperBound)
            }
        }
        kept = 0...Double(facts.milliseconds)
        dress()
        return facts
    }

    func close() {
        if let clock { player?.removeTimeObserver(clock) }
        clock = nil
        bag.removeAll()
        playback?.teardown()
        playback = nil
        player = nil
        asset = nil
        facts = nil
        look = nil
        frames = []
        playing = false
        position = 0
        wanted = nil
        seeking = false
    }

    /// Plays only what the new video keeps.
    func keep(_ cut: Centraid_Core_V1_RoomVideoCut) {
        guard let facts, let player else { return }
        let start = Double(cut.startMs)
        let end = cut.endMs == 0 ? Double(facts.milliseconds) : Double(cut.endMs)
        player.isMuted = !cut.keepSound
        let next = start...max(start, end)
        guard next != kept else { return }
        kept = next
        player.currentItem?.forwardPlaybackEndTime = Self.time(kept.upperBound)
        if !kept.contains(position) { show(position < kept.lowerBound ? kept.lowerBound : lastFrame) }
    }

    func toggle() {
        guard let playback else { return }
        if !playing, position < kept.lowerBound || position >= lastFrame { show(kept.lowerBound) }
        playback.toggle()
    }

    func pause() {
        if playing { playback?.pause() }
    }

    /// The frame at `milliseconds`, still.
    func show(_ milliseconds: Double) {
        pause()
        position = milliseconds
        wanted = milliseconds
        seek()
    }

    /// The last frame of a video that ends at `end`.
    func show(before end: Double) {
        show(max(0, end - frame))
    }

    func colour(_ next: PhotoColours) {
        guard next != colours else { return }
        colours = next
        dress()
    }

    /// `count` frames for the strip, from whichever full frames lie near.
    func fill(_ count: Int, height: CGFloat) async {
        guard let asset, let facts, count > 0, frames.count != count else { return }
        let length = facts.length.seconds
        let reader = AVAssetImageGenerator(asset: asset)
        reader.appliesPreferredTrackTransform = true
        reader.maximumSize = CGSize(width: height * 2, height: height * 2)
        let near = CMTime(seconds: length / Double(count), preferredTimescale: 600)
        reader.requestedTimeToleranceBefore = near
        reader.requestedTimeToleranceAfter = near
        let times = (0..<count).map {
            CMTime(seconds: length * (Double($0) + 0.5) / Double(count), preferredTimescale: 600)
        }
        var found: [CGImage] = []
        for await made in reader.images(for: times) {
            guard !Task.isCancelled else { return }
            if let image = (try? made.image) ?? found.last { found.append(image) }
        }
        if !Task.isCancelled { frames = found }
    }

    private func seek() {
        guard !seeking, let player, let next = wanted else { return }
        seeking = true
        wanted = nil
        player.seek(to: Self.time(next), toleranceBefore: .zero, toleranceAfter: .zero) { [weak self] _ in
            Task { @MainActor in
                guard let self, self.player === player else { return }
                self.seeking = false
                self.seek()
            }
        }
    }

    /// A video keeps its own colours, and its high dynamic range, until they change.
    private func dress() {
        guard let facts, let item = player?.currentItem else { return }
        guard !colours.unchanged else {
            look = nil
            if item.videoComposition != nil { item.videoComposition = nil }
            return
        }
        if let look {
            look.colours = colours
            if playing { return }
        } else {
            look = FilmLook(track: facts.track, placed: small(facts).placed, colours: colours)
        }
        if let look { item.videoComposition = AVMutableVideoComposition.film(facts, size: small(facts).size, look: look) }
    }

    private func small(_ facts: FilmFacts) -> (size: CGSize, placed: CGAffineTransform) {
        let upright = facts.upright.size
        let scale = min(1, Self.mostEdge / max(upright.width, upright.height, 1))
        let size = CGSize(width: max(2, (upright.width * scale).rounded()), height: max(2, (upright.height * scale).rounded()))
        let shrink = CGAffineTransform(scaleX: size.width / upright.width, y: size.height / upright.height)
        return (size, facts.standing.concatenating(shrink))
    }

    private static func time(_ milliseconds: Double) -> CMTime {
        CMTime(value: Int64(milliseconds.rounded()), timescale: 1_000)
    }
}

/// The playing picture, filling the frame it is given.
struct FilmSurface: UIViewRepresentable {
    let player: AVPlayer

    func makeUIView(context: Context) -> MediaVideoSurface.PlayerLayerView {
        let view = MediaVideoSurface.PlayerLayerView()
        view.playerLayer.videoGravity = .resize
        view.playerLayer.player = player
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: MediaVideoSurface.PlayerLayerView, context: Context) {
        if view.playerLayer.player !== player { view.playerLayer.player = player }
    }

    static func dismantleUIView(_ view: MediaVideoSurface.PlayerLayerView, coordinator: ()) {
        view.playerLayer.player = nil
    }
}

/// Plays the kept part. It stays for a screen reader while the video plays, when only the picture shows.
struct FilmPlayKey: View {
    let label: String
    let selectorID: String
    let film: FilmPreview

    var body: some View {
        Button { film.toggle() } label: {
            Color.clear
                .overlay {
                    if !film.playing {
                        Surface.card.opacity(0.9)
                            .clipShape(Circle())
                            .overlay { CentraidIconView(iconKey: "Play", tint: Surface.ink, size: 26) }
                    }
                }
                .frame(width: 64, height: 64)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(film.playing ? KitWords.PAUSE : label)
        .accessibilityIdentifier("\(selectorID)-play")
    }
}
