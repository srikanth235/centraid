import Foundation
import LocalAuthentication

#if os(iOS)
import AVFoundation
import CryptoKit
import ImageIO
import PDFKit
import UIKit
import UniformTypeIdentifiers
@preconcurrency import PhotosUI
@preconcurrency import VisionKit
#endif

// THE PLATFORM WORK THE LOCKER ASKS OF THE SHELL (#1135), as generic effects:
// the phone's own owner check, a file the member picks, and a file the member
// saves. None of it decides anything: the answer is an event, and Rust words it.

/// A Debug test run over the demo vault answers the owner check itself. Release has no such switch.
enum DevOwner {
    static let present: Bool = {
        #if DEBUG
        return isOn(ProcessInfo.processInfo.environment)
        #else
        return false
        #endif
    }()

    #if DEBUG
    static func isOn(_ environment: [String: String]) -> Bool {
        environment["CENTRAID_DEV_OWNER"] == "1" && !(environment["CENTRAID_DEV_SEED"] ?? "").isEmpty
    }
    #endif
}

/// `OwnerCheck`: `LAContext().evaluatePolicy(.deviceOwnerAuthentication, …)`.
/// With `ask` false it only reads what this phone can do and raises nothing.
@MainActor
enum OwnerCheckPerformer {
    /// The evaluation that is up, so a `cancel` can take its sheet down.
    private static var pending: LAContext?

    static func run(_ check: Centraid_Core_V1_OwnerCheck) async -> Centraid_Core_V1_EffectResult.OneOf_Outcome {
        // THE MEMBER LEFT LOCKER BEFORE ANSWERING: invalidating the context ends
        // the evaluation (its callback answers `appCancel`, a cancel Rust ignores
        // as late) and takes Face ID's sheet down from over whatever is under it.
        if check.cancel {
            pending?.invalidate()
            pending = nil
            return .done(Centraid_Core_V1_EffectDone())
        }
        let context = LAContext()
        var error: NSError?
        let available = context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) || DevOwner.present
        var checked = Centraid_Core_V1_OwnerChecked()
        checked.available = available
        switch context.biometryType {
        case .faceID: checked.biometry = .face
        case .touchID: checked.biometry = .touch
        case .opticID: checked.biometry = .optic
        default: checked.biometry = .passcode
        }
        guard check.ask else {
            checked.outcome = .notAsked
            return .ownerChecked(checked)
        }
        guard available else {
            checked.outcome = .unavailable
            return .ownerChecked(checked)
        }
        if DevOwner.present {
            checked.outcome = .succeeded
            return .ownerChecked(checked)
        }
        pending?.invalidate()
        pending = context
        defer { if pending === context { pending = nil } }
        let outcome: Centraid_Core_V1_OwnerChecked.Outcome = await withCheckedContinuation { continuation in
            context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: check.reason) { ok, error in
                continuation.resume(returning: ok ? .succeeded : Self.outcome(error))
            }
        }
        checked.outcome = outcome
        return .ownerChecked(checked)
    }

    /// THE OUTCOME MAP: a dismissal is not a failure.
    nonisolated static func outcome(_ error: Swift.Error?) -> Centraid_Core_V1_OwnerChecked.Outcome {
        guard let error = error as? LAError else { return .failed }
        switch error.code {
        case .userCancel, .systemCancel, .appCancel: return .cancelled
        case .passcodeNotSet: return .unavailable
        case .biometryLockout: return .lockedOut
        default: return .failed
        }
    }
}

#if os(iOS)
/// The system document picker over the frontmost
/// screen. A picked file is read in place from the picker's own URL and handed
/// back as bytes; a saved file goes through a protected temporary file that
/// exists only while the save sheet is up.
@MainActor
enum FilePerformer {
    enum Failure: Swift.Error {
        case reason(String)

        var effectReason: String {
            switch self {
            case .reason(let value): value
            }
        }
    }

    private static var holders: [PickerHolder] = []
    private static var photoHolders: [PhotoPickerHolder] = []
    private static var scannerHolders: [DocumentScannerHolder] = []
    private static var cameraHolders: [CameraHolder] = []

    static func pickerResult(_ items: [Centraid_Core_V1_ShellPickedItem]) -> Result<[Centraid_Core_V1_ShellPickedItem], Failure> {
        items.isEmpty ? .failure(.reason(EffectReason.cancelled)) : .success(items)
    }

    static func pickPhotos(
        _ pick: Centraid_Core_V1_ShellPickPhoto,
        _ done: @escaping (Result<[Centraid_Core_V1_ShellPickedItem], Failure>) -> Void
    ) {
        var configuration = PHPickerConfiguration()
        configuration.filter = pick.video ? .videos : .images
        configuration.selectionLimit = pick.multiple ? 0 : 1
        let picker = PHPickerViewController(configuration: configuration)
        let holder = PhotoPickerHolder { results in
            Task {
                guard !results.isEmpty else {
                    await MainActor.run { done(.failure(.reason(EffectReason.cancelled))) }
                    return
                }
                do {
                    var items: [Centraid_Core_V1_ShellPickedItem] = []
                    for result in results {
                        guard let item = try await copyPhoto(result.itemProvider, temporary: pick.temporary) else { throw CocoaError(.fileReadUnknown) }
                        items.append(item)
                    }
                    await MainActor.run { done(pickerResult(items)) }
                } catch {
                    await MainActor.run { done(.failure(.reason(EffectReason.unreadable))) }
                }
            }
        }
        picker.delegate = holder
        photoHolders.append(holder)
        present(picker, holder)
    }

    /// False while the camera is refused, which `done` hears, or still being asked for, which ends in `then`.
    private static func mayUseCamera(
        _ done: @escaping (Result<[Centraid_Core_V1_ShellPickedItem], Failure>) -> Void,
        then: @escaping @MainActor () -> Void
    ) -> Bool {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .denied: done(.failure(.reason(EffectReason.denied)))
        case .restricted: done(.failure(.reason(EffectReason.unavailable)))
        case .notDetermined:
            Task {
                guard await AVCaptureDevice.requestAccess(for: .video) else {
                    return done(.failure(.reason(EffectReason.denied)))
                }
                then()
            }
        default: return true
        }
        return false
    }

    /// One photo from the camera, with what the camera wrote about it, kept out of the phone's own library.
    static func takePhoto(
        temporary: Bool,
        _ done: @escaping (Result<[Centraid_Core_V1_ShellPickedItem], Failure>) -> Void
    ) {
        guard UIImagePickerController.isSourceTypeAvailable(.camera) else {
            done(.failure(.reason(EffectReason.unavailable)))
            return
        }
        guard mayUseCamera(done, then: { takePhoto(temporary: temporary, done) }) else { return }
        let camera = UIImagePickerController()
        camera.sourceType = .camera
        let holder = CameraHolder { info in
            guard let info else { return done(.failure(.reason(EffectReason.cancelled))) }
            do { done(.success([try takenPhoto(info, temporary: temporary)])) }
            catch {
                done(.failure(.reason(EffectReason.ofWrite(error, otherwise: EffectReason.unwritable))))
            }
        }
        cameraHolders.append(holder)
        holder.onFinish = { cameraHolders.removeAll { $0 === holder } }
        camera.delegate = holder
        FrontPage.present(camera) { if !$0 { holder.finish(nil) } }
    }

    static func takenPhoto(
        _ info: [UIImagePickerController.InfoKey: Any],
        temporary: Bool = false
    ) throws -> Centraid_Core_V1_ShellPickedItem {
        guard let image = (info[.originalImage] as? UIImage)?.cgImage else { throw CocoaError(.fileReadCorruptFile) }
        let place = try Place(in: "room-picks", ext: "jpg", temporary: temporary)
        let file = place.url
        var about = info[.mediaMetadata] as? [CFString: Any] ?? [:]
        about[kCGImageDestinationLossyCompressionQuality] = 0.95
        let data = NSMutableData()
        guard let writer = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil) else {
            throw CocoaError(.fileWriteUnknown)
        }
        CGImageDestinationAddImage(writer, image, about as CFDictionary)
        guard CGImageDestinationFinalize(writer) else { throw CocoaError(.fileWriteUnknown) }
        try data.write(to: file, options: .atomic)
        try place.protect()
        var item = Centraid_Core_V1_ShellPickedItem()
        item.path = file.path
        item.name = file.lastPathComponent
        item.mediaType = "image/jpeg"
        item.size = UInt64(data.length)
        return item
    }

    static func scanDocument(
        temporary: Bool,
        _ done: @escaping (Result<[Centraid_Core_V1_ShellPickedItem], Failure>) -> Void
    ) {
        guard VNDocumentCameraViewController.isSupported else { done(.failure(.reason(EffectReason.unavailable))); return }
        guard mayUseCamera(done, then: { scanDocument(temporary: temporary, done) }) else { return }
        let scanner = VNDocumentCameraViewController()
        let holder = DocumentScannerHolder(temporary: temporary) { result in done(result) }
        scanner.delegate = holder
        scannerHolders.append(holder)
        present(scanner, holder)
    }

    private static func copyPhoto(_ provider: NSItemProvider, temporary: Bool) async throws -> Centraid_Core_V1_ShellPickedItem? {
        guard let type = provider.registeredTypeIdentifiers.first(where: { UTType($0)?.conforms(to: .image) == true || UTType($0)?.conforms(to: .movie) == true }) else { throw CocoaError(.fileReadUnknown) }
        return try await withCheckedThrowingContinuation { continuation in
            provider.loadFileRepresentation(forTypeIdentifier: type) { source, error in
                if let error { continuation.resume(throwing: error); return }
                guard let source else { continuation.resume(throwing: error ?? CocoaError(.fileReadUnknown)); return }
                do {
                    let ext = source.pathExtension.isEmpty ? (UTType(type)?.preferredFilenameExtension ?? "bin") : source.pathExtension
                    let place = try Place(in: "room-picks", ext: ext, temporary: temporary)
                    let destination = place.url
                    try FileManager.default.copyItem(at: source, to: destination)
                    try place.protect()
                    var item = Centraid_Core_V1_ShellPickedItem()
                    item.path = destination.path
                    item.name = source.lastPathComponent
                    item.mediaType = UTType(type)?.preferredMIMEType ?? "application/octet-stream"
                    item.size = UInt64((try? destination.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
                    continuation.resume(returning: item)
                } catch { continuation.resume(throwing: error) }
            }
        }
    }

    static func pickPaths(
        _ pick: Centraid_Core_V1_ShellPickFile,
        _ done: @escaping (Result<[Centraid_Core_V1_ShellPickedItem], Failure>) -> Void
    ) {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: contentTypes(pick.types))
        picker.allowsMultipleSelection = pick.multiple
        let holder = PickerHolder { urls in
            guard !urls.isEmpty else { done(.failure(.reason(EffectReason.cancelled))); return }
            do {
                var items: [Centraid_Core_V1_ShellPickedItem] = []
                for source in urls {
                    let scoped = source.startAccessingSecurityScopedResource()
                    defer { if scoped { source.stopAccessingSecurityScopedResource() } }
                    items.append(try pick.temporary ? copyForReading(source) : copyPickedFile(source))
                }
                done(.success(items))
            } catch {
                done(.failure(.reason(EffectReason.unreadable)))
            }
        }
        present(picker, holder)
    }

    static func pickFolders(_ done: @escaping ([URL]) -> Void) {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.folder])
        picker.allowsMultipleSelection = true
        present(picker, PickerHolder(done))
    }

    /// WHAT `ShellPickFile.types` MEANS TO THE PICKER: a media type or an extension (with or without
    /// its dot) becomes the `UTType` the system knows for it. The member is never locked out of a
    /// file Rust asked for: an entry the system cannot map, or an empty `accept`, opens the picker
    /// to every file (`.item`).
    static func contentTypes(_ accept: [String]) -> [UTType] {
        var types: [UTType] = []
        for entry in accept {
            let named = entry.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            // UTType(mimeType:) resolves specific types only. A family such as image/* would
            // otherwise fall through to .item and make a movie selectable in an image picker.
            let type: UTType?
            switch named {
            case "": continue
            case "*/*": return [.item]
            case "image/*": type = .image
            case "video/*": type = .movie
            case "audio/*": type = .audio
            case "text/*": type = .text
            default:
                type = named.contains("/")
                    ? UTType(mimeType: named)
                    : UTType(filenameExtension: named.hasPrefix(".") ? String(named.dropFirst()) : named)
            }
            guard let type, !type.isDynamic else { return [.item] }
            types.append(type)
        }
        return types.isEmpty ? [.item] : types
    }

    private static let exportPrefix = "centraid-export-"
    private nonisolated static let importPrefix = "centraid-import-"

    static func shareDirectory(fileManager: FileManager = .default) -> URL {
        fileManager.temporaryDirectory.appendingPathComponent("Share", isDirectory: true)
    }

    static func previewDirectory(fileManager: FileManager = .default) -> URL {
        fileManager.temporaryDirectory.appendingPathComponent("Preview", isDirectory: true)
    }

    static func temporaryExportURL(name: String, fileManager: FileManager = .default) throws -> URL {
        let directory = fileManager.temporaryDirectory
            .appendingPathComponent("\(exportPrefix)\(UUID().uuidString)", isDirectory: true)
        try fileManager.createDirectory(at: directory, withIntermediateDirectories: true)
        try fileManager.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: directory.path)
        let lastComponent = URL(fileURLWithPath: name).lastPathComponent
        return directory.appendingPathComponent(lastComponent.isEmpty ? "locker" : lastComponent)
    }

    static func removeTemporaryExport(at file: URL, fileManager: FileManager = .default) {
        try? fileManager.removeItem(at: file.deletingLastPathComponent())
    }

    /// An app killed while the save sheet is up, or before the core has read a chosen file, leaves
    /// its copy behind, and that copy may hold the recovery key or a Locker's passwords.
    static func removeAbandonedCopies(fileManager: FileManager = .default) {
        try? fileManager.removeItem(at: shareDirectory(fileManager: fileManager))
        try? fileManager.removeItem(at: previewDirectory(fileManager: fileManager))
        let temporary = fileManager.temporaryDirectory
        let names = (try? fileManager.contentsOfDirectory(atPath: temporary.path)) ?? []
        for name in names {
            let file = temporary.appendingPathComponent(name)
            if name.hasPrefix(exportPrefix) || name.hasPrefix(importPrefix) {
                try? fileManager.removeItem(at: file)
            } else if PhoneLibrary.isTemporaryExport(name),
                      (try? file.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true {
                try? fileManager.removeItem(at: file)
            }
        }
    }

    static func save(
        _ save: Centraid_Core_V1_SaveFile,
        _ done: @escaping (Centraid_Core_V1_EffectResult.OneOf_Outcome) -> Void
    ) {
        let url: URL
        do { url = try temporaryExportURL(name: save.name) }
        catch {
            done(.failed(ScreenStore.failure(EffectReason.ofWrite(error, otherwise: EffectReason.failed))))
            return
        }
        do {
            try save.content.write(to: url, options: [.completeFileProtection])
        } catch {
            removeTemporaryExport(at: url)
            done(.failed(ScreenStore.failure(EffectReason.ofWrite(error, otherwise: EffectReason.failed))))
            return
        }
        let picker = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
        let holder = PickerHolder { urls in
            removeTemporaryExport(at: url)
            done(urls.isEmpty ? .failed(ScreenStore.failure(EffectReason.cancelled, cancelled: true)) : .done(Centraid_Core_V1_EffectDone()))
        }
        present(picker, holder)
    }

    /// `SaveFilePath` (a streamed export, too large to hold in memory): the file the core staged is
    /// renamed in place to the name the member sees (a move within the app's container, not a copy),
    /// protected, and offered to the save sheet, which COPIES it from disk (`asCopy`), so no byte
    /// of it passes through memory here. The staged file is removed whatever the answer was.
    static func savePath(
        _ save: Centraid_Core_V1_SaveFilePath,
        _ done: @escaping (Centraid_Core_V1_EffectResult.OneOf_Outcome) -> Void
    ) {
        let manager = FileManager.default
        let staged = URL(fileURLWithPath: save.path)
        let url: URL
        do { url = try temporaryExportURL(name: save.name.isEmpty ? staged.lastPathComponent : save.name, fileManager: manager) }
        catch {
            try? manager.removeItem(at: staged)
            done(.failed(ScreenStore.failure(EffectReason.ofWrite(error, otherwise: EffectReason.failed))))
            return
        }
        do {
            try manager.moveItem(at: staged, to: url)
            try manager.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: url.path)
        } catch {
            try? manager.removeItem(at: staged)
            removeTemporaryExport(at: url, fileManager: manager)
            done(.failed(ScreenStore.failure(EffectReason.ofWrite(error, otherwise: EffectReason.failed))))
            return
        }
        let picker = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
        let holder = PickerHolder { urls in
            removeTemporaryExport(at: url)
            done(urls.isEmpty ? .failed(ScreenStore.failure(EffectReason.cancelled, cancelled: true)) : .done(Centraid_Core_V1_EffectDone()))
        }
        present(picker, holder)
    }

    static func copyPickedFile(_ source: URL) throws -> Centraid_Core_V1_ShellPickedItem {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("room-picks", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let destination = source.pathExtension.isEmpty
            ? directory.appendingPathComponent(UUID().uuidString)
            : directory.appendingPathComponent(UUID().uuidString).appendingPathExtension(source.pathExtension)
        return try copyPicked(source, to: destination, protection: .completeUntilFirstUserAuthentication)
    }

    /// Where a picked file goes. The core deletes a temporary one as soon as it has read it.
    struct Place: Sendable {
        let url: URL
        let protection: FileProtectionType

        init(in folder: String, ext: String, temporary: Bool) throws {
            let root = FileManager.default.temporaryDirectory
            let name = UUID().uuidString
            if temporary {
                url = root.appendingPathComponent("\(importPrefix)\(name)")
                protection = .complete
            } else {
                let directory = root.appendingPathComponent(folder, isDirectory: true)
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                url = directory.appendingPathComponent(name).appendingPathExtension(ext)
                protection = .completeUntilFirstUserAuthentication
            }
        }

        func protect() throws {
            try FileManager.default.setAttributes([.protectionKey: protection], ofItemAtPath: url.path)
        }
    }

    /// For `ShellPickFile.temporary`: the core deletes this copy as soon as it has read it.
    static func copyForReading(_ source: URL) throws -> Centraid_Core_V1_ShellPickedItem {
        let destination = FileManager.default.temporaryDirectory.appendingPathComponent("\(importPrefix)\(UUID().uuidString)")
        return try copyPicked(source, to: destination, protection: .complete)
    }

    private static func copyPicked(
        _ source: URL,
        to destination: URL,
        protection: FileProtectionType
    ) throws -> Centraid_Core_V1_ShellPickedItem {
        var coordinationError: NSError?
        var copyError: Error?
        NSFileCoordinator().coordinate(readingItemAt: source, options: [], error: &coordinationError) { readable in
            do {
                try FileManager.default.copyItem(at: readable, to: destination)
                try FileManager.default.setAttributes(
                    [.protectionKey: protection],
                    ofItemAtPath: destination.path
                )
            } catch {
                copyError = error
            }
        }
        if let copyError {
            try? FileManager.default.removeItem(at: destination)
            throw copyError
        }
        if let coordinationError {
            try? FileManager.default.removeItem(at: destination)
            throw coordinationError
        }
        var picked = Centraid_Core_V1_ShellPickedItem()
        picked.path = destination.path
        picked.name = source.lastPathComponent
        picked.mediaType = UTType(filenameExtension: source.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
        picked.size = UInt64((try? destination.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
        return picked
    }

    private static func present(_ picker: UIDocumentPickerViewController, _ holder: PickerHolder) {
        holders.append(holder)
        holder.onFinish = { holders.removeAll { $0 === holder } }
        picker.delegate = holder
        FrontPage.present(picker) { if !$0 { holder.finish([]) } }
    }

    private static func present(_ picker: PHPickerViewController, _ holder: PhotoPickerHolder) {
        photoHolders.append(holder)
        holder.onFinish = { photoHolders.removeAll { $0 === holder } }
        picker.delegate = holder
        FrontPage.present(picker) { if !$0 { holder.finish([]) } }
    }

    private static func present(_ picker: VNDocumentCameraViewController, _ holder: DocumentScannerHolder) {
        scannerHolders.append(holder)
        holder.onFinish = { scannerHolders.removeAll { $0 === holder } }
        picker.delegate = holder
        FrontPage.present(picker) { if !$0 { holder.finish(.failure(.reason(EffectReason.unavailable))) } }
    }

    final class PickerHolder: NSObject, UIDocumentPickerDelegate {
        private let result: ([URL]) -> Void
        var onFinish: () -> Void = {}

        init(_ result: @escaping ([URL]) -> Void) { self.result = result }

        func finish(_ urls: [URL]) {
            result(urls)
            onFinish()
        }

        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) { finish(urls) }
        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { finish([]) }
    }

    @MainActor
    private final class PhotoPickerHolder: NSObject, PHPickerViewControllerDelegate {
        let done: ([PHPickerResult]) -> Void
        var onFinish: () -> Void = {}
        init(done: @escaping ([PHPickerResult]) -> Void) { self.done = done }
        func finish(_ results: [PHPickerResult]) { done(results); onFinish() }
        @MainActor func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
            picker.dismiss(animated: true) { self.finish(results) }
        }
    }

    private final class CameraHolder: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let done: ([UIImagePickerController.InfoKey: Any]?) -> Void
        var onFinish: () -> Void = {}
        init(done: @escaping ([UIImagePickerController.InfoKey: Any]?) -> Void) { self.done = done }
        func finish(_ info: [UIImagePickerController.InfoKey: Any]?) { done(info); onFinish() }
        func imagePickerController(
            _ camera: UIImagePickerController,
            didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
        ) {
            camera.dismiss(animated: true) { self.finish(info) }
        }
        func imagePickerControllerDidCancel(_ camera: UIImagePickerController) {
            camera.dismiss(animated: true) { self.finish(nil) }
        }
    }

    static func combinedScanPDF(images: [UIImage]) -> Data? {
        guard !images.isEmpty else { return nil }
        let document = PDFDocument()
        for (index, image) in images.enumerated() {
            guard let page = PDFPage(image: image) else { return nil }
            document.insert(page, at: index)
        }
        return document.dataRepresentation()
    }

    @MainActor
    private final class DocumentScannerHolder: NSObject, @MainActor VNDocumentCameraViewControllerDelegate {
        let done: (Result<[Centraid_Core_V1_ShellPickedItem], Failure>) -> Void
        let temporary: Bool
        var onFinish: () -> Void = {}
        init(temporary: Bool, done: @escaping (Result<[Centraid_Core_V1_ShellPickedItem], Failure>) -> Void) {
            self.temporary = temporary
            self.done = done
        }
        func finish(_ result: Result<[Centraid_Core_V1_ShellPickedItem], Failure>) { done(result); onFinish() }
        func documentCameraViewControllerDidCancel(_ controller: VNDocumentCameraViewController) {
            controller.dismiss(animated: true) { self.finish(.failure(.reason(EffectReason.cancelled))) }
        }
        func documentCameraViewController(_ controller: VNDocumentCameraViewController, didFailWithError error: Error) {
            controller.dismiss(animated: true) { self.finish(.failure(.reason(EffectReason.failed))) }
        }
        func documentCameraViewController(_ controller: VNDocumentCameraViewController, didFinishWith scan: VNDocumentCameraScan) {
            guard scan.pageCount > 0 else {
                controller.dismiss(animated: true) { self.finish(.failure(.reason(EffectReason.cancelled))) }
                return
            }
            do {
                let images = (0..<scan.pageCount).map { scan.imageOfPage(at: $0) }
                guard let data = FilePerformer.combinedScanPDF(images: images) else { throw CocoaError(.fileWriteUnknown) }
                let place = try Place(in: "room-scans", ext: "pdf", temporary: temporary)
                let destination = place.url
                try data.write(to: destination, options: .atomic)
                try place.protect()
                var item = Centraid_Core_V1_ShellPickedItem()
                item.path = destination.path
                item.name = KitWords.DOC_SCAN_DEFAULT_FILENAME
                item.mediaType = "application/pdf"
                item.size = UInt64(data.count)
                controller.dismiss(animated: true) { self.finish(.success([item])) }
            } catch { controller.dismiss(animated: true) { self.finish(.failure(.reason(EffectReason.unwritable))) } }
        }
    }
}

@MainActor
enum FileGrantStore {
    /// A folder's identity outlives one grant. Neither this key nor its stored UUID
    /// can reopen it. The volume, inode and birth time distinguish renames from
    /// replacements at the same path. Without all three, decline to identify it.
    static func rootKey(_ url: URL) -> String? {
        guard url.isFileURL,
              let volume = try? url.resourceValues(forKeys: [.volumeUUIDStringKey]).volumeUUIDString,
              let uuid = UUID(uuidString: volume),
              let metadata = try? FileManager.default.attributesOfItem(atPath: url.path),
              metadata[.type] as? FileAttributeType == .typeDirectory,
              let inode = metadata[.systemFileNumber] as? NSNumber, inode.uint64Value != 0,
              let birth = metadata[.creationDate] as? Date else { return nil }
        let identity = "\(uuid.uuidString):\(inode.uint64Value):\(birth.timeIntervalSinceReferenceDate.bitPattern)"
        let digest = SHA256.hash(data: Data(identity.utf8)).map { String(format: "%02x", $0) }.joined()
        return "grant.ios.root.v1.\(digest)"
    }

    struct Selection {
        private var roots: Set<String> = []
        private var references: Set<String>

        init(active: [String]) {
            references = Set(active)
        }

        /// The picker supports multiple folders. An active or repeated root is
        /// already covered. A retired one gets a new, independently revocable grant.
        @MainActor
        mutating func pick(_ url: URL, lookup: (String) async -> String?) async throws -> Grant? {
            var previous: String?
            if let key = FileGrantStore.rootKey(url) {
                guard roots.insert(key).inserted else { return nil }
                if let ref = await lookup(key), UUID(uuidString: ref)?.uuidString.lowercased() == ref {
                    guard references.insert(ref).inserted else { return nil }
                    previous = ref
                }
            }
            return try FileGrantStore.make(url: url, previousRef: previous)
        }
    }

    struct Grant {
        let ref: String
        let label: String
        let bookmark: Data
        /// Sent only in the initial picker snapshot. Never part of a saved credential.
        var previousRef: String?

        func pickedOrigin(cursor: String) -> [String: String] {
            var origin = ["ref": ref, "label": label, "cursor": cursor]
            origin["previous_ref"] = previousRef
            return origin
        }
    }
    private struct Persisted: Codable {
        let v: Int
        let label: String
        let bookmark: String
    }
    static func make(url: URL, previousRef: String? = nil) throws -> Grant {
        Grant(ref: UUID().uuidString.lowercased(), label: url.lastPathComponent,
              bookmark: try url.bookmarkData(), previousRef: previousRef)
    }
    static func encode(_ grant: Grant) -> String? {
        let persisted = Persisted(v: 1, label: grant.label, bookmark: grant.bookmark.base64EncodedString())
        return (try? JSONEncoder().encode(persisted)).flatMap { String(data: $0, encoding: .utf8) }
    }
    static func decode(ref: String, value: String) -> Grant? {
        guard let data = value.data(using: .utf8),
              let persisted = try? JSONDecoder().decode(Persisted.self, from: data),
              persisted.v == 1,
              let bookmark = Data(base64Encoded: persisted.bookmark) else { return nil }
        return Grant(ref: ref, label: persisted.label, bookmark: bookmark)
    }

    static func resolve(_ grant: Grant) throws -> (url: URL, refreshed: Grant) {
        var stale = false
        let url = try URL(
            resolvingBookmarkData: grant.bookmark,
            options: [],
            relativeTo: nil,
            bookmarkDataIsStale: &stale
        )
        let refreshed = try refreshedGrant(grant, url: url, stale: stale)
        return (url, refreshed)
    }

    static func refreshedGrant(
        _ grant: Grant,
        url: URL,
        stale: Bool,
        makeBookmark: (URL) throws -> Data = { try $0.bookmarkData() }
    ) throws -> Grant {
        guard stale else { return grant }
        return Grant(ref: grant.ref, label: grant.label, bookmark: try makeBookmark(url))
    }
}
#endif
