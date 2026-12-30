import SwiftUI

/// The app's keys stand over photographs. No page here does.
extension EnvironmentValues {
    var platesOverPhotos: Bool { get { false } set {} }
    var overMedia: ColorScheme? { get { nil } set {} }
}

/// `RoomBlocks` names these for the photo editor.
struct LivePhotoClip {}

struct PhotoLooksRow: View {
    let choice: Centraid_Core_V1_RoomChoice
    let callbacks: RoomCallbacks
    let pick: (String) -> Void

    var body: some View { EmptyView() }
}
