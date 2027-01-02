import SwiftUI
import WidgetKit

/// Every widget draws the cards the app keeps in the App Group container and nothing else. This
/// extension never opens the vault, never links the Rust core or SwiftProtobuf, and never writes.
@main
struct CentraidWidgetsBundle: WidgetBundle {
    var body: some Widget {
        YourWidget()
        TodayWidget()
        RemindersWidget()
        HealthWidget()
    }
}
