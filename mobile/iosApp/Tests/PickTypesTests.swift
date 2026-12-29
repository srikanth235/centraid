import UniformTypeIdentifiers
import XCTest
@testable import CentraidApp

@MainActor
final class PickTypesTests: XCTestCase {
    func testImageOnlyPickerDisablesMoviesAndDocuments() {
        let types = FilePerformer.contentTypes(["image/*"])
        XCTAssertEqual(types, [.image])
        for file in [UTType.jpeg, .png, .heic] {
            XCTAssertTrue(types.contains { file.conforms(to: $0) })
        }
        for file in [UTType.mpeg4Movie, .pdf, .plainText] {
            XCTAssertFalse(types.contains { file.conforms(to: $0) })
        }
    }

    func testPhotosAllowsPicturesAndMoviesWithoutOpeningAllFiles() {
        let types = FilePerformer.contentTypes(["image/*", "video/*"])
        XCTAssertEqual(types, [.image, .movie])
        for file in [UTType.jpeg, .heic, .mpeg4Movie, .quickTimeMovie] {
            XCTAssertTrue(types.contains { file.conforms(to: $0) })
        }
        for file in [UTType.mp3, .pdf, .plainText] {
            XCTAssertFalse(types.contains { file.conforms(to: $0) })
        }
    }

    func testWildcardFamiliesCombineWithSpecificTypesAndExtensions() {
        let types = FilePerformer.contentTypes([" IMAGE/* ", "application/pdf", ".txt"])
        XCTAssertEqual(types, [.image, .pdf, .plainText])
        XCTAssertEqual(FilePerformer.contentTypes(["video/*", "audio/*", "text/*"]), [.movie, .audio, .text])
    }

    func testUnrestrictedFileChoicesStillIncludeMovies() {
        XCTAssertEqual(FilePerformer.contentTypes([]), [.item])
        XCTAssertEqual(FilePerformer.contentTypes(["image/*", "*/*"]), [.item])
    }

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
