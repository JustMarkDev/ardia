import SwiftUI

extension View {
  public func symbolSwap() -> some View {
    contentTransition(.symbolEffect(.replace))
  }

  public func symbolBounce(on value: some Equatable) -> some View {
    symbolEffect(.bounce, value: value)
  }
}
