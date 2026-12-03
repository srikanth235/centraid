import SwiftUI

extension EnvironmentValues {
    /// WHETHER TEXT IS AT A SIZE WHERE LAYOUTS REFLOW (#1173, the LargeText board): `Theme.reflowSize`
    /// and every size above it, up to the cap. The point where a card that shared a row with
    /// another no longer has room for its words.
    var isLargestText: Bool { dynamicTypeSize >= Theme.reflowSize }
}
