import SwiftUI

/// A signature on paper: the pad it is drawn on, or the kept one, which a tap uses.
struct RoomSignatureBlock: View {
    let signature: Centraid_Core_V1_RoomSignature
    let callbacks: RoomCallbacks

    @State private var stroke: [CGPoint] = []
    @State private var size: CGSize = .zero

    private var shape: CGFloat { max(CGFloat(signature.aspectMilli) / 1000, 0.1) }

    var body: some View {
        if signature.pad { pad } else { kept }
    }

    private var pad: some View {
        ZStack(alignment: .bottom) {
            drawing(live: stroke)
                .overlay { touches }
            VStack(spacing: 0) {
                Rectangle().fill(Color(paper: 0xD7D3CC)).frame(height: 1).allowsHitTesting(false)
                HStack {
                    Text(signature.hint)
                        .kitType(.meta)
                        .foregroundStyle(Color(paper: 0x6F6B64))
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                    Spacer(minLength: 8)
                    clear
                }
            }
            .padding(.horizontal, 24)
            .padding(.bottom, 4)
        }
        .background(.white, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(Surface.border, lineWidth: 1)
                .allowsHitTesting(false)
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
        .onChange(of: signature.strokes) { _, _ in stroke = [] }
    }

    private var touches: some View {
        PdfTouches(edge: 0, onTouch: touched)
            .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
            .accessibilityElement()
            .accessibilityLabel(signature.a11YLabel)
            .accessibilityDirectTouch(true, options: .requiresActivation)
            .accessibilityIdentifier(signature.selectorID)
    }

    private func touched(_ touch: PdfTouch) {
        switch touch {
        case .down(let at): stroke = [at]
        case .drag(let points): stroke += points
        case .up: end()
        case .lost: stroke = []
        case .pinch: break
        }
    }

    private func end() {
        guard stroke.count > 1, size.width > 0, size.height > 0 else {
            stroke = []
            return
        }
        let points = stroke.map { at in
            Centraid_Core_V1_RoomPdfPoint(CGPoint(x: at.x / size.width, y: at.y / size.height))
        }
        callbacks.canvas(.with {
            $0.selectorID = signature.selectorID
            $0.pdfDrawn = .with { $0.stroke.points = points }
        })
    }

    private var clear: some View {
        Button { callbacks.tap(signature.remove.selectorID) } label: {
            Text(signature.remove.label)
                .kitType(.key)
                .foregroundStyle(.black)
                .opacity(signature.remove.enabled ? 1 : 0.4)
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!signature.remove.enabled)
        .accessibilityIdentifier(signature.remove.selectorID)
    }

    private var kept: some View {
        HStack(spacing: 8) {
            Button { callbacks.tap(signature.selectorID) } label: {
                drawing(live: [])
                    .frame(maxWidth: 88 * shape, maxHeight: 34)
                    .padding(8)
                    .background(.white, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .frame(maxWidth: .infinity, minHeight: 62, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(signature.a11YLabel)
            .accessibilityIdentifier(signature.selectorID)
            Button { callbacks.tap(signature.remove.selectorID) } label: {
                CentraidIconView(iconKey: signature.remove.icon, tint: Surface.ink, size: 18)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(signature.remove.label)
            .accessibilityIdentifier(signature.remove.selectorID)
        }
        .padding(.leading, 14)
        .padding(.trailing, 6)
    }

    private func drawing(live: [CGPoint]) -> some View {
        Canvas { context, size in
            let width = signature.pad ? 4 : max(size.height / 28, 1.5)
            let style = StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round)
            let ink = GraphicsContext.Shading.color(Color(paper: signature.rgb))
            for stroke in signature.strokes {
                let points = stroke.points.map { CGPoint(x: $0.x * size.width, y: $0.y * size.height) }
                context.stroke(Path.line(points), with: ink, style: style)
            }
            context.stroke(Path.line(live), with: ink, style: style)
        }
        .environment(\.layoutDirection, .leftToRight)
        .aspectRatio(shape, contentMode: .fit)
    }
}
