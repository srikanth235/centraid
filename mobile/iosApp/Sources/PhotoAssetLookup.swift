import Foundation
import Photos

@MainActor
final class PhotoAssetLookup<Asset: AnyObject & Sendable> {
    private typealias Reply = CheckedContinuation<Asset?, Never>
    private let cache = NSCache<NSString, Asset>()
    private let fetch: @MainActor ([String]) async -> [String: Asset]
    private var pending: [Int: (id: String, reply: Reply)] = [:]
    private var next = 0
    private var resolving = false

    init(fetch: @escaping @MainActor ([String]) async -> [String: Asset]) {
        self.fetch = fetch
        cache.countLimit = 200
    }

    func asset(_ id: String, access: PHAuthorizationStatus, refresh: Bool = false) async -> Asset? {
        guard !id.isEmpty, !Task.isCancelled, access == .authorized || access == .limited else { return nil }
        if !refresh, access == .authorized, let cached = cache.object(forKey: id as NSString) {
            return cached
        }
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
        return Task.isCancelled ? nil : value
    }

    func clear() {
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
                let value = assets[id]
                if let value {
                    cache.setObject(value, forKey: id as NSString)
                } else {
                    cache.removeObject(forKey: id as NSString)
                }
                reply.resume(returning: value)
            }
        }
        resolving = false
    }
}

extension PhotoAssetLookup where Asset == PHAsset {
    static func library() -> PhotoAssetLookup {
        let queue = DispatchQueue(label: "org.centraid.photo-assets", qos: .userInitiated)
        return PhotoAssetLookup { ids in
            await withCheckedContinuation { reply in
                queue.async {
                    let assets = PHAsset.fetchAssets(withLocalIdentifiers: ids, options: nil)
                    var byID: [String: PHAsset] = [:]
                    for index in 0..<assets.count {
                        let asset = assets.object(at: index)
                        byID[asset.localIdentifier] = asset
                    }
                    reply.resume(returning: byID)
                }
            }
        }
    }
}
