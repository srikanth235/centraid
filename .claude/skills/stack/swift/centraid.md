# Repository constraints and completion

Swift renders the shared state and performs requested effects. Keep UI and framework state on the main actor. Resolve concurrency issues through ownership and isolation. Tie work to the view or service that can cancel it. Respect the [deployment target](../../../../mobile/ios-deployment-target) and [generated project source](../../../../mobile/iosApp/project.yml).

Preserve live binding reads and required writes. A constant snapshot loses the setter. Suppressing repeated assignments can also remove an intentional effect. Check [data flow](general/data.md) and test a real edit, cancellation and return to the screen.

Respect Keychain entitlement and accessibility boundaries. A temporarily inaccessible key must never cause a new identity to replace the existing one. Use [mobile verification](../../land/mobile.md) for OS evidence.
