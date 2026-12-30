import SwiftUI

/// THE WIDGETS' COLOURS AND FACES, from the generated tables (#1173).
enum WidgetPalette {
    static let page = Color(CentraidAsset.surfaceCard)
    static let ink = Color(CentraidAsset.textInk)
    static let body = Color(CentraidAsset.textBody)
}

/// The sans face at a size that follows Dynamic Type (`relativeTo`), the same
/// faces the app draws (`centraidTypeFaces`: 400 and 600).
enum WidgetType {
    static func sans(_ size: CGFloat, semibold: Bool = false, relativeTo style: Font.TextStyle) -> Font {
        let weight = semibold ? 600 : 400
        guard let face = centraidTypeFaces["sans"]?[weight] else {
            return Font.system(style, weight: semibold ? .semibold : .regular)
        }
        return Font.custom(face, size: size, relativeTo: style)
    }

    static let prompt = sans(15, relativeTo: .subheadline)
    static let answer = sans(20, semibold: true, relativeTo: .title3)
}
