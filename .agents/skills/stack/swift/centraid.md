# Swift 6 and SwiftUI

Apply the [Swift API and concurrency guidelines](general/swift.md) and follow [view composition](general/views.md), [data flow](general/data.md) and [accessibility](general/accessibility.md) for SwiftUI. Use [diagnostics](general/diagnostics.md) for failures and [performance guidance](general/performance.md) for measured problems.

Swift renders the shared state and performs requested effects. Keep UI and framework state on the main actor. Resolve concurrency issues through ownership and isolation. Tie work to the view or service that can cancel it. Respect the [deployment target](../../../../mobile/ios-deployment-target) and [generated project source](../../../../mobile/iosApp/project.yml).

Preserve live binding reads and required writes. A constant snapshot loses the setter. Suppressing repeated assignments can also remove an intentional effect. Check [data flow](general/data.md) and test a real edit, cancellation and return to the screen.

Respect Keychain entitlement and accessibility boundaries. A temporarily inaccessible key must never cause a new identity to replace the existing one. Use [mobile verification](../../land/mobile.md) for OS evidence.

Adapted from [SwiftUI Pro](https://github.com/twostraws/SwiftUI-Agent-Skill/blob/f2920b63995263f57b3e198674e89a602efba6d2/swiftui-pro/SKILL.md) ([MIT](../licenses/twostraws-SwiftUI-Agent-Skill-LICENSE)) and [Bama](https://github.com/daveebbelaar/bama/blob/22dc792ea040a35270c219c669f626594267aa1f/skills/code/swift-swiftui/SKILL.md) ([MIT](../licenses/Bama-LICENSE)).
