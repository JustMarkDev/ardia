import ArdiaDesign
import Foundation
import Observation

@Observable
public final class ToastCenter {
  public private(set) var current: Toast?
  public private(set) var isHeld = false
  public private(set) var generation = 0

  @ObservationIgnored private let clock: any Clock<Duration>
  @ObservationIgnored private let haptics: Haptics?
  @ObservationIgnored private var timer: Task<Void, Never>?

  public init(haptics: Haptics? = nil, clock: any Clock<Duration> = ContinuousClock()) {
    self.haptics = haptics
    self.clock = clock
  }

  public func show(_ toast: Toast) {
    let isUpdate = current?.key == toast.key
    current = toast
    generation += 1
    if let outcome = toast.outcome, !isUpdate { haptics?.play(outcome) }
    if !isHeld { startTimer() }
  }

  public func dismiss() {
    timer?.cancel()
    timer = nil
    isHeld = false
    current = nil
  }

  public func dismiss(key: String) {
    guard current?.key == key else { return }
    dismiss()
  }

  public func hold() {
    guard current != nil else { return }
    isHeld = true
    timer?.cancel()
    timer = nil
  }

  public func release() {
    guard isHeld else { return }
    isHeld = false
    if current != nil { startTimer() }
  }

  public func runAction() {
    guard let action = current?.action else { return }
    dismiss()
    action.perform()
  }

  private func startTimer() {
    timer?.cancel()
    guard let toast = current else { return }
    let expected = generation
    let clock = clock
    timer = Task { [weak self] in
      do {
        try await clock.sleep(for: toast.duration)
      } catch {
        return
      }
      guard let self, self.generation == expected, !self.isHeld else { return }
      self.current = nil
      self.timer = nil
    }
  }
}
