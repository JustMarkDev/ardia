public import ArdiaMobile

public struct CoreEvents: AsyncSequence, Sendable {
    public typealias Element = CoreEvent
    public typealias Failure = Never

    let stream: EventStream

    public init(stream: EventStream) {
        self.stream = stream
    }

    public func makeAsyncIterator() -> Iterator {
        Iterator(stream: stream)
    }

    public struct Iterator: AsyncIteratorProtocol {
        let stream: EventStream

        public mutating func next() async -> CoreEvent? {
            await Self.pull(stream)
        }

        public mutating func next(isolation actor: isolated (any Actor)?) async -> CoreEvent? {
            await Self.pull(stream)
        }

        private static func pull(_ stream: EventStream) async -> CoreEvent? {
            await withTaskCancellationHandler {
                await stream.next()
            } onCancel: {
                stream.close()
            }
        }
    }
}
