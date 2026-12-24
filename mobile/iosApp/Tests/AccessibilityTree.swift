import UIKit

@MainActor
enum AccessibilityTree {
    static func turnOn() {
        typealias SetAutomation = @convention(c) (Bool) -> Void
        if let library = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW),
           let symbol = dlsym(library, "_AXSSetAutomationEnabled") {
            unsafeBitCast(symbol, to: SetAutomation.self)(true)
        }
    }

    static func element(_ identifier: String, in root: UIView) -> NSObject? {
        let named = NSSelectorFromString("accessibilityIdentifier")
        return first(in: root) { object in
            object.responds(to: named) && object.perform(named)?.takeUnretainedValue() as? String == identifier
        }
    }

    static func first(in root: UIView, where matches: (NSObject) -> Bool) -> NSObject? {
        var seen = Set<ObjectIdentifier>()
        func walk(_ object: Any?, depth: Int) -> NSObject? {
            guard depth < 24, let object = object as? NSObject, seen.insert(ObjectIdentifier(object)).inserted else { return nil }
            if matches(object) { return object }
            var children: [Any] = (object as? UIView)?.subviews ?? []
            children += object.accessibilityElements ?? []
            let count = object.accessibilityElementCount()
            for index in 0..<(count == NSNotFound ? 0 : max(0, count)) {
                if let child = object.accessibilityElement(at: index) { children.append(child) }
            }
            for child in children {
                if let found = walk(child, depth: depth + 1) { return found }
            }
            return nil
        }
        return walk(root, depth: 0)
    }
}
