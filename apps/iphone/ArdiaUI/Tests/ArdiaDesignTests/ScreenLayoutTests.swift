import ArdiaDesign
import CoreGraphics
import Foundation
import SwiftUI
import Testing

struct ScreenLayoutTests {
  private func space(_ width: CGFloat, _ height: CGFloat, top: CGFloat = 0, leading: CGFloat = 0, bottom: CGFloat = 0, trailing: CGFloat = 0, hinge: ScreenSpace.Hinge = .none) -> ScreenSpace {
    ScreenSpace(size: CGSize(width: width, height: height), safeInsets: EdgeInsets(top: top, leading: leading, bottom: bottom, trailing: trailing), hinge: hinge)
  }

  @Test func `a plain iPhone stays phone in both orientations`() {
    #expect(ScreenLayout.resolve(space(402, 874, top: 62, bottom: 34)) == .phone)
    #expect(ScreenLayout.resolve(space(874, 402, leading: 62, bottom: 21, trailing: 62)) == .phone)
    #expect(ScreenLayout.resolve(space(852, 393, leading: 59, bottom: 21, trailing: 59)) == .phone)
  }

  @Test func `the closed Duo fills the screen like any iPhone`() {
    #expect(ScreenLayout.resolve(space(382, 644, bottom: 34, trailing: 84, hinge: .closed)) == .phone)
  }

  @Test func `the open Duo fills the screen like any iPhone`() {
    #expect(ScreenLayout.resolve(space(867, 635, bottom: 34, trailing: 84, hinge: .fullyOpen)) == .phone)
  }

  @Test func `a full screen iPad is wide`() {
    #expect(ScreenLayout.resolve(space(834, 1158, top: 24, bottom: 20)) == .wide)
    #expect(ScreenLayout.resolve(space(1032, 1376, top: 24, bottom: 20)) == .wide)
  }

  @Test func `a half open Duo splits at a wide division and otherwise stays phone`() {
    var half = space(669, 900, top: 51, hinge: .partiallyOpen)
    half.divisions = [CGRect(x: 0, y: 430, width: 669, height: 20)]
    #expect(ScreenLayout.resolve(half) == .split(.init(top: 481, bottom: 501)))
    half.divisions = [CGRect(x: 300, y: 0, width: 20, height: 900)]
    #expect(ScreenLayout.resolve(half) == .phone)
  }

  @Test func `a narrow horizontal band is not a fold`() {
    var half = space(669, 900, hinge: .partiallyOpen)
    half.divisions = [CGRect(x: 0, y: 430, width: 300, height: 20)]
    #expect(half.horizontalFold == nil)
    #expect(ScreenLayout.resolve(half) == .phone)
  }

  @Test func `the canvas switch forces wide and split only`() {
    #expect(DuoCanvas.Mode(argument: "open") == .wide)
    #expect(DuoCanvas.Mode(argument: "wide") == .wide)
    #expect(DuoCanvas.Mode(argument: "WIDE") == .wide)
    #expect(DuoCanvas.Mode(argument: "half") == .split)
    #expect(DuoCanvas.Mode(argument: "split") == .split)
    #expect(DuoCanvas.Mode(argument: "column") == nil)
    #expect(DuoCanvas.Mode(argument: "closed") == nil)
  }

  @Test func `a forced split folds the canvas in half when the canvas fits`() {
    let ipad = space(1032, 1332, top: 24, bottom: 20)
    #expect(DuoCanvas.canvas(for: .split, fitting: ipad.screen) == DuoCanvas.openSize)
    #expect(DuoCanvas.forcedLayout(.wide, for: ipad) == .wide)
    #expect(DuoCanvas.forcedLayout(.split, for: ipad) == .split(.init(top: 465.5, bottom: 485.5)))
    #expect(DuoCanvas.forcedLayout(nil, for: ipad) == nil)
  }

  @Test func `on the open Duo the forced layout fills its 951 by 669 window`() {
    let open = space(867, 635, bottom: 34, trailing: 84, hinge: .fullyOpen)
    #expect(open.screen == CGSize(width: 951, height: 669))
    #expect(DuoCanvas.canvas(for: .wide, fitting: open.screen) == nil)
    #expect(DuoCanvas.forcedLayout(.split, for: open) == .split(.init(top: 324.5, bottom: 344.5)))
    #expect(DuoCanvas.layout(open, forced: nil) == .phone)
    #expect(DuoCanvas.layout(open, forced: .wide) == .wide)
  }

  @Test func `no canvas is drawn before the screen is measured or without a mode`() {
    #expect(DuoCanvas.canvas(for: .wide, fitting: .zero) == nil)
    #expect(DuoCanvas.canvas(for: nil, fitting: CGSize(width: 2000, height: 2000)) == nil)
  }

  @Test func `the canvas mode comes from the launch argument domain`() throws {
    let defaults = try #require(UserDefaults(suiteName: "ScreenLayoutTests.\(UUID().uuidString)"))
    #expect(DuoCanvas.mode(defaults: defaults) == nil)
    defaults.set("split", forKey: DuoCanvas.argument)
    #expect(DuoCanvas.mode(defaults: defaults) == .split)
    defaults.set("sideways", forKey: DuoCanvas.argument)
    #expect(DuoCanvas.mode(defaults: defaults) == nil)
  }

  @Test func `the report carries the layout the space and what was forced`() {
    let closed = ScreenLayoutReport.line(space: space(382, 644, bottom: 34, trailing: 84, hinge: .closed), forced: nil)
    #expect(closed == "layout=phone hinge=closed size=382x644 safe=0,0,34,84 divisions=0 forced=none")
    let forced = ScreenLayoutReport.line(space: space(1032, 1332, top: 24, bottom: 20), forced: .split)
    #expect(forced.contains("layout=split"))
    #expect(forced.contains("forced=split"))
    #expect(forced.contains("fold=465.5-485.5"))
    #expect(forced.contains("canvas=669x951"))
  }

  @Test func `spaces compare by geometry, hinge and divisions`() {
    let a = space(382, 644, bottom: 34, trailing: 84, hinge: .closed)
    var b = a
    #expect(a == b)
    #expect(Set([a, b]).count == 1)
    b.hinge = .fullyOpen
    #expect(a != b)
    b = a
    b.safeInsets.trailing = 0
    #expect(a != b)
    b = a
    b.divisions = [CGRect(x: 0, y: 1, width: 2, height: 3)]
    #expect(a != b)
  }

  @Test func `only wide and split are Duo layouts`() {
    #expect(!ScreenLayout.phone.isDuo)
    #expect(ScreenLayout.wide.isDuo)
    #expect(ScreenLayout.split(.init(top: 1, bottom: 2)).isDuo)
    #expect(ScreenLayout.split(.init(top: 1, bottom: 2)).fold == .init(top: 1, bottom: 2))
    #expect(ScreenLayout.wide.fold == nil)
    #expect([ScreenLayout.phone, .wide, .split(.init(top: 0, bottom: 0))].map(\.name) == ["phone", "wide", "split"])
  }
}
