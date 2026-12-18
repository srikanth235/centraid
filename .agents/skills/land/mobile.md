# What mobile evidence proves

Rebuild the linked Rust core for the target before judging a native change. A stale archive can link successfully. Regenerate affected project files and shared artifacts from their sources. The [mobile guide](../../../mobile/README.md) owns platform prerequisites, commands and build order.

- A Rust screen test proves the shared decision. The Linux JVM profile exercises bindings against the real library and checks generated artifacts. Neither proves Compose or SwiftUI rendering.
- A native build proves compilation. Inspect the [PR workflow](../../../.github/workflows/gate.yml) to see which platform suites ran. Android room captures are opt-in. Check unit-test artifacts before claiming screenshots exist.
- Use a [disposable demo vault](../../../mobile/README.md) and synthetic credentials. Inspect captures, filenames, paths, notifications and test artifacts for private data before sharing. Keep capture protections enabled.
- Run the relevant [journey](../../../mobile/maestro/) and compare actual screens with the [boards](../design/mockups.md). Record the screenshots inspected on each platform before and after, light and dark. Include accessibility and interruption where affected.
- For permissions, system handoffs, background work and performance, identify what requires real hardware. Name the reference device for performance claims. A simulator or emulator cannot establish a device ceiling. Device spend requires owner approval.
