import Foundation
import Photos

@MainActor
final class PhotoAssetLookup<Asset: AnyObject & Sendable> {
    private typealias Reply = CheckedContinuation<Asset?, Never>
    private let cache = NSCache<NSString, Asset>()
    private let currentAccess: @MainActor () -> PHAuthorizationStatus
    private let fetch: @MainActor ([String]) async -> [String: Asset]
    private var pending: [Int: (id: String, reply: Reply)] = [:]
    private var next = 0
    private var generation = 0
    private var resolving = false

    init(
        currentAccess: @escaping @MainActor () -> PHAuthorizationStatus,
        fetch: @escaping @MainActor ([String]) async -> [String: Asset]
    ) {
        self.currentAccess = currentAccess
        self.fetch = fetch
        cache.countLimit = 200
    }

    func asset(_ id: String, access: PHAuthorizationStatus, refresh: Bool = false) async -> Asset? {
        guard !id.isEmpty, !Task.isCancelled,
              access == .authorized || access == .limited, currentAccess() == access else { return nil }
        if !refresh, access == .authorized, let cached = cache.object(forKey: id as NSString) {
            return cached
        }
        let started = generation
        next &+= 1
        let token = next
        let value: Asset? = await withTaskCancellationHandler {
            await withCheckedContinuation { reply in
                pending[token] = (id, reply)
                if !resolving {
                    resolving = true
                    Task { await self.resolve() }
                }
            }
        } onCancel: {
            Task { @MainActor in self.pending.removeValue(forKey: token)?.reply.resume(returning: nil) }
        }
        // A clear or permission change can race a reply that already left the batch.
        guard !Task.isCancelled, started == generation else { return nil }
        guard currentAccess() == access else {
            clear()
            return nil
        }
        if let value {
            cache.setObject(value, forKey: id as NSString)
        } else {
            cache.removeObject(forKey: id as NSString)
        }
        return value
    }

    func clear() {
        generation &+= 1
        cache.removeAllObjects()
        let waiting = pending
        pending.removeAll()
        for (_, reply) in waiting.values { reply.resume(returning: nil) }
    }

    private func resolve() async {
        while !pending.isEmpty {
            let batch = pending.keys.sorted().prefix(64)
            let identifiers = Set(batch.compactMap { pending[$0]?.id })
            let assets = await fetch(Array(identifiers))
            for token in batch {
                guard let (id, reply) = pending.removeValue(forKey: token) else { continue }
                reply.resume(returning: assets[id])
            }
        }
        resolving = false
    }

    // Resolving burst representatives is expensive even for single, ordinary photos.
    // Only use the shortcut for non-burst assets. Let PhotoKit decide which frames
    // are visible with its original options for bursts and any missing identifiers.
    nonisolated static func snapshots(
        for ids: [String],
        isBurst: (Asset) -> Bool,
        fetch: ([String], PHFetchOptions?) -> [String: Asset]
    ) -> [String: Asset] {
        let options = PHFetchOptions()
        options.includeAllBurstAssets = true
        var result = fetch(ids, options)
        let review = ids.filter { id in
            guard let asset = result[id] else { return true }
            return isBurst(asset)
        }
        if !review.isEmpty {
            let visible = fetch(review, nil)
            for id in review { result[id] = visible[id] }
        }
        return result
    }
}

private let photoAssetQueue = DispatchQueue(label: "org.centraid.photo-assets", qos: .userInitiated)

extension PhotoAssetLookup where Asset == PHAsset {
    static func library() -> PhotoAssetLookup {
        PhotoAssetLookup(currentAccess: { PHPhotoLibrary.authorizationStatus(for: .readWrite) }) { ids in
            await snapshots(for: ids)
        }
    }

    static func snapshots(
        for ids: [String], isolation: isolated (any Actor)? = #isolation
    ) async -> [String: PHAsset] {
        await withCheckedContinuation { reply in
            photoAssetQueue.async {
                reply.resume(returning: snapshots(for: ids, isBurst: { $0.burstIdentifier != nil }, fetch: fetchAssets))
            }
        }
    }

    nonisolated private static func fetchAssets(_ ids: [String], options: PHFetchOptions?) -> [String: PHAsset] {
        let assets = PHAsset.fetchAssets(withLocalIdentifiers: ids, options: options)
        var byID: [String: PHAsset] = [:]
        for index in 0..<assets.count {
            let asset = assets.object(at: index)
            byID[asset.localIdentifier] = asset
        }
        return byID
    }
}
