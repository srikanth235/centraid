import SwiftUI
import UIKit

/// CONTENT A SCREENSHOT OR A RECORDING DOES NOT SEE.
///
/// A secure text field draws its text into a canvas view whose layer the
/// system leaves out of every capture — screenshots, screen recording,
/// AirPlay. That canvas is lifted out of a secure field and the SwiftUI
/// content is hosted inside it, so the whole screen inherits the exclusion
/// while staying interactive. When a future UIKit no longer has the canvas,
/// the content is hosted plainly and the capture cover in `WordsShield` is
/// what remains (it still blanks recordings; a still screenshot is then not
/// prevented).
struct CaptureProof<Content: View>: UIViewRepresentable {
    let content: Content

    func makeUIView(context: Context) -> CaptureProofView {
        CaptureProofView(root: AnyView(content))
    }

    func updateUIView(_ view: CaptureProofView, context: Context) {
        view.host.rootView = AnyView(content)
    }
}

final class CaptureProofView: UIView {
    let host: UIHostingController<AnyView>
    private let field = UITextField()

    init(root: AnyView) {
        host = UIHostingController(rootView: root)
        super.init(frame: .zero)
        // THE OUTER VIEW ALREADY MOVES FOR THE KEYBOARD AND THE SAFE AREA; an
        // inner host that did it again would double both.
        host.safeAreaRegions = []
        host.view.backgroundColor = .clear
        backgroundColor = .clear

        field.isSecureTextEntry = true
        field.layoutIfNeeded()
        let canvas = field.subviews.first { String(describing: type(of: $0)).contains("Canvas") }
            ?? field.subviews.first
            ?? UIView()
        canvas.removeFromSuperview()
        canvas.subviews.forEach { $0.removeFromSuperview() }
        canvas.isUserInteractionEnabled = true
        canvas.backgroundColor = .clear
        canvas.translatesAutoresizingMaskIntoConstraints = false
        addSubview(canvas)
        host.view.translatesAutoresizingMaskIntoConstraints = false
        canvas.addSubview(host.view)
        NSLayoutConstraint.activate([
            canvas.leadingAnchor.constraint(equalTo: leadingAnchor),
            canvas.trailingAnchor.constraint(equalTo: trailingAnchor),
            canvas.topAnchor.constraint(equalTo: topAnchor),
            canvas.bottomAnchor.constraint(equalTo: bottomAnchor),
            host.view.leadingAnchor.constraint(equalTo: canvas.leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: canvas.trailingAnchor),
            host.view.topAnchor.constraint(equalTo: canvas.topAnchor),
            host.view.bottomAnchor.constraint(equalTo: canvas.bottomAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }
}
