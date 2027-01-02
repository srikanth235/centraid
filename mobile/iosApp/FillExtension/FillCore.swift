import CentraidFillC
import Foundation
import SwiftProtobuf

/// The four functions of `crates/fill-ffi`: the pages over another app, filled from the sealed copy. This
/// process links nothing that opens a vault.
@MainActor final class FillCore {
    private nonisolated(unsafe) let host: OpaquePointer

    init?(folder: URL) {
        let path = Data(folder.path.utf8)
        var opened: OpaquePointer?
        let status = path.withUnsafeBytes { bytes in
            centraid_fill_open(bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, &opened)
        }
        guard status == CENTRAID_FILL_OK, let opened else { return nil }
        host = opened
    }

    deinit { _ = centraid_fill_close(host) }

    func fill(_ kind: Centraid_Core_V1_LockerFillRequest.OneOf_Kind) -> Centraid_Core_V1_LockerFillResponse? {
        guard case .fill(let answer)? = call(.fill(.with { $0.kind = kind })) else { return nil }
        return answer
    }

    func room(_ kind: Centraid_Core_V1_RoomRequest.OneOf_Kind) -> Centraid_Core_V1_RoomResponse? {
        guard case .room(let answer)? = call(.room(.with { $0.kind = kind })) else { return nil }
        return answer
    }

    private func call(
        _ kind: Centraid_Core_V1_LockerFillCall.OneOf_Kind
    ) -> Centraid_Core_V1_LockerFillAnswered.OneOf_Kind? {
        var call = Centraid_Core_V1_LockerFillCall()
        call.kind = kind
        call.hour12 = Self.hour12
        guard let request: Data = try? call.serializedBytes() else { return nil }
        var out: UnsafeMutablePointer<UInt8>?
        var count = 0
        let status = request.withUnsafeBytes { bytes in
            centraid_fill_call(host, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, &out, &count)
        }
        guard status == CENTRAID_FILL_OK, let out else { return nil }
        defer { centraid_fill_free(out, count) }
        let answer = Data(bytesNoCopy: out, count: count, deallocator: .none)
        return try? Centraid_Core_V1_LockerFillAnswered(serializedBytes: answer).kind
    }

    private static let hour12: Bool = {
        let hours = DateFormatter.dateFormat(fromTemplate: "j", options: 0, locale: .current) ?? ""
        return hours.contains("a")
    }()
}
