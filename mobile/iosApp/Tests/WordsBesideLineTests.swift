import SwiftUI
import XCTest

@testable import CentraidApp

@MainActor
final class WordsBesideLineTests: XCTestCase {
    override func setUp() {
        super.setUp()
        AccessibilityTree.turnOn()
    }

    func testWhereElseTheKeyIsStandsUnderTheWordsAndDoesNotMoveThem() throws {
        let model = Model()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 874))
        window.rootViewController = UIHostingController(rootView: Page(model: model))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        settle(window)
        XCTAssertNil(AccessibilityTree.element("words-beside", in: window))
        let lastWord = try frame("words-word-24", in: window)
        let title = try frame("words-title", in: window)

        model.state.besideWords = "Also in this iPhone\u{2019}s Keychain only."
        settle(window)

        let line = try XCTUnwrap(AccessibilityTree.element("words-beside", in: window))
        XCTAssertEqual(line.accessibilityLabel, model.state.besideWords)
        XCTAssertEqual(try frame("words-word-24", in: window).minY, lastWord.minY, accuracy: 0.5)
        XCTAssertGreaterThan(line.accessibilityFrame.minY, lastWord.maxY)
        XCTAssertEqual(line.accessibilityFrame.minX, title.minX, accuracy: 0.5)
    }

    private func frame(_ identifier: String, in window: UIWindow) throws -> CGRect {
        try XCTUnwrap(AccessibilityTree.element(identifier, in: window), identifier).accessibilityFrame
    }

    private func settle(_ window: UIWindow) {
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
    }

    private final class Model: ObservableObject {
        @Published var state = Centraid_Core_V1_WordsShowState.with { state in
            state.phase = .show
            state.title = "Your recovery key"
            state.groups = (0..<4).map { group in
                .with { made in
                    made.label = "Words \(group * 6 + 1)\u{2013}\(group * 6 + 6)"
                    made.words = (1...6).map { place in
                        .with {
                            $0.position = UInt32(group * 6 + place)
                            $0.word = "word"
                            $0.accessibilityLabel = "Word \(group * 6 + place)"
                        }
                    }
                }
            }
            state.words = state.groups.flatMap(\.words)
        }
    }

    private struct Page: View {
        @ObservedObject var model: Model

        var body: some View {
            WordsShowView(state: model.state, send: { _ in }, onDone: {})
        }
    }
}
