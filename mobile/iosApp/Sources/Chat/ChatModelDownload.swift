import CryptoKit
import Foundation

extension Notification.Name {
    static let chatModelFilesChanged = Notification.Name("centraid.chat.modelFilesChanged")
}

// THE ONLY THING CENTRAID EVER FETCHES: THE ON-DEVICE CHAT'S UNIFIED
// `(base + mmproj + adapter)` BUNDLE, IN ONE SETUP/UPDATE FLOW.
//
// Rust names each file to fetch (`ModelDownload` / `AssistFile`: url, file name, SHA-256 digest,
// size and directory). Everything else is iOS's and is here: where the file lands, the session,
// the hash, and the iCloud exclusion.

/// A pause that met no running transfer, remembered so the file that follows it does not start.
struct PausedIdle: Equatable, Sendable {
    private var held: [String: String] = [:]

    mutating func note(directory: String, fileName: String) { held[directory] = fileName }

    mutating func stops(directory: String, fileName: String) -> Bool {
        guard let paused = held.removeValue(forKey: directory) else { return false }
        return paused != fileName
    }
}

/// WHICH FILE A TRANSFER IS, as the effect named it. It rides on the task
/// (`taskDescription`, encoded), so the delegate knows what landed without a table of its own.
struct ChatAsset: Codable, Hashable, Sendable {
    let vision: Bool
    let url: String
    let fileName: String
    let sha256: String
    let bytes: UInt64
    let directory: String
    let transferID: String?
    let allowCellular: Bool

    init(_ download: Centraid_Core_V1_ModelDownload) {
        allowCellular = download.allowCellular
        vision = download.vision
        url = download.url
        fileName = download.fileName
        sha256 = download.sha256
        bytes = download.bytes
        directory = download.modelsDir
        transferID = nil
    }

    init(_ file: Centraid_Core_V1_AssistFile, directory: String = ChatModelStore.directory.path) {
        allowCellular = file.allowMobileData && !file.waitsForWifi
        vision = false
        url = file.url
        fileName = file.fileName
        sha256 = file.digest.isEmpty ? file.sha256 : file.digest
        bytes = file.bytes
        self.directory = directory
        transferID = nil
    }

    init(
        vision: Bool = false,
        url: String,
        fileName: String,
        sha256: String,
        bytes: UInt64,
        directory: String,
        allowCellular: Bool = false,
        transferID: String? = nil
    ) {
        self.vision = vision
        self.url = url
        self.fileName = fileName
        self.sha256 = sha256
        self.bytes = bytes
        self.directory = directory
        self.allowCellular = allowCellular
        self.transferID = transferID
    }

    var staging: String { ".download-\(sha256)-\(transferID ?? "unbound").part" }

    var directoryURL: URL { URL(fileURLWithPath: directory, isDirectory: true) }
    var key: String { "\(directory)|\(fileName)|\(sha256)" }
    var isValid: Bool {
        guard let url = URL(string: url), url.scheme?.lowercased() == "https", url.host != nil,
              url.user == nil, url.password == nil,
              fileName == URL(fileURLWithPath: fileName).lastPathComponent,
              !fileName.isEmpty, fileName != ".", fileName != "..",
              !fileName.contains("\\"), bytes > 0,
              sha256.count == 64, sha256.allSatisfy({ $0.isHexDigit }),
              directoryURL.standardizedFileURL == ChatModelStore.directory.standardizedFileURL
        else { return false }
        return true
    }

    var encoded: String? {
        (try? JSONEncoder().encode(self)).flatMap { String(data: $0, encoding: .utf8) }
    }

    func forTransfer(_ id: String) -> ChatAsset {
        ChatAsset(
            vision: vision,
            url: url,
            fileName: fileName,
            sha256: sha256,
            bytes: bytes,
            directory: directory,
            allowCellular: allowCellular,
            transferID: id
        )
    }

    static func decode(_ text: String?) -> ChatAsset? {
        text.flatMap { $0.data(using: .utf8) }.flatMap { try? JSONDecoder().decode(ChatAsset.self, from: $0) }
    }
}

/// WHERE THE MODEL BUNDLE AND KV-CARTRIDGE CACHE LIVE ON THIS PHONE.
enum ChatModelStore {
    /// `Application Support/models/`. Not Documents (a member never sees it in Files) and not
    /// Caches (iOS may evict a cache under pressure, and the file is half a gigabyte the member
    /// chose to fetch). Rust is told this directory when the tab opens and names the files in it.
    static var directory: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("models", isDirectory: true)
    }

    /// Disk-backed KV-Cartridge static-prefix cache directory.
    static var cacheDirectory: URL {
        directory.appendingPathComponent("kv-cache", isDirectory: true)
    }

    /// Create the directory and keep it out of iCloud backup: half a gigabyte that can be fetched
    /// again is not what a member's backup is for, and iOS does not inherit the flag, so the file
    /// is marked in its own right too.
    static func prepareDirectory() {
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: cacheDirectory, withIntermediateDirectories: true)
        excludeFromBackup(directory)
        excludeFromBackup(cacheDirectory)
    }

    /// Delete a file Rust no longer needs. Only a bare name inside this phone's models directory:
    /// Rust's `models_dir` is never trusted to point anywhere else.
    @discardableResult
    static func deleteFile(named name: String, in directory: String) -> Bool {
        guard URL(fileURLWithPath: directory, isDirectory: true).standardizedFileURL == self.directory.standardizedFileURL,
              !name.isEmpty, name != ".", name != "..", !name.contains("/"), !name.contains("\\"),
              name == URL(fileURLWithPath: name).lastPathComponent
        else { return false }
        let target = self.directory.appendingPathComponent(name)
        let gone = !FileManager.default.fileExists(atPath: target.path) || (try? FileManager.default.removeItem(at: target)) != nil
        if gone { NotificationCenter.default.post(name: .chatModelFilesChanged, object: nil) }
        return gone
    }

    static func resumeURL(for asset: ChatAsset) -> URL {
        // Foundation's resume blob retains the original request's cellular policy.
        let network = asset.allowCellular ? "mobile" : "wifi"
        return directory.appendingPathComponent(".resume-\(asset.sha256)-\(network)")
    }

    static func keepResumeData(_ data: Data, for asset: ChatAsset) {
        prepareDirectory()
        try? data.write(to: resumeURL(for: asset), options: .atomic)
    }

    static func takeResumeData(for asset: ChatAsset) -> Data? {
        let url = resumeURL(for: asset)
        defer { try? FileManager.default.removeItem(at: url) }
        return try? Data(contentsOf: url)
    }

    static func excludeFromBackup(_ url: URL) {
        var target = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? target.setResourceValues(values)
    }

    static func isUnifiedBundleOffer(_ offer: Centraid_Core_V1_AssistOffer) -> Bool {
        offer == .bundle || offer == .model || offer == .adapterOnly
    }

    static func loadRequest(
        modelPath: String,
        projectorPath: String = "",
        adapterPath: String = "",
        cacheDir: String = cacheDirectory.path
    ) -> Centraid_Core_V1_Request {
        var load = Centraid_Core_V1_AssistLoadRequest()
        load.modelPath = modelPath
        load.projectorPath = projectorPath
        load.adapterPath = adapterPath
        load.cacheDir = cacheDir
        var assist = Centraid_Core_V1_AssistRequest()
        assist.kind = .load(load)
        var request = Centraid_Core_V1_Request()
        request.kind = .assist(assist)
        return request
    }
}

/// THE MODEL AND PROJECTOR DOWNLOADS, ON AN ORDINARY SESSION.
///
/// Not a background `URLSession`: the app has exactly ONE, the upload mover's
/// (`BackgroundUploads.swift`, #1080 ruling 2), and `AppDelegate`
/// answers any other session's events at once. So a transfer runs while the app does and one the
/// system ends with the app is started again from the step's "Download model" (`start` picks up a
/// task this launch still holds).
///
/// What arrives is verified before it is kept: it is moved to a staging file inside the models
/// directory (the system deletes its own copy when the delegate returns), hashed in 1 MB reads,
/// and renamed into place only when the digest is the one Rust named. A mismatch is deleted and
/// dropped, so a truncated file or an error page can never reach the core
/// as a model.
final class ChatModelDownloader: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    enum WaitResult: Equatable, Sendable {
        case kept
        case failed
        case cancelled
    }

    static let shared = ChatModelDownloader()

    /// The asset a task is fetching.
    private func asset(of task: URLSessionTask) -> ChatAsset? {
        ChatAsset.decode(task.taskDescription)
    }

    @MainActor private lazy var session: URLSession = {
        let configuration = URLSessionConfiguration.default
        configuration.waitsForConnectivity = true
        return URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
    }()

    /// WHICH TRANSFERS MAY USE MOBILE DATA (by `vision`): the member's word, for the transfer that is
    /// going. Without it a transfer is held (suspended) while the phone is on mobile data and goes on
    /// by itself when Wi-Fi comes back (#1188 download rules).
    @MainActor private var cellularAllowed: Set<String> = []
    @MainActor private var retries: [String: Int] = [:]
    @MainActor private var waiting: [String: (asset: ChatAsset, task: Task<Void, Never>)] = [:]
    @MainActor private var starting: [String: ChatAsset] = [:]
    @MainActor private var watching = false
    @MainActor private struct Waiter {
        let id: UUID
        let continuation: CheckedContinuation<WaitResult, Never>
        let cancelTransfer: @MainActor () -> Void
    }
    @MainActor private var completionWaiters: [String: [Waiter]] = [:]
    @MainActor private var activeTransferIDs: [String: String] = [:]
    /// Bytes so far for a running transfer, and whether it is held for Wi-Fi.
    @MainActor var onProgress: ((ChatAsset, UInt64, UInt64, Bool) -> Void)?
    @MainActor private var pausedKeys: Set<String> = []
    @MainActor private var pausedIdle = PausedIdle()
    /// Transfers kept off the network until Wi-Fi comes or the member allows mobile data. A task's
    /// `suspend()` does not stop bytes already on their way, so a held transfer has no task: it is
    /// cancelled with its resume data kept, and started again from it.
    @MainActor private var held: [String: ChatAsset] = [:]
    @MainActor private var cancelling: Set<String> = []
    private let redirectLock = NSLock()
    private var redirectCounts: [Int: Int] = [:]

    /// Hold or let go each transfer by the network now and the member's word.
    @MainActor func enforce() {
        let onMobileData = ChatDeviceWatcher.shared.network == .cellular
        session.getAllTasks { [weak self] tasks in
            guard let self else { return }
            DispatchQueue.main.async {
                for task in tasks {
                    guard let asset = self.asset(of: task) else { continue }
                    let allowed = !onMobileData || self.cellularAllowed.contains(asset.key)
                    if allowed, task.state == .suspended { task.resume() }
                    if !allowed, task.state == .running || task.state == .suspended,
                       let download = task as? URLSessionDownloadTask {
                        self.hold(download, asset)
                    }
                }
                for (key, asset) in self.held where !self.cancelling.contains(key)
                    && (!onMobileData || self.cellularAllowed.contains(key)) {
                    self.held[key] = nil
                    self.start(asset)
                }
            }
        }
    }

    @MainActor private func hold(_ task: URLSessionDownloadTask, _ asset: ChatAsset) {
        held[asset.key] = asset
        cancelling.insert(asset.key)
        let received = UInt64(max(0, task.countOfBytesReceived))
        Task { @MainActor [weak self] in
            if let data = await task.cancelByProducingResumeData() { ChatModelStore.keepResumeData(data, for: asset) }
            self?.cancelling.remove(asset.key)
            self?.onProgress?(asset, received, asset.bytes, true)
            self?.enforce()
        }
    }

    /// Start the transfer of `asset`, or pick up the one already running.
    @MainActor func start(_ asset: ChatAsset) {
        guard asset.isValid, asset.encoded != nil else { finishWithoutTransfer(asset, kept: false); return }
        held[asset.key] = nil
        ChatModelStore.prepareDirectory()
        if asset.allowCellular { cellularAllowed.insert(asset.key) } else { cellularAllowed.remove(asset.key) }
        if let deferred = waiting[asset.key], let id = deferred.asset.transferID {
            waiting[asset.key] = (asset.forTransfer(id), deferred.task)
            return
        }
        guard starting.updateValue(asset, forKey: asset.key) == nil else { return }
        if !watching {
            watching = true
            NotificationCenter.default.addObserver(forName: .chatNetworkChanged, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.enforce() }
            }
        }
        let session = session
        session.getAllTasks { [weak self] tasks in
            Task { @MainActor [weak self] in
                guard let self, let asset = self.starting.removeValue(forKey: asset.key) else { return }
                if let running = tasks.first(where: {
                    self.asset(of: $0)?.key == asset.key && ($0.state == .running || $0.state == .suspended)
                }) {
                    var runningAsset = self.asset(of: running) ?? asset
                    if runningAsset.allowCellular == asset.allowCellular {
                        if runningAsset.transferID == nil {
                            runningAsset = self.trackTransfer(runningAsset, task: running)
                        }
                        self.activeTransferIDs[asset.key] = runningAsset.transferID
                        running.resume()
                        self.enforce()
                        return
                    }
                    if let download = running as? URLSessionDownloadTask {
                        let oldAsset = runningAsset
                        download.cancel(byProducingResumeData: { data in
                            if let data { ChatModelStore.keepResumeData(data, for: oldAsset) }
                        })
                    } else {
                        running.cancel()
                    }
                }
                guard let url = URL(string: asset.url), asset.isValid else {
                    self.finishWithoutTransfer(asset, kept: false)
                    return
                }
                let transferAsset = asset.forTransfer(UUID().uuidString)
                self.pausedKeys.remove(asset.key)
                let task: URLSessionDownloadTask
                if let resume = ChatModelStore.takeResumeData(for: asset) {
                    task = session.downloadTask(withResumeData: resume)
                } else {
                    var request = URLRequest(url: url)
                    request.allowsCellularAccess = asset.allowCellular
                    task = session.downloadTask(with: request)
                }
                _ = self.trackTransfer(transferAsset, task: task)
                task.resume()
                self.enforce()
            }
        }
    }

    private static let verification = BlockingIO("model-verification")
    @MainActor private var checks: [UUID: (fileName: String, task: Task<Bool, Never>)] = [:]

    @MainActor func startAndWait(_ asset: ChatAsset) async -> WaitResult {
        guard asset.isValid, asset.encoded != nil else { return .failed }
        guard !Task.isCancelled else { return .cancelled }
        if pausedIdle.stops(directory: asset.directory, fileName: asset.fileName) { return .cancelled }
        let final = asset.directoryURL.appendingPathComponent(asset.fileName)
        let id = UUID()
        let check = Task { await Self.verification.run { Self.verified(final, asset: asset) } }
        checks[id] = (asset.fileName, check)
        let verified = await withTaskCancellationHandler(operation: { await check.value }, onCancel: { check.cancel() })
        checks[id] = nil
        guard !Task.isCancelled, !check.isCancelled else { return .cancelled }
        if verified { return .kept }
        return await waitForTransfer(
            asset,
            startTransfer: { self.start(asset) },
            cancelTransfer: { self.cancelTransfer(key: asset.key) }
        )
    }

    @MainActor
    func waitForTransfer(
        _ asset: ChatAsset,
        startTransfer: @escaping @MainActor () -> Void,
        cancelTransfer: @escaping @MainActor () -> Void
    ) async -> WaitResult {
        let id = UUID()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                if Task.isCancelled { continuation.resume(returning: .cancelled); return }
                completionWaiters[asset.key, default: []].append(Waiter(
                    id: id,
                    continuation: continuation,
                    cancelTransfer: cancelTransfer
                ))
                startTransfer()
            }
        } onCancel: {
            Task { @MainActor [weak self] in self?.cancelWaiter(id, key: asset.key) }
        }
    }

    @MainActor func finish(_ asset: ChatAsset, kept: Bool) {
        guard let transferID = asset.transferID,
              activeTransferIDs[asset.key] == transferID else { return }
        activeTransferIDs[asset.key] = nil
        waiting.removeValue(forKey: asset.key)?.task.cancel()
        retries[asset.key] = nil
        cellularAllowed.remove(asset.key)
        let waiters = completionWaiters.removeValue(forKey: asset.key) ?? []
        let result: WaitResult = kept ? .kept : pausedKeys.remove(asset.key) != nil ? .cancelled : .failed
        waiters.forEach { $0.continuation.resume(returning: result) }
    }

    @MainActor private func finishWithoutTransfer(_ asset: ChatAsset, kept: Bool) {
        guard activeTransferIDs[asset.key] == nil else { return }
        let waiters = completionWaiters.removeValue(forKey: asset.key) ?? []
        let result: WaitResult = kept ? .kept : pausedKeys.remove(asset.key) != nil ? .cancelled : .failed
        retries[asset.key] = nil
        cellularAllowed.remove(asset.key)
        waiters.forEach { $0.continuation.resume(returning: result) }
    }

    @MainActor private func cancelWaiter(_ id: UUID, key: String) {
        guard var waiters = completionWaiters[key], let index = waiters.firstIndex(where: { $0.id == id }) else { return }
        let waiter = waiters.remove(at: index)
        completionWaiters[key] = waiters.isEmpty ? nil : waiters
        waiter.continuation.resume(returning: .cancelled)
        guard waiters.isEmpty else { return }
        waiter.cancelTransfer()
    }

    @MainActor private func cancelTransfer(key: String) {
        starting.removeValue(forKey: key)
        if let deferred = waiting[key] {
            finish(deferred.asset, kept: false)
            return
        }
        guard let expectedTransferID = activeTransferIDs[key] else { return }
        session.getAllTasks { [weak self] tasks in
            Task { @MainActor [weak self] in
                guard let self, self.cancelTransferIfUnclaimed(
                    key: key,
                    expectedTransferID: expectedTransferID,
                    tasks: tasks
                ) else { return }
            }
        }
    }

    /// Stop the transfer of `fileName`, keeping what arrived so the next start resumes it.
    @MainActor func pause(fileName: String, directory: String) {
        let running = checks.values.contains { $0.fileName == fileName }
            || held.values.contains { $0.fileName == fileName }
            || starting.values.contains { $0.fileName == fileName }
            || waiting.values.contains { $0.asset.fileName == fileName }
            || activeTransferIDs.keys.contains { $0.hasPrefix("\(directory)|\(fileName)|") }
        if !running { pausedIdle.note(directory: directory, fileName: fileName) }
        for check in checks.values where check.fileName == fileName { check.task.cancel() }
        if let (key, asset) = held.first(where: { $0.value.fileName == fileName }) {
            held[key] = nil
            pausedKeys.insert(key)
            finish(asset, kept: false)
        }
        for asset in starting.values.filter({ $0.fileName == fileName }) {
            starting.removeValue(forKey: asset.key)
            pausedKeys.insert(asset.key)
            finishWithoutTransfer(asset, kept: false)
        }
        for deferred in waiting.values.filter({ $0.asset.fileName == fileName }) {
            pausedKeys.insert(deferred.asset.key)
            finish(deferred.asset, kept: false)
        }
        session.getAllTasks { [weak self] tasks in
            Task { @MainActor [weak self] in
                guard let self else { return }
                for task in tasks {
                    guard let download = task as? URLSessionDownloadTask, let asset = self.asset(of: task),
                          asset.fileName == fileName, task.state == .running || task.state == .suspended else { continue }
                    self.pausedKeys.insert(asset.key)
                    if let data = await download.cancelByProducingResumeData() {
                        ChatModelStore.keepResumeData(data, for: asset)
                    }
                }
            }
        }
    }

    @MainActor
    func trackTransfer(_ asset: ChatAsset, task: URLSessionTask) -> ChatAsset {
        let tracked = asset.transferID == nil ? asset.forTransfer(UUID().uuidString) : asset
        task.taskDescription = tracked.encoded
        activeTransferIDs[tracked.key] = tracked.transferID
        return tracked
    }

    @MainActor
    func forgetTransfer(_ asset: ChatAsset) {
        guard activeTransferIDs[asset.key] == asset.transferID else { return }
        activeTransferIDs[asset.key] = nil
    }

    @MainActor
    func cancelTransferIfUnclaimed(
        key: String,
        expectedTransferID: String,
        tasks: [URLSessionTask],
        cancel: (URLSessionTask) -> Void = { $0.cancel() }
    ) -> Bool {
        guard completionWaiters[key]?.isEmpty != false,
              activeTransferIDs[key] == expectedTransferID,
              let transfer = tasks.first(where: {
                  guard let asset = asset(of: $0) else { return false }
                  return asset.key == key && asset.transferID == expectedTransferID
              }),
              transfer.state == .running || transfer.state == .suspended else { return false }
        cancel(transfer)
        return true
    }

    private func takeRedirect(_ taskID: Int) -> Int {
        redirectLock.lock()
        defer { redirectLock.unlock() }
        let count = redirectCounts[taskID, default: 0] + 1
        redirectCounts[taskID] = count
        return count
    }

    private func clearRedirects(_ taskID: Int) {
        redirectLock.lock()
        redirectCounts.removeValue(forKey: taskID)
        redirectLock.unlock()
    }

    static func retryDelay(header: String?, attempt: Int, now: Date = Date()) -> TimeInterval? {
        let value = header?.trimmingCharacters(in: .whitespaces)
        if let value, let seconds = UInt64(value) {
            return seconds <= 900 ? TimeInterval(seconds) : nil
        }
        if let value {
            let format = DateFormatter()
            format.locale = Locale(identifier: "en_US_POSIX")
            format.timeZone = TimeZone(secondsFromGMT: 0)
            format.dateFormat = "EEE',' dd MMM yyyy HH':'mm':'ss zzz"
            if let time = format.date(from: value) {
                let seconds = max(0, time.timeIntervalSince(now))
                return seconds <= 900 ? seconds : nil
            }
        }
        return TimeInterval(1 << min(max(0, attempt), 2))
    }

    @MainActor private func rateLimited(_ asset: ChatAsset, header: String?) {
        guard let id = asset.transferID, activeTransferIDs[asset.key] == id else { return }
        let attempt = retries[asset.key, default: 0]
        guard attempt < 3, let seconds = Self.retryDelay(header: header, attempt: attempt) else {
            finish(asset, kept: false)
            return
        }
        retries[asset.key] = attempt + 1
        let task = Task { @MainActor [weak self] in
            do { try await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000)) } catch { return }
            guard let self, self.activeTransferIDs[asset.key] == id else { return }
            let next = self.waiting.removeValue(forKey: asset.key)?.asset ?? asset
            self.start(next)
        }
        waiting[asset.key] = (asset, task)
    }

    // MARK: URLSessionDownloadDelegate

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        guard let asset = asset(of: downloadTask) else { return }
        guard asset.isValid,
              let finalURL = downloadTask.response?.url,
              finalURL.scheme?.lowercased() == "https",
              finalURL.user == nil, finalURL.password == nil
        else {
            clearRedirects(downloadTask.taskIdentifier)
            Task { @MainActor [weak self] in self?.finish(asset, kept: false) }
            return
        }
        clearRedirects(downloadTask.taskIdentifier)
        ChatModelStore.prepareDirectory()
        let staging = asset.directoryURL.appendingPathComponent(asset.staging)
        try? FileManager.default.removeItem(at: staging)
        let response = downloadTask.response as? HTTPURLResponse
        let status = response?.statusCode ?? 0
        if status == 429 {
            let header = response?.value(forHTTPHeaderField: "Retry-After")
            Task { @MainActor [weak self] in self?.rateLimited(asset, header: header) }
            return
        }
        do {
            try FileManager.default.moveItem(at: location, to: staging)
        } catch {
            Task { @MainActor [weak self] in self?.finish(asset, kept: false) }
            return
        }
        guard status == 200 || status == 206 else {
            try? FileManager.default.removeItem(at: staging)
            Task { @MainActor [weak self] in self?.finish(asset, kept: false) }
            return
        }
        guard let response, status == 206 ||
              response.expectedContentLength < 0 || UInt64(response.expectedContentLength) == asset.bytes
        else {
            try? FileManager.default.removeItem(at: staging)
            Task { @MainActor [weak self] in self?.finish(asset, kept: false) }
            return
        }
        // THE HASH IS OFF THE DELEGATE QUEUE: half a gigabyte is seconds of work.
        DispatchQueue.global(qos: .utility).async {
            let kept = Self.keep(staging, as: asset)
            Task { @MainActor [weak self] in self?.finish(asset, kept: kept) }
        }
    }

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        guard let asset = asset(of: downloadTask) else { return }
        let done = UInt64(max(0, totalBytesWritten))
        Task { @MainActor [weak self] in self?.onProgress?(asset, done, asset.bytes, false) }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        clearRedirects(task.taskIdentifier)
        guard let asset = asset(of: task) else { return }
        guard let error else { return }
        let resume = (error as NSError).userInfo[NSURLSessionDownloadTaskResumeData] as? Data
        Task { @MainActor [weak self] in
            guard let self, self.held[asset.key] == nil, self.activeTransferIDs[asset.key] == asset.transferID else { return }
            if let resume { ChatModelStore.keepResumeData(resume, for: asset) }
            self.finish(asset, kept: false)
        }
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        guard let asset = asset(of: task), asset.isValid,
              let source = URL(string: asset.url), let destination = request.url,
              Self.redirectAllowed(source: source, destination: destination, redirectCount: takeRedirect(task.taskIdentifier))
        else {
            completionHandler(nil)
            if let asset = asset(of: task) { Task { @MainActor [weak self] in self?.finish(asset, kept: false) } }
            return
        }
        completionHandler(request)
    }

    static func redirectAllowed(source: URL, destination: URL, redirectCount: Int) -> Bool {
        source.scheme?.lowercased() == "https" && source.host != nil &&
            destination.scheme?.lowercased() == "https" && destination.host != nil &&
            destination.user == nil && destination.password == nil && redirectCount <= 5
    }

    // MARK: Verification

    /// Move the staged file into place when its SHA-256 is the expected one; delete it otherwise.
    static func keep(_ staging: URL, as asset: ChatAsset) -> Bool {
        guard verified(staging, asset: asset) else {
            try? FileManager.default.removeItem(at: staging)
            return false
        }
        let final = asset.directoryURL.appendingPathComponent(asset.fileName)
        do {
            if FileManager.default.fileExists(atPath: final.path) {
                _ = try FileManager.default.replaceItemAt(final, withItemAt: staging)
            } else {
                try FileManager.default.moveItem(at: staging, to: final)
            }
        } catch {
            try? FileManager.default.removeItem(at: staging)
            return false
        }
        ChatModelStore.excludeFromBackup(final)
        DispatchQueue.main.async { NotificationCenter.default.post(name: .chatModelFilesChanged, object: nil) }
        return true
    }

    static func verified(_ url: URL, asset: ChatAsset) -> Bool {
        guard !Task.isCancelled, asset.isValid,
              let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize,
              UInt64(size) == asset.bytes,
              let digest = sha256(of: url)
        else { return false }
        return digest.caseInsensitiveCompare(asset.sha256) == .orderedSame
    }

    static func sha256(of url: URL) -> String? {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? handle.close() }
        var hasher = SHA256()
        while true {
            guard !Task.isCancelled else { return nil }
            let read: Result<Data?, Swift.Error> = autoreleasepool {
                Result { try handle.read(upToCount: 1 << 20) }
            }
            guard case let .success(chunk) = read else { return nil }
            guard let chunk, !chunk.isEmpty else { break }
            hasher.update(data: chunk)
        }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }
}
