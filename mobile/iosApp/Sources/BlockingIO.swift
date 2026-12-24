import Dispatch

/// Run synchronous framework and file calls on a serial queue without losing the caller's task cancellation.
actor BlockingIO {
    private nonisolated let queue: DispatchSerialQueue

    init(_ label: String) {
        queue = DispatchSerialQueue(label: "org.centraid.\(label)", qos: .utility)
    }

    nonisolated var unownedExecutor: UnownedSerialExecutor { queue.asUnownedSerialExecutor() }

    func run<T: Sendable>(_ operation: @Sendable () throws -> T) rethrows -> T {
        try operation()
    }
}
