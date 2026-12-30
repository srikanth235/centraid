import AVFoundation
import Combine
import SwiftUI
import UIKit

/// The moving part of a Live Photo: once on opening, again on Play, and for as long as the photo is held.
@MainActor
final class LivePhotoPlayback: ObservableObject {
    /// Set while the clip covers the still.
    @Published private(set) var moving = false
    @Published private(set) var ready = false
    let player = AVPlayer()

    private var clip: LivePhotoClip?
    private var played: UInt32 = 0
    private var held = false
    private var asked = false
    private var sound = false
    private var bag: Set<AnyCancellable> = []

    func load(_ clip: LivePhotoClip?) {
        close()
        guard let clip else { return }
        self.clip = clip
        let item = AVPlayerItem(asset: clip.asset)
        NotificationCenter.default.publisher(for: .AVPlayerItemDidPlayToEndTime, object: item)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.reachedEnd() }
            .store(in: &bag)
        item.publisher(for: \.status)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] status in self?.came(status) }
            .store(in: &bag)
        NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)
            .sink { [weak self] _ in self?.still() }
            .store(in: &bag)
        player.replaceCurrentItem(with: item)
    }

    /// Plays once each time the count is higher than the last one shown.
    func show(plays: UInt32) {
        defer { played = plays }
        if plays > played { start() }
    }

    func setSound(_ on: Bool) {
        sound = on
        player.isMuted = !on
        if player.timeControlStatus != .paused { chooseSession() }
    }

    func hold(_ on: Bool) {
        guard on != held else { return }
        held = on
        if on { start() } else { still() }
    }

    func close() {
        still()
        bag.removeAll()
        player.replaceCurrentItem(with: nil)
        ready = false
        held = false
        played = 0
        clip = nil
    }

    private func came(_ status: AVPlayerItem.Status) {
        ready = status == .readyToPlay
        if ready, asked { start() }
    }

    private func start() {
        guard ready else {
            asked = true
            return
        }
        asked = false
        chooseSession()
        player.seek(to: .zero, toleranceBefore: .zero, toleranceAfter: .zero)
        player.play()
        moving = true
    }

    private func reachedEnd() {
        if !held { still() }
    }

    private func still() {
        asked = false
        player.pause()
        guard moving else { return }
        moving = false
        if sound { try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation) }
    }

    /// Without sound the clip leaves the member's music playing.
    private func chooseSession() {
        try? AVAudioSession.sharedInstance().setCategory(sound ? .playback : .ambient)
    }
}

/// The clip: a file of the vault's, or bytes read out of the phone's own library.
final class LivePhotoClip: NSObject, AVAssetResourceLoaderDelegate, Sendable {
    let asset: AVURLAsset
    private let bytes: Data
    private static let queue = DispatchQueue(label: "org.centraid.live-photo", qos: .userInitiated)

    init(file: URL) {
        asset = MediaPlayback.localAsset(file, mediaType: "video/quicktime")
        bytes = Data()
    }

    init(bytes: Data) {
        asset = AVURLAsset(url: URL(string: "centraid-live:clip")!)
        self.bytes = bytes
        super.init()
        asset.resourceLoader.setDelegate(self, queue: Self.queue)
    }

    func resourceLoader(
        _ loader: AVAssetResourceLoader,
        shouldWaitForLoadingOfRequestedResource request: AVAssetResourceLoadingRequest
    ) -> Bool {
        if let about = request.contentInformationRequest {
            about.contentType = AVFileType.mov.rawValue
            about.contentLength = Int64(bytes.count)
            about.isByteRangeAccessSupported = true
        }
        if let wanted = request.dataRequest {
            let start = min(Int(wanted.requestedOffset), bytes.count)
            let end = wanted.requestsAllDataToEndOfResource ? bytes.count : min(start + wanted.requestedLength, bytes.count)
            wanted.respond(with: bytes.subdata(in: start..<end))
        }
        request.finishLoading()
        return true
    }
}

/// The mark over the photo, which also plays it, and the sound key.
struct LivePhotoBar: View {
    let live: Centraid_Core_V1_RoomLivePhoto
    let ready: Bool
    let onTap: (String) -> Void

    var body: some View {
        HStack(spacing: 8) {
            if live.hasPlay, ready {
                Button { onTap(live.play.selectorID) } label: { mark }
                    .buttonStyle(.plain)
                    .accessibilityLabel(live.play.label)
                    .accessibilityIdentifier(live.play.selectorID)
            } else {
                mark.accessibilityIdentifier("photo-viewer-live")
            }
            Spacer(minLength: 0)
            if live.hasSound, ready {
                Button { onTap(live.sound.selectorID) } label: {
                    CentraidIconView(iconKey: live.sound.icon, tint: Surface.ink, size: 18)
                        .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                        .contentShape(Circle())
                        .bandGround(Circle(), solid: "bgElev", interactive: true)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(live.sound.label)
                .accessibilityAddTraits(live.soundOn ? .isSelected : [])
                .accessibilityIdentifier(live.sound.selectorID)
            }
        }
        .dynamicTypeSize(...Theme.reflowSize)
        .padding(.horizontal, 16)
    }

    private var mark: some View {
        HStack(spacing: 6) {
            CentraidIconView(iconKey: live.badgeIcon, tint: Surface.ink, size: 18)
            Text(live.badge).kitType(.meta).kitStrong().foregroundStyle(Surface.ink)
        }
        .padding(.leading, 9)
        .padding(.trailing, 12)
        .frame(minHeight: 32)
        .bandGround(Capsule(), solid: "bgElev")
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}
