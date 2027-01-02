import Foundation

extension ScreenCore {
    func widgetRequest(
        owner: String,
        _ operation: Centraid_Core_V1_MemberWidgetRequest.OneOf_Operation
    ) async throws -> Centraid_Core_V1_MemberWidgetResult {
        var member = Centraid_Core_V1_MemberWidgetRequest()
        member.ownerVaultID = owner
        member.timeZone = TimeZone.current.identifier
        member.platform = "ios"
        member.operation = operation
        var rooms = Centraid_Core_V1_RoomRequest()
        rooms.memberWidgets = member
        var message = Centraid_Core_V1_Request()
        message.room = rooms
        let result = try await call(message)
        guard result.room.hasMemberWidgets else { throw CocoaError(.fileReadCorruptFile) }
        return result.room.memberWidgets
    }
}
