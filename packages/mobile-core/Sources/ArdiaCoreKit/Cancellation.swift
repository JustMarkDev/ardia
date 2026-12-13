public import ArdiaMobile

public func withCoreCancellation<T: Sendable>(
    _ body: @Sendable (CancelToken) async throws -> T
) async throws(CoreError) -> T {
    let token = CancelToken()
    if Task.isCancelled {
        throw CoreError.Cancelled
    }
    do {
        return try await withTaskCancellationHandler {
            try await body(token)
        } onCancel: {
            token.cancel()
        }
    } catch {
        throw CoreError(folding: error)
    }
}

public func coreCall<T>(_ body: () throws -> T) throws(CoreError) -> T {
    do {
        return try body()
    } catch {
        throw CoreError(folding: error)
    }
}

public func coreCall<T: Sendable>(_ body: () async throws -> T) async throws(CoreError) -> T {
    do {
        return try await body()
    } catch {
        throw CoreError(folding: error)
    }
}

extension CoreError {
    public init(folding error: any Error) {
        if let core = error as? CoreError {
            self = core
        } else if error is CancellationError {
            self = .Cancelled
        } else {
            self = .Internal(code: "ffi")
        }
    }
}
