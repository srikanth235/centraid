#if os(iOS)
import AVFoundation
import CoreImage
import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers
import os

// THE PERFORMER OF `ScanCode` (#1135): read one QR code.
//
// With a camera, the scanner (`PairScannerController`, below)
// is presented over the frontmost screen, its "choose a photo" control labelled
// by Rust (`photo_label`) so a screenshot of the square is one tap away. With
// none (the simulator) the system photo picker is raised and the square is read
// out of the photo chosen. A code read is `CodeScanned{text}`; a photo that holds
// no square is `CodeScanned{}` (an outcome, not a failure); backing out, and a
// camera grant that was refused, are `EffectFailed.cancelled` — Rust leaves the
// paste field as it was. This file decides nothing and writes no copy.

@MainActor
enum PairScan {
    /// What a member sees raise: held so the picker's delegate outlives the call.
    private static var picker: PairPhotoPicker?

    static func run(
        _ scan: Centraid_Core_V1_ScanCode,
        done: @escaping (Centraid_Core_V1_EffectResult.OneOf_Outcome) -> Void
    ) {
        if PairScanner.available {
            let controller = PairScannerController()
            controller.modalPresentationStyle = .fullScreen
            controller.photoLabel = scan.photoLabel
            controller.onRead = { [weak controller] code in
                controller?.dismiss(animated: true)
                done(.codeScanned(Self.scanned(code)))
            }
            controller.onUnread = { [weak controller] in
                controller?.dismiss(animated: true)
                done(.codeScanned(Self.scanned("")))
            }
            controller.onCancel = { [weak controller] in
                controller?.dismiss(animated: true)
                done(.failed(ScreenStore.failure(EffectReason.cancelled, cancelled: true)))
            }
            // The camera screen's photo choice is the controller's own; Rust is told
            // only what it reads.
            controller.onPhoto = {}
            show(controller, done)
        } else {
            let chosen = PairPhotoPicker { code, cancelled in
                picker = nil
                if cancelled {
                    done(.failed(ScreenStore.failure(EffectReason.cancelled, cancelled: true)))
                } else {
                    done(.codeScanned(Self.scanned(code ?? "")))
                }
            }
            picker = chosen
            show(chosen.page(), done)
        }
    }

    /// A one-time code's key, over the same camera, with a picture and typing beside it.
    static func run(
        setup: Centraid_Core_V1_ShellScanCode,
        done: @escaping (Centraid_Core_V1_ShellEffectResult.OneOf_Outcome) -> Void
    ) {
        let controller = PairScannerController()
        controller.modalPresentationStyle = .fullScreen
        controller.setup = setup
        let leave: (Centraid_Core_V1_ShellEffectResult.OneOf_Outcome) -> Void = { [weak controller] outcome in
            guard let controller else { return done(outcome) }
            controller.dismiss(animated: true) { done(outcome) }
        }
        controller.onRead = { leave(.scanned(Self.shellScanned(text: $0))) }
        controller.onUnread = { leave(.scanned(Self.shellScanned(text: ""))) }
        controller.onType = { leave(.scanned(Self.shellScanned(typeInstead: true))) }
        controller.onCancel = { leave(.failed(Self.shellFailed(EffectReason.cancelled))) }
        controller.onRefused = { leave(.failed(Self.shellFailed(EffectReason.denied))) }
        FrontPage.present(controller) { shown in
            if !shown { done(.failed(Self.shellFailed(EffectReason.noWindow))) }
        }
    }

    private static func shellScanned(text: String = "", typeInstead: Bool = false) -> Centraid_Core_V1_ShellScanned {
        var scanned = Centraid_Core_V1_ShellScanned()
        scanned.text = text
        scanned.typeInstead = typeInstead
        return scanned
    }

    private static func shellFailed(_ reason: String) -> Centraid_Core_V1_ShellFailed {
        var failed = Centraid_Core_V1_ShellFailed()
        failed.reason = reason
        failed.cancelled = reason == EffectReason.cancelled
        return failed
    }

    private static func show(
        _ page: UIViewController,
        _ done: @escaping (Centraid_Core_V1_EffectResult.OneOf_Outcome) -> Void
    ) {
        FrontPage.present(page) { shown in
            guard !shown else { return }
            picker = nil
            done(.failed(ScreenStore.failure(EffectReason.noWindow)))
        }
    }

    private static func scanned(_ text: String) -> Centraid_Core_V1_CodeScanned {
        var scanned = Centraid_Core_V1_CodeScanned()
        scanned.text = text
        return scanned
    }
}

/// The system photo picker, for a phone with no camera: it needs no grant, and
/// hands back only the one photo chosen.
private final class PairPhotoPicker: NSObject, PHPickerViewControllerDelegate {
    private let finish: (String?, Bool) -> Void

    init(finish: @escaping (String?, Bool) -> Void) { self.finish = finish }

    func page() -> UIViewController {
        var config = PHPickerConfiguration()
        config.filter = .images
        config.selectionLimit = 1
        let picker = PHPickerViewController(configuration: config)
        picker.delegate = self
        return picker
    }

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        guard let provider = results.first?.itemProvider else {
            DispatchQueue.main.async { self.finish(nil, true) }
            return
        }
        provider.loadDataRepresentation(forTypeIdentifier: UTType.image.identifier) { data, _ in
            let code = data.flatMap(PairPhotoReader.read)
            DispatchQueue.main.async { self.finish(code, false) }
        }
    }
}

// MARK: - the photo

/// THE SQUARE, READ OUT OF A PHOTO — the camera-less scan, which is what a
/// phone with no camera (and the simulator) still has. Core Image's QR
/// detector over the image's data; nil when it holds no code.
enum PairPhotoReader {
    static func read(_ data: Data) -> String? {
        guard let image = CIImage(data: data, options: [.applyOrientationProperty: true]),
              let detector = CIDetector(
                  ofType: CIDetectorTypeQRCode,
                  context: nil,
                  options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]
              )
        else { return nil }
        return detector.features(in: image)
            .compactMap { ($0 as? CIQRCodeFeature)?.messageString }
            .first { !$0.isEmpty }
    }
}

// MARK: - the camera

/// THE SQUARE, READ BY THE CAMERA: an `AVCaptureMetadataOutput` for QR codes,
/// answering the first one it reads. AVFoundation rather than VisionKit's
/// `DataScannerViewController`, which needs an A12 and says nothing on the
/// phones below it; a metadata output reads a QR on every camera iOS 17 runs
/// on. The first frame's code is the answer — a scan is a deliberate act.
struct PairScanner: UIViewControllerRepresentable {
    /// The camera screen's "Choose a photo" — a screenshot of the square.
    let photoLabel: String
    let onRead: (String) -> Void
    /// `PhotoTapped`, the intent, as the picker opens.
    let onPhoto: () -> Void
    /// The photo chosen held no square.
    let onUnread: () -> Void
    let onCancel: () -> Void

    /// Whether this phone has a camera to scan with — what `Opened.camera`
    /// tells the machine. The simulator has none.
    static var available: Bool { AVCaptureDevice.default(for: .video) != nil }

    func makeUIViewController(context: Context) -> PairScannerController {
        let controller = PairScannerController()
        controller.photoLabel = photoLabel
        controller.onRead = onRead
        controller.onPhoto = onPhoto
        controller.onUnread = onUnread
        controller.onCancel = onCancel
        return controller
    }

    func updateUIViewController(_ controller: PairScannerController, context: Context) {}
}

final class PairScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate,
    PHPickerViewControllerDelegate {
    var photoLabel = ""
    var onRead: ((String) -> Void)?
    var onPhoto: (() -> Void)?
    var onUnread: (() -> Void)?
    var onCancel: (() -> Void)?
    var setup: Centraid_Core_V1_ShellScanCode?
    var onType: (() -> Void)?
    var onRefused: (() -> Void)?

    private let camera = PairCameraSession()
    private let setupCamera = SetupCodeCamera()
    private var preview: AVCaptureVideoPreviewLayer?
    private var answered = false
    private var mayCapture = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        if let setup { addSetupPage(setup) } else { addPairPage() }
        guard setup == nil || PairScanner.available else { return }
        // THE GRANT IS ASKED FOR HERE, when the member tapped Scan — never at
        // launch. A refusal closes the camera; the paste field is still there.
        AVCaptureDevice.requestAccess(for: .video) { granted in
            DispatchQueue.main.async {
                self.mayCapture = granted
                granted ? self.start() : self.refuse()
            }
        }
    }

    override var preferredStatusBarStyle: UIStatusBarStyle { .lightContent }

    private func addSetupPage(_ words: Centraid_Core_V1_ShellScanCode) {
        let page = SetupCodePage(
            words: words,
            camera: setupCamera,
            onClose: { [weak self] in self?.cancel() },
            onLight: { [weak self] in self?.turnLight() },
            onPicture: { [weak self] in self?.choosePhoto() },
            onType: { [weak self] in self?.typeInstead() }
        )
        let host = UIHostingController(rootView: page)
        host.view.backgroundColor = .clear
        host.view.translatesAutoresizingMaskIntoConstraints = false
        addChild(host)
        view.addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.topAnchor.constraint(equalTo: view.topAnchor),
            host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
        ])
        host.didMove(toParent: self)
    }

    private func turnLight() {
        setupCamera.lit = camera.setLight(!setupCamera.lit)
    }

    private func typeInstead() {
        guard !answered else { return }
        answered = true
        onType?()
    }

    private func refuse() {
        guard let onRefused else { return cancel() }
        guard !answered else { return }
        answered = true
        onRefused()
    }

    private func addPairPage() {
        let finder = PairViewfinderView()
        finder.translatesAutoresizingMaskIntoConstraints = false
        finder.isUserInteractionEnabled = false
        view.addSubview(finder)
        NSLayoutConstraint.activate([
            finder.topAnchor.constraint(equalTo: view.topAnchor),
            finder.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            finder.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            finder.trailingAnchor.constraint(equalTo: view.trailingAnchor),
        ])
        let keys = UIStackView()
        keys.axis = .vertical
        keys.spacing = 10
        keys.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(keys)
        NSLayoutConstraint.activate([
            keys.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 16),
            keys.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -16),
            keys.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -16),
        ])
        // A SCREENSHOT OF THE SQUARE, from the camera screen: the picker is
        // presented over the camera, and backing out of it returns here.
        if !photoLabel.isEmpty {
            let photo = Self.key(
                photoLabel,
                background: UIColor(AppAccent.shell.tint ?? Surface.fill),
                foreground: UIColor(AppAccent.shell.text),
                identifier: "pair-scan-photo"
            )
            photo.addAction(UIAction { [weak self] _ in self?.choosePhoto() }, for: .touchUpInside)
            keys.addArrangedSubview(photo)
        }
        let close = Self.key(KitWords.CANCEL, background: .white, foreground: .black, identifier: "pair-scan-close")
        close.addAction(UIAction { [weak self] _ in self?.cancel() }, for: .touchUpInside)
        keys.addArrangedSubview(close)
    }

    private static func key(_ title: String, background: UIColor, foreground: UIColor, identifier: String) -> UIButton {
        var look = UIButton.Configuration.filled()
        var attributed = AttributedString(title)
        attributed.font = UIFont.centraid(17, weight: .semibold)
        look.attributedTitle = attributed
        look.baseBackgroundColor = background
        look.baseForegroundColor = foreground
        look.cornerStyle = .capsule
        look.contentInsets = NSDirectionalEdgeInsets(top: 15, leading: 20, bottom: 15, trailing: 20)
        let button = UIButton(configuration: look)
        button.accessibilityIdentifier = identifier
        button.heightAnchor.constraint(greaterThanOrEqualToConstant: 52).isActive = true
        return button
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        preview?.frame = view.bounds
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard mayCapture, !answered else { return }
        if preview == nil { start() } else { camera.setRunning(true) }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        camera.setRunning(false)
        setupCamera.lit = false
    }

    private func start() {
        guard view.window != nil, !answered else { return }
        guard let layer = camera.configure(delegate: self) else {
            if setup == nil { cancel() }
            return
        }
        layer.videoGravity = .resizeAspectFill
        layer.frame = view.bounds
        view.layer.insertSublayer(layer, at: 0)
        preview = layer
        setupCamera.sees = true
        setupCamera.hasLight = camera.hasLight
        camera.setRunning(true)
    }

    nonisolated func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput objects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        // Keep AVFoundation's model objects inside its callback. Only the
        // decoded String crosses into the UI actor; delivery is installed on .main.
        guard let code = objects.compactMap({ ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }).first
        else { return }
        MainActor.assumeIsolated {
            guard !answered else { return }
            answered = true
            onRead?(code)
        }
    }

    private func choosePhoto() {
        onPhoto?()
        var config = PHPickerConfiguration()
        config.filter = .images
        config.selectionLimit = 1
        let picker = PHPickerViewController(configuration: config)
        picker.delegate = self
        present(picker, animated: true)
    }

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        guard let provider = results.first?.itemProvider else { return }
        provider.loadDataRepresentation(forTypeIdentifier: UTType.image.identifier) { data, _ in
            let code = data.flatMap(PairPhotoReader.read)
            DispatchQueue.main.async {
                guard !self.answered else { return }
                self.answered = true
                if let code { self.onRead?(code) } else { self.onUnread?() }
            }
        }
    }

    private func cancel() {
        guard !answered else { return }
        answered = true
        onCancel?()
    }
}
/// THE SQUARE TO AIM AT (PairDeviceScan): the camera dimmed outside a round-cornered square in the middle.
private final class PairViewfinderView: UIView {
    private let dim = CAShapeLayer()
    private let frameLine = CAShapeLayer()

    override init(frame: CGRect) {
        super.init(frame: frame)
        dim.fillRule = .evenOdd
        dim.fillColor = UIColor.black.withAlphaComponent(0.6).cgColor
        frameLine.fillColor = nil
        frameLine.strokeColor = UIColor.white.withAlphaComponent(0.9).cgColor
        frameLine.lineWidth = 3
        layer.addSublayer(dim)
        layer.addSublayer(frameLine)
        isAccessibilityElement = false
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func layoutSubviews() {
        super.layoutSubviews()
        let side: CGFloat = 240
        let square = CGRect(x: (bounds.width - side) / 2, y: bounds.height * 0.44 - side / 2, width: side, height: side)
        let hole = UIBezierPath(roundedRect: square, cornerRadius: 24)
        let path = UIBezierPath(rect: bounds)
        path.append(hole)
        dim.frame = bounds
        dim.path = path.cgPath
        frameLine.frame = bounds
        frameLine.path = hole.cgPath
    }
}

/// AVFoundation's session has no Sendable conformance. This narrow adapter
/// owns it, serializes every configuration/start/stop with one lock, and only
/// exposes the preview layer to UIKit. A separate checked lock records the
/// latest lifecycle intent so delayed background work cannot restart a hidden
/// camera. Framework preview rendering remains AVFoundation's responsibility.
private final class PairCameraSession: @unchecked Sendable {
    private let session = AVCaptureSession()
    private let lock = NSLock()
    private let wantsRunning = OSAllocatedUnfairLock(initialState: false)

    @MainActor
    func configure(delegate: PairScannerController) -> AVCaptureVideoPreviewLayer? {
        lock.lock()
        defer { lock.unlock() }
        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device),
              session.canAddInput(input)
        else { return nil }
        session.addInput(input)
        let output = AVCaptureMetadataOutput()
        guard session.canAddOutput(output) else { return nil }
        session.addOutput(output)
        output.setMetadataObjectsDelegate(delegate, queue: .main)
        output.metadataObjectTypes = [.qr]
        return AVCaptureVideoPreviewLayer(session: session)
    }

    var hasLight: Bool { AVCaptureDevice.default(for: .video)?.hasTorch ?? false }

    /// Whether the light is on afterwards.
    func setLight(_ on: Bool) -> Bool {
        guard let device = AVCaptureDevice.default(for: .video), device.hasTorch,
              (try? device.lockForConfiguration()) != nil
        else { return false }
        defer { device.unlockForConfiguration() }
        device.torchMode = on ? .on : .off
        return on
    }

    func setRunning(_ running: Bool) {
        wantsRunning.withLock { $0 = running }
        DispatchQueue.global(qos: .userInitiated).async { self.reconcileRunning() }
    }

    private func reconcileRunning() {
        lock.lock()
        defer { lock.unlock() }
        if wantsRunning.withLock({ $0 }) {
            if !session.isRunning { session.startRunning() }
        } else if session.isRunning {
            session.stopRunning()
        }
    }
}

#endif
