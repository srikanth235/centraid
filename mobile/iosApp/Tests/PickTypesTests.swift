import UniformTypeIdentifiers
import XCTest
@testable import CentraidApp

@MainActor
final class PickTypesTests: XCTestCase {
    func testStatementTypesAcceptOfxAndQfxFiles() throws {
        let types = FilePerformer.contentTypes([
            "text/csv", "application/x-ofx", "application/ofx", "application/x-qfx", "text/plain",
        ])
        for ext in ["csv", "ofx", "qfx"] {
            let file = try XCTUnwrap(UTType(filenameExtension: ext))
            XCTAssertTrue(types.contains { file.conforms(to: $0) }, ".\(ext) is pickable")
        }
    }

    func testAnUnknownTypeOpensThePickerToEveryFile() {
        XCTAssertEqual(FilePerformer.contentTypes(["application/x-not-a-real-type"]), [.item])
    }
}
