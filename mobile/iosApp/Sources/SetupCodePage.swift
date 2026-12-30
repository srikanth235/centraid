#if os(iOS)
import SwiftUI

@MainActor
final class SetupCodeCamera: ObservableObject {
    @Published var sees = false
    @Published var hasLight = false
    @Published var lit = false
}

/// THE PAGE OVER THE CAMERA THAT READS A ONE-TIME CODE'S KEY (`LockerScanCode.dc.html`).
struct SetupCodePage: View {
    let words: Centraid_Core_V1_ShellScanCode
    @ObservedObject var camera: SetupCodeCamera
    let onClose: () -> Void
    let onLight: () -> Void
    let onPicture: () -> Void
    let onType: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                key("X", label: words.closeLabel, id: "setup-scan/close", action: onClose)
                Spacer()
                if camera.hasLight {
                    key("Torch", label: words.lightLabel, id: "setup-scan/light", action: onLight)
                        .accessibilityAddTraits(camera.lit ? .isSelected : [])
                }
            }
            .padding(.horizontal, 20)
            ViewThatFits(in: .vertical) {
                aim(side: 260)
                aim(side: 160)
                ScrollView { sentence }
            }
            .frame(maxHeight: .infinity)
            choices
        }
        .padding(.top, 8)
        .padding(.bottom, 16)
        .backgroundPreferenceValue(SetupCodeAim.self) { aim in
            GeometryReader { page in
                if let aim {
                    shade(page.size, around: page[aim])
                }
            }
            .ignoresSafeArea()
        }
    }

    /// What is around the square is dark enough to read white words on: a code is most often on a bright screen.
    private func shade(_ size: CGSize, around square: CGRect) -> some View {
        Path { path in
            path.addRect(CGRect(origin: .zero, size: size))
            path.addRoundedRect(in: square, cornerSize: CGSize(width: 18, height: 18))
        }
        .fill(Color.black.opacity(0.6), style: FillStyle(eoFill: true))
        .accessibilityHidden(true)
    }

    private func aim(side: CGFloat) -> some View {
        VStack(spacing: 32) {
            if camera.sees {
                SetupCodeCorners()
                    .stroke(Color.white, style: StrokeStyle(lineWidth: 4, lineCap: .round))
                    .frame(width: side, height: side)
                    .anchorPreference(key: SetupCodeAim.self, value: .bounds) { $0 }
                    .accessibilityHidden(true)
            }
            sentence
        }
    }

    private var sentence: some View {
        VStack(spacing: 6) {
            Text(words.title)
                .kitType(.section)
                .accessibilityAddTraits(.isHeader)
            Text(words.body).kitType(.row)
        }
        .foregroundStyle(Color.white)
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 24)
    }

    private var choices: some View {
        VStack(spacing: 10) {
            if !words.pictureLabel.isEmpty {
                Button(action: onPicture) {
                    choice(words.pictureLabel)
                        .foregroundStyle(Surface.ink)
                        .background(Surface.card, in: Capsule())
                }
                .accessibilityIdentifier("setup-scan/picture")
            }
            Button(action: onType) {
                choice(words.typeLabel)
                    .foregroundStyle(Color.white)
                    .background(Color.black.opacity(0.35), in: Capsule())
                    .overlay(Capsule().strokeBorder(Color.white))
            }
            .accessibilityIdentifier("setup-scan/type")
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 24)
        .padding(.top, 12)
    }

    private func choice(_ label: String) -> some View {
        Text(label)
            .kitType(.key)
            .multilineTextAlignment(.center)
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, minHeight: 50)
            .contentShape(Capsule())
    }

    private func key(_ icon: String, label: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            CentraidIconView(iconKey: icon, tint: Surface.ink, size: 19)
                .frame(width: 44, height: 44)
                .background(Surface.card, in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }
}

private struct SetupCodeAim: PreferenceKey {
    static let defaultValue: Anchor<CGRect>? = nil

    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = value ?? nextValue()
    }
}

private struct SetupCodeCorners: Shape {
    func path(in rect: CGRect) -> Path {
        let arm: CGFloat = 34
        let round: CGFloat = 18
        var path = Path()
        for (x, y) in [(CGFloat(0), CGFloat(0)), (1, 0), (0, 1), (1, 1)] {
            let corner = CGPoint(x: rect.minX + x * rect.width, y: rect.minY + y * rect.height)
            let across = x == 0 ? CGFloat(1) : -1
            let down = y == 0 ? CGFloat(1) : -1
            path.move(to: CGPoint(x: corner.x + across * arm, y: corner.y))
            path.addLine(to: CGPoint(x: corner.x + across * round, y: corner.y))
            path.addQuadCurve(to: CGPoint(x: corner.x, y: corner.y + down * round), control: corner)
            path.addLine(to: CGPoint(x: corner.x, y: corner.y + down * arm))
        }
        return path
    }
}
#endif
