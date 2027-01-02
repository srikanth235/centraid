import AVFoundation
import UIKit
import XCTest
@testable import CentraidApp

final class DocumentPreviewTests: XCTestCase {
    @MainActor
    func testDocumentTextReadsMixedPDFAndPictureWithoutChangingOriginal() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: url) }
        let bounds = CGRect(x: 0, y: 0, width: 920, height: 640)
        let font = UIFont.systemFont(ofSize: 64)
        let scan = UIGraphicsImageRenderer(bounds: bounds).image { context in
            UIColor.white.setFill()
            context.fill(bounds)
            ("ORCHARD RECEIPT" as NSString).draw(at: CGPoint(x: 32, y: 180), withAttributes: [.font: font])
        }
        var file = Centraid_Core_V1_DocumentTextFile()
        file.path = url.path
        try XCTUnwrap(scan.pngData()).write(to: url)
        let imageText = try XCTUnwrap(DocumentTextIndex.extract(file))
        XCTAssertTrue(imageText.localizedCaseInsensitiveContains("orchard"), imageText)
        let bytes = UIGraphicsPDFRenderer(bounds: bounds).pdfData { context in
            context.beginPage()
            ("Pelican lighthouse" as NSString).draw(at: CGPoint(x: 24, y: 84), withAttributes: [.font: font])
            context.beginPage()
            context.beginPage()
            scan.draw(in: bounds)
        }
        try bytes.write(to: url, options: .atomic)
        file.pdf = true
        let pages = try XCTUnwrap(DocumentTextIndex.extract(file)).components(separatedBy: "\u{c}")
        XCTAssertEqual(pages.count, 3)
        XCTAssertTrue(pages.first?.contains("Pelican lighthouse") == true)
        XCTAssertTrue(pages.last?.localizedCaseInsensitiveContains("orchard") == true)
        XCTAssertEqual(try Data(contentsOf: url), bytes)
        try Data("malformed".utf8).write(to: url, options: .atomic)
        XCTAssertNil(DocumentTextIndex.extract(file))
    }

    @MainActor
    func testDetailsClosesOnlyItsDirectPlayerAndCannotReuseAStaleReply() throws {
        let original = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: original) }
        try Data("test".utf8).write(to: original)
        let preview = DocumentPreview()
        var replies = [Bool]()
        func start() throws -> DocumentPreview.Showing {
            preview.show(.with {
                $0.kind = .video
                $0.playOnOpen = true
                $0.name = "Clip.mp4"
                $0.mediaType = "video/mp4"
                $0.path = original.path
            }, in: 8) { reply in
                guard case .previewClosed(let closed) = reply else {
                    XCTFail("Unexpected reply")
                    return
                }
                replies.append(closed.openDetails)
            }
            return try XCTUnwrap(preview.showing)
        }
        let first = try start()
        XCTAssertTrue(replies.isEmpty)
        preview.close(first, details: true)
        XCTAssertEqual(replies, [true])
        XCTAssertFalse(FileManager.default.fileExists(atPath: first.file?.path ?? ""))
        let second = try start()
        preview.close(first, details: true)
        XCTAssertEqual(preview.showing?.id, second.id)
        preview.leave()
        XCTAssertEqual(replies, [true, false])
        XCTAssertNil(preview.showing)
        XCTAssertTrue(FileManager.default.fileExists(atPath: original.path))
    }

    @MainActor
    func testAFileKeptInLockerIsShownFromMemoryAndClosesWhenTheAppLeavesOrLocks() throws {
        let root = FilePerformer.previewDirectory()
        try? FileManager.default.removeItem(at: root)
        let preview = DocumentPreview()
        var closed = 0
        func start() {
            preview.show(sealed: .with {
                $0.name = "Passport.txt"
                $0.mediaType = "text/plain"
                $0.kind = .text
                $0.data = Data("made up".utf8)
            }, in: 4) { reply in
                guard case .previewClosed = reply else { return XCTFail("Unexpected reply") }
                closed += 1
            }
        }
        start()
        XCTAssertNil(preview.showing?.file)
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.path))
        preview.leave()
        XCTAssertNil(preview.showing)
        start()
        preview.lock(5)
        XCTAssertNotNil(preview.showing)
        preview.lock(4)
        XCTAssertNil(preview.showing)
        XCTAssertEqual(closed, 2)
    }

    @MainActor
    func testAPhotoTakenForLockerGoesWhereTheCoreDeletesIt() throws {
        let image = UIGraphicsImageRenderer(size: CGSize(width: 4, height: 4)).image { $0.fill(CGRect(x: 0, y: 0, width: 4, height: 4)) }
        let taken = try FilePerformer.takenPhoto([.originalImage: image], temporary: true)
        defer { try? FileManager.default.removeItem(atPath: taken.path) }
        let url = URL(fileURLWithPath: taken.path)
        XCTAssertTrue(url.lastPathComponent.hasPrefix("centraid-import-"))
        XCTAssertEqual(
            url.deletingLastPathComponent().standardizedFileURL.path,
            FileManager.default.temporaryDirectory.standardizedFileURL.path
        )
    }

    @MainActor
    func testRemoteAndBrokenFilesCannotStartPlayback() async throws {
        let remote = try XCTUnwrap(URL(string: "https://example.invalid/video.mp4"))
        let rejected = await MediaPlayback.attachment(at: remote, mediaType: "video/mp4")
        XCTAssertNil(rejected)
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".m4a")
        defer { try? FileManager.default.removeItem(at: file) }
        try Data("unreadable".utf8).write(to: file)
        let broken = await MediaPlayback.attachment(at: file, mediaType: "audio/mp4")
        XCTAssertNil(broken)
    }

    @MainActor
    func testAudioAttachmentUsesOneLocalLinkAndReleasesItsItemOnDismissal() async throws {
        let original = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".wav")
        defer { try? FileManager.default.removeItem(at: original) }
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 8000, channels: 1))
        do {
            let file = try AVAudioFile(forWriting: original, settings: format.settings)
            let silence = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 8000))
            silence.frameLength = 8000
            try file.write(from: silence)
        }
        let preview = DocumentPreview()
        preview.show(.with {
            $0.kind = .audio
            $0.playOnOpen = true
            $0.name = "Speech.wav"
            $0.mediaType = "audio/wav"
            $0.path = original.path
        }, in: 5) { _ in }
        XCTAssertEqual(preview.showing?.kind, .audio)
        XCTAssertEqual(preview.showing?.playOnOpen, true)
        let link = try XCTUnwrap(preview.showing?.file)
        let opened = await MediaPlayback.attachment(at: link, mediaType: "audio/wav")
        let playback = try XCTUnwrap(opened)
        XCTAssertFalse(playback.showsVideo)
        XCTAssertEqual(playback.player.rate, 0)
        XCTAssertEqual(playback.player.currentItem?.asset.referenceRestrictions, .forbidAll)
        playback.scrubbing = 0.7
        XCTAssertEqual(playback.progress, 0.7)
        playback.teardown()
        XCTAssertNil(playback.player.currentItem)
        preview.binding(for: 5).wrappedValue = nil
        XCTAssertFalse(FileManager.default.fileExists(atPath: link.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: original.path))
    }

    @MainActor
    func testOnlyTheRoomRequestingThePreviewCanPresentOrDismissIt() {
        let preview = DocumentPreview()
        let editor = preview.binding(for: 1)
        let sheet = preview.binding(for: 2)
        let file = DocumentPreview.Showing(
            instance: 2, source: .file(URL(fileURLWithPath: "/example.txt")), name: "example.txt", mediaType: "text/plain", kind: .text, playOnOpen: false
        )
        preview.showing = file
        XCTAssertNil(editor.wrappedValue)
        XCTAssertEqual(sheet.wrappedValue?.id, file.id)
        editor.wrappedValue = nil
        XCTAssertEqual(sheet.wrappedValue?.id, file.id)
        sheet.wrappedValue = nil
        XCTAssertNil(preview.showing)
    }

    func testQuickLookIsHandedTheDocumentsOwnNameWithAnExtensionItReadsBy() {
        XCTAssertEqual(DocumentPreview.previewName("W-2 Form.pdf", mediaType: "application/pdf"), "W-2 Form.pdf")
        XCTAssertEqual(DocumentPreview.previewName("Lease", mediaType: "application/pdf"), "Lease.pdf")
        XCTAssertEqual(DocumentPreview.previewName("Receipt.JPG", mediaType: "image/jpeg"), "Receipt.JPG")
        XCTAssertEqual(DocumentPreview.previewName("Taxes/2025", mediaType: "application/pdf; charset=binary"), "Taxes-2025.pdf")
        XCTAssertEqual(DocumentPreview.previewName("", mediaType: "application/pdf"), "Document.pdf")
    }

    @MainActor
    func testTextPreviewBoundsReadsAndLeavesMissingDocumentsEmpty() async throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        let missing = await DocPreviewView.head(of: file.path)
        XCTAssertNil(missing)
        try Data(String(repeating: "a", count: 2048).utf8).write(to: file)
        let bytes = await DocPreviewView.head(of: file.path)
        XCTAssertEqual(bytes?.utf8.count, 1024)
        let lines = (1...12).map { String($0) }
        try Data(lines.joined(separator: "\n").utf8).write(to: file)
        let text = await DocPreviewView.head(of: file.path)
        XCTAssertEqual(text, lines.prefix(8).joined(separator: "\n"))
    }

    func testAShortTextIsWholeAndALongOneIsCutOnACharacter() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try Data("Café\nbread".utf8).write(to: file)
        let whole = DocumentViewer.written(file)
        XCTAssertEqual(whole?.text, "Café\nbread")
        XCTAssertEqual(whole?.cut, false)
        try Data(String(repeating: "é", count: 100).utf8).write(to: file)
        let part = DocumentViewer.written(file, limit: 101)
        XCTAssertEqual(part?.cut, true)
        XCTAssertEqual(part?.text.count, 50)
        XCTAssertFalse(part?.text.contains("\u{FFFD}") ?? true)
    }

    func testAnEmptyTextFileReadsAsEmptyNotUnreadable() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try Data().write(to: file)
        let empty = DocumentViewer.written(file)
        XCTAssertEqual(empty?.text, "")
        XCTAssertEqual(empty?.cut, false)
    }

    @MainActor
    func testAPDFsFirstPageIsDrawnAsItsFace() async throws {
        let bounds = CGRect(x: 0, y: 0, width: 612, height: 792)
        let pdf = UIGraphicsPDFRenderer(bounds: bounds).pdfData { context in
            context.beginPage()
            UIColor.black.setFill()
            UIRectFill(CGRect(x: 0, y: 0, width: 612, height: 100))
            context.beginPage()
        }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try pdf.write(to: file)
        let media = Centraid_Core_V1_RoomMedia.with {
            $0.openLabel = "Open PDF"
            $0.thumb.ref = UUID().uuidString
            $0.thumb.contentHash = String(repeating: "a", count: 64)
            $0.thumb.mediaType = "application/pdf"
        }
        for cached in [true, false] {
            let preview = await RoomMediaBlock.previewLocation(
                for: media,
                resolve: { refs in
                    XCTAssertEqual(refs, [media.thumb.ref])
                    return cached ? [media.thumb.ref: PhotoContentLocation(path: file.path, assetIdentifier: nil)] : [:]
                },
                documentFile: { hash in
                    XCTAssertFalse(cached)
                    XCTAssertEqual(hash, media.thumb.contentHash)
                    return file.path
                }
            )
            let path = try XCTUnwrap(preview?.path)
            let pages = await DocPreviewView.pageCount(of: path)
            XCTAssertEqual(pages, 2)
        }
        try Data("unreadable".utf8).write(to: file)
        let missingCount = await DocPreviewView.pageCount(of: file.path)
        XCTAssertEqual(missingCount, 0)
        let face = ImageCache.firstPage(ofPDF: pdf, longest: 600)
        XCTAssertEqual(face?.size, CGSize(width: 464, height: 600))
        XCTAssertNil(ImageCache.firstPage(ofPDF: Data("not a pdf".utf8)))
    }
}
