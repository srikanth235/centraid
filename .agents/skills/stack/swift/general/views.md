# SwiftUI views

- Make `body` describe the current state. Send actions to the existing owner. Keep I/O and business rules out of view construction. Extract a small `View` when a subtree has a distinct responsibility or update lifetime.
- Use `@ViewBuilder` for conditional structure. Keep identity stable across updates and prefer a changing modifier value when the same control persists. Use semantic controls with [accessible names](accessibility.md).
- Use `.task(id:)` for view-scoped work that must restart when an input changes. Keep the identifier stable across incidental updates. Verify dismissal cancels the work and late results cannot overwrite a newer selection.
- Scope animation to the changing value or an explicit transaction. Respect Reduce Motion. Use a completion callback for dependent actions and keep correctness independent of animation duration.
- Check the [deployment target](../../../../../mobile/ios-deployment-target) and [project settings](../../../../../mobile/iosApp/project.yml) before adopting an API. Check the oldest supported OS and review the view with the [mobile checks](../../../land/mobile.md).
