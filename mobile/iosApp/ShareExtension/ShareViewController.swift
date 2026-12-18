#if canImport(UIKit)
import Foundation
import UIKit
import UniformTypeIdentifiers

@MainActor
final class ShareViewController: UIViewController {
    private let files = BlockingIO("share-inbox")
    private var processing: Task<Void, Never>?

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard processing == nil else { return }
        processing = Task { [weak self] in
            await self?.processSharedItems()
        }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        processing?.cancel()
    }

    private func processSharedItems() async {
        guard let context = extensionContext else { return }
        let items = context.inputItems.compactMap { $0 as? NSExtensionItem }
        let providers = items.flatMap { $0.attachments ?? [] }
        let fromApp = items.first?.attributedTitle?.string ?? ""

        let destination = try? await files.run { try ShareInboxWriter.defaultWriter() }
        guard !Task.isCancelled else { return }
        guard var writer = destination else {
            context.cancelRequest(withError: ShareInboxWriter.Failure.noContainer)
            return
        }

        for provider in providers {
            if Task.isCancelled || writer.remainingBytes == 0 { break }
            if let item = await saveProvider(provider, writer: writer, fromApp: fromApp) {
                writer.record(item)
            }
        }

        guard !Task.isCancelled else { return }
        let saved = writer.savedCount
        let failed = providers.count - saved
        if failed > 0 {
            let alert = UIAlertController(title: nil, message: KitWords.shareInFailed(count: failed), preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: KitWords.DONE, style: .default) { [weak self] _ in
                self?.finish(saved: saved)
            })
            present(alert, animated: true)
        } else {
            finish(saved: saved)
        }
    }

    private func finish(saved: Int) {
        if saved > 0 {
            extensionContext?.completeRequest(returningItems: nil)
        } else {
            extensionContext?.cancelRequest(withError: ShareInboxWriter.Failure.emptyPayload)
        }
    }

    private func saveProvider(
        _ provider: NSItemProvider,
        writer: ShareInboxWriter,
        fromApp: String
    ) async -> ShareInboxWriter.WrittenItem? {
        let suggestedName = provider.suggestedName ?? ""

        if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier),
           let url = await loadURL(from: provider, type: .fileURL), url.isFileURL {
            let uti = preferredUTI(for: url, provider: provider)
            return try? await files.run { try writer.writeFile(at: url, utiOrMime: uti, fromApp: fromApp) }
        }

        for type in [UTType.image, .movie, .pdf] where provider.hasItemConformingToTypeIdentifier(type.identifier) {
            guard !Task.isCancelled else { return nil }
            let uti = specificTypeIdentifier(for: provider, conformingTo: type) ?? type.identifier
            do {
                if let item = try await copyFileRepresentation(provider, typeIdentifier: uti, suggestedName: suggestedName, writer: writer, fromApp: fromApp) {
                    return item
                }
            } catch {
                return nil
            }
            if type == .image, let data = await loadDataRepresentation(provider, typeIdentifier: uti) {
                let name = filename(suggested: suggestedName, uti: uti, fallback: "image")
                return try? await files.run {
                    try writer.writeData(data, kind: .file, utiOrMime: uti, name: name, fromApp: fromApp)
                }
            }
        }

        if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier),
           let url = await loadURL(from: provider, type: .url) {
            let uti = preferredUTI(for: url, provider: provider)
            return try? await files.run {
                if url.isFileURL { return try writer.writeFile(at: url, utiOrMime: uti, fromApp: fromApp) }
                return try writer.writeURL(url, name: suggestedName, fromApp: fromApp)
            }
        }

        if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier),
           let text = await loadText(from: provider) {
            return try? await files.run {
                guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
                return try writer.writeText(text, name: suggestedName, fromApp: fromApp)
            }
        }

        guard let fallbackType = provider.registeredTypeIdentifiers.first else { return nil }
        return try? await copyFileRepresentation(provider, typeIdentifier: fallbackType, suggestedName: suggestedName, writer: writer, fromApp: fromApp)
    }

    // A provider can stop without calling back. Ending the stream releases the waiter even in that case.
    private func load<Value: Sendable>(
        _ start: (_ finish: @escaping @Sendable (Value?) -> Void, _ cancelled: @escaping @Sendable () -> Bool) -> Progress?
    ) async -> Value? {
        guard !Task.isCancelled else { return nil }
        let values = AsyncStream<Value> { continuation in
            let cancellation = Progress(totalUnitCount: 1)
            let request = start({ value in
                if let value { continuation.yield(value) }
                continuation.finish()
            }, { cancellation.isCancelled })
            continuation.onTermination = { reason in
                if case .cancelled = reason {
                    cancellation.cancel()
                    request?.cancel()
                }
            }
        }
        for await value in values { return Task.isCancelled ? nil : value }
        return nil
    }

    private func copyFileRepresentation(
        _ provider: NSItemProvider,
        typeIdentifier: String,
        suggestedName: String,
        writer: ShareInboxWriter,
        fromApp: String
    ) async throws -> ShareInboxWriter.WrittenItem? {
        let fallback = filename(suggested: suggestedName, uti: typeIdentifier, fallback: "shared")
        let result: Result<ShareInboxWriter.WrittenItem, Error>? = await load { finish, cancelled in
            provider.loadFileRepresentation(forTypeIdentifier: typeIdentifier) { url, _ in
                guard let url, !cancelled() else { finish(nil); return }
                // This temporary URL is valid only inside the provider's background callback.
                finish(Result {
                    try writer.writeFile(
                        at: url,
                        utiOrMime: UTType(typeIdentifier)?.preferredMIMEType ?? typeIdentifier,
                        name: url.lastPathComponent.isEmpty ? fallback : url.lastPathComponent,
                        fromApp: fromApp,
                        checkCancellation: { if cancelled() { throw CancellationError() } }
                    )
                })
            }
        }
        return try result?.get()
    }

    private func loadDataRepresentation(_ provider: NSItemProvider, typeIdentifier: String) async -> Data? {
        await load { finish, _ in
            provider.loadDataRepresentation(forTypeIdentifier: typeIdentifier) { data, _ in finish(data) }
        }
    }

    private func loadURL(from provider: NSItemProvider, type: UTType) async -> URL? {
        await load { finish, _ in
            provider.loadItem(forTypeIdentifier: type.identifier, options: nil) { item, _ in
                if let url = item as? URL { finish(url) }
                else if let data = item as? Data { finish(URL(dataRepresentation: data, relativeTo: nil)) }
                else if let string = item as? String { finish(URL(string: string)) }
                else { finish(nil) }
            }
            return nil
        }
    }

    private func loadText(from provider: NSItemProvider) async -> String? {
        await load { finish, _ in
            provider.loadItem(forTypeIdentifier: UTType.plainText.identifier, options: nil) { item, _ in
                if let data = item as? Data { finish(String(data: data, encoding: .utf8)) }
                else { finish(item as? String) }
            }
            return nil
        }
    }

    nonisolated private func specificTypeIdentifier(for provider: NSItemProvider, conformingTo base: UTType) -> String? {
        provider.registeredTypeIdentifiers.first { identifier in
            guard let type = UTType(identifier) else { return false }
            return type.conforms(to: base)
        }
    }

    nonisolated private func preferredUTI(for fileURL: URL, provider: NSItemProvider) -> String {
        if !fileURL.pathExtension.isEmpty,
           let type = UTType(filenameExtension: fileURL.pathExtension) {
            return type.preferredMIMEType ?? type.identifier
        }
        if let first = provider.registeredTypeIdentifiers.first,
           let type = UTType(first) {
            return type.preferredMIMEType ?? type.identifier
        }
        return UTType.data.identifier
    }

    nonisolated private func filename(suggested: String, uti: String, fallback: String) -> String {
        let base = suggested.isEmpty ? fallback : suggested
        if URL(fileURLWithPath: base).pathExtension.isEmpty,
           let ext = UTType(uti)?.preferredFilenameExtension {
            return "\(base).\(ext)"
        }
        return base
    }
}
#endif
