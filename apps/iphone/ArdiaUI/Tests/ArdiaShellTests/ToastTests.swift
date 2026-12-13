import ArdiaDesign
import CoreGraphics
import SwiftUI
import Testing
@testable import ArdiaShell

struct ToastTests {
  @Test func `a toast lasts 2.4 s and then leaves`() async {
    let clock = ManualClock()
    let center = ToastCenter(clock: clock)
    center.show(.noOpenTabs())
    await clock.waitForSleepers(1)
    clock.advance(by: .milliseconds(2399))
    await settle()
    #expect(center.current != nil)
    clock.advance(by: .milliseconds(1))
    await settle()
    #expect(center.current == nil)
  }

  @Test func `long and action toasts last 3.2 s and 5 s`() {
    #expect(Toast.unsavedChanges().duration == .milliseconds(3200))
    #expect(Toast(key: "x", title: "X", action: Toast.Action(title: "Undo") {}).duration == .seconds(5))
  }

  @Test func `the same key updates in place and restarts the timer`() async {
    let clock = ManualClock()
    let center = ToastCenter(clock: clock)
    center.show(Toast(key: "k", title: "One"))
    await clock.waitForSleepers(1)
    clock.advance(by: .seconds(2))
    center.show(Toast(key: "k", title: "Two"))
    await clock.waitForSleepers(1)
    clock.advance(by: .seconds(1))
    await settle()
    #expect(center.current?.title == "Two")
    clock.advance(by: .seconds(2))
    await settle()
    #expect(center.current == nil)
  }

  @Test func `holding stops the timer and releasing restarts it`() async {
    let clock = ManualClock()
    let center = ToastCenter(clock: clock)
    center.show(.noOpenTabs())
    center.hold()
    clock.advance(by: .seconds(10))
    await settle()
    #expect(center.current != nil)
    center.release()
    await clock.waitForSleepers(1)
    clock.advance(by: .milliseconds(2400))
    await settle()
    #expect(center.current == nil)
  }

  @Test func `running the action dismisses then performs once`() {
    var runs = 0
    let center = ToastCenter(clock: ManualClock())
    center.show(Toast(key: "undo", title: "Closed", action: Toast.Action(title: "Undo") { runs += 1 }))
    center.runAction()
    center.runAction()
    #expect(runs == 1)
    #expect(center.current == nil)
  }

  @Test func `outcome haptics fire once per new toast`() {
    let haptics = Haptics(recordsPlayed: true)
    let center = ToastCenter(haptics: haptics, clock: ManualClock())
    center.show(.copiedLink())
    center.show(.copiedLink())
    center.show(.noOpenTabs())
    #expect(haptics.played == [.success])
  }

  @Test func `warning toasts use the warning glyph`() {
    #expect(Toast(key: "w", title: "W", systemImage: "link", tone: .warning).systemImage == "exclamationmark.triangle.fill")
  }

  @Test func `drag dismisses past 24 pt or a projected 40 pt`() {
    #expect(ToastCard.dismisses(translation: 25, projected: 0))
    #expect(ToastCard.dismisses(translation: 0, projected: 41))
    #expect(!ToastCard.dismisses(translation: 20, projected: 30))
  }

  let screen = CGSize(width: 402, height: 874)
  let safe = EdgeInsets(top: 62, leading: 0, bottom: 34, trailing: 0)

  @Test func `toast sits 8 above the expanded bar`() {
    let placement = ToastPlacement.resolve(screen: screen, safeArea: safe, anchor: .barTop(fromBottom: 68), miniPlayerShowing: false, keyboardHeight: 0, keyboardWasUpOnArrival: false)
    #expect(placement.edge == .bottom(76))
    #expect(placement.side == 20)
    #expect(placement.corner == 26)
  }

  @Test func `toast without a bar sits above the safe area and lifts over the mini player`() {
    let placement = ToastPlacement.resolve(screen: screen, safeArea: safe, anchor: .none, miniPlayerShowing: true, keyboardHeight: 0, keyboardWasUpOnArrival: false)
    #expect(placement.edge == .bottom(34 + 8 + 66))
  }

  @Test func `keyboard up on arrival pins the toast to the top, a rising one pushes it up`() {
    let pinned = ToastPlacement.resolve(screen: screen, safeArea: safe, anchor: .barTop(fromBottom: 86), miniPlayerShowing: false, keyboardHeight: 336, keyboardWasUpOnArrival: true)
    #expect(pinned.edge == .top(66))
    let rising = ToastPlacement.resolve(screen: screen, safeArea: safe, anchor: .barTop(fromBottom: 86), miniPlayerShowing: false, keyboardHeight: 336, keyboardWasUpOnArrival: false)
    #expect(rising.edge == .bottom(344))
  }
}
