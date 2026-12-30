import SwiftUI

private struct RoomsCoveredKey: EnvironmentKey {
    static let defaultValue = false
}

private struct PageAsksKey: EnvironmentKey {
    static let defaultValue = false
}

private struct ChatStatusKey: EnvironmentKey {
    static let defaultValue: Centraid_Core_V1_RoomStatusLine? = nil
}

extension EnvironmentValues {
    /// Chat's status line floats over the conversation, above the composer, so it never moves either.
    var chatStatus: Centraid_Core_V1_RoomStatusLine? {
        get { self[ChatStatusKey.self] }
        set { self[ChatStatusKey.self] = newValue }
    }

    /// Something the page asked for, a sheet or the photo picker, is up and may still answer.
    var pageAsks: Bool {
        get { self[PageAsksKey.self] }
        set { self[PageAsksKey.self] = newValue }
    }

    /// Another place (Backup) is drawn over the rooms: their bars stand down.
    var roomsCovered: Bool {
        get { self[RoomsCoveredKey.self] }
        set { self[RoomsCoveredKey.self] = newValue }
    }
}
