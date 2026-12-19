import ArdiaLibrary
import Foundation
import Testing

@Suite struct SpaceDeviceTitleTests {
  private let now = Date(timeIntervalSince1970: 1_800_000_000)

  private func device(_ id: String = "mac", name: String = "Studio Mac", kind: DeviceKind = .laptop, seen: TimeInterval? = 120) -> SpaceDevice {
    SpaceDevice(id: id, name: name, kind: kind, links: [], lastSeen: seen.map { now.addingTimeInterval(-$0) })
  }

  @Test("A lone device shows only how fresh it is, never its name")
  func loneDeviceShowsOnlyTime() {
    let title = device().sectionTitle(showsName: false, now: now)
    #expect(!title.contains("Studio Mac"))
    #expect(!title.contains("On your Mac"))
    #expect(!title.isEmpty)
  }

  @Test("VoiceOver still hears where the tabs come from")
  func spokenTitleNamesThePlace() {
    #expect(device().spokenTitle(showsName: false, now: now).hasPrefix("On your Mac, "))
    #expect(device(kind: .phone).spokenTitle(showsName: false, now: now).hasPrefix("On your iPhone, "))
  }

  @Test("Seen under a minute ago reads as just now")
  func recentReadsJustNow() {
    #expect(device(seen: 20).sectionTitle(showsName: false, now: now) == "just now")
  }

  @Test("An unknown last-seen time falls back to the place")
  func unknownSeenShowsPlace() {
    #expect(device(seen: nil).sectionTitle(showsName: false, now: now) == "On your Mac")
  }

  @Test("Names appear only for devices that would share an icon")
  func namesOnlyWhenIconsCollide() {
    let laptop = device("a", kind: .laptop)
    let otherLaptop = device("b", name: "Work MacBook", kind: .laptop)
    let desktop = device("c", name: "Studio iMac", kind: .desktop)
    let phone = device("d", name: "iPhone", kind: .phone)
    #expect(SpaceDevice.namesShown(among: [laptop, desktop, phone]).isEmpty)
    #expect(SpaceDevice.namesShown(among: [laptop, otherLaptop, phone]) == ["a", "b"])
    #expect(otherLaptop.sectionTitle(showsName: true, now: now).hasPrefix("Work MacBook · "))
  }

  @Test("Desktop Macs get the desktop icon, laptops and unknown names the laptop icon")
  func macKindFromName() {
    #expect(DeviceKind.mac(named: "Luke’s iMac") == .desktop)
    #expect(DeviceKind.mac(named: "Mac mini") == .desktop)
    #expect(DeviceKind.mac(named: "Office Mac Studio") == .desktop)
    #expect(DeviceKind.mac(named: "Mac Pro") == .desktop)
    #expect(DeviceKind.mac(named: "shivam’s MacBook Pro") == .laptop)
    #expect(DeviceKind.mac(named: "Workstation") == .laptop)
  }
}
