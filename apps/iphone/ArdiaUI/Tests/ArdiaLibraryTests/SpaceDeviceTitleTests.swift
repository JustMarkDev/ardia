import ArdiaDesign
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

  @Test("Space device selection prefers a Mac over a phone and honors explicit picks")
  func spaceDeviceSelection() {
    let link = SpaceLink(id: "t1", url: "https://example.com", title: "Example", host: "example.com")
    let phone = SpaceDevice(id: "phone", name: "iPhone", kind: .phone, links: [link], lastSeen: now.addingTimeInterval(-120))
    let mac = SpaceDevice(id: "mac", name: "shivam’s MacBook Pro", kind: .laptop, links: [link], lastSeen: now.addingTimeInterval(-120))
    let emptyMac = SpaceDevice(id: "empty", name: "Empty Mac", kind: .laptop, links: [], lastSeen: now)
    let page = SpacePage(id: "main", name: "main", look: .defaultLook, devices: [emptyMac, phone, mac])
    #expect(page.activeDevices.map(\.id) == ["phone", "mac"])
    #expect(page.selectedDevice(id: nil)?.id == "mac")
    #expect(page.selectedDevice(id: "phone")?.id == "phone")
    #expect(page.selectedDevice(id: "missing")?.id == "mac")
    #expect(mac.menuTitle(now: now).hasPrefix("shivam’s MacBook Pro · "))
  }

  @Test("SpacesState collects unique active devices across pages and filters open links by device")
  func spacesStateDevicesAndFiltering() {
    let linkA = SpaceLink(id: "a", url: "https://a.example", title: "A", host: "a.example")
    let linkB = SpaceLink(id: "b", url: "https://b.example", title: "B", host: "b.example")
    let linkC = SpaceLink(id: "c", url: "https://c.example", title: "C", host: "c.example")
    let home = SpacePage(id: "home", name: "Home", look: .defaultLook, devices: [
      SpaceDevice(id: "phone", name: "iPhone", kind: .phone, links: [linkA]),
      SpaceDevice(id: "mbp", name: "MacBook Pro", kind: .laptop, links: [linkB]),
    ])
    let work = SpacePage(id: "work", name: "Work", look: .defaultLook, devices: [
      SpaceDevice(id: "mbp", name: "MacBook Pro", kind: .laptop, links: [linkC]),
      SpaceDevice(id: "studio", name: "Mac Studio", kind: .desktop, links: [linkA]),
      SpaceDevice(id: "empty", name: "Empty Mac", kind: .laptop, links: []),
    ])
    let state = SpacesState(sync: .on(attention: nil), pages: [home, work], currentId: "home")
    #expect(state.availableDevices.map(\.id) == ["phone", "mbp", "studio"])
    #expect(state.selectedDevice(id: nil)?.id == "mbp")
    #expect(state.selectedDevice(id: "studio")?.id == "studio")
    #expect(state.selectedDevice(id: "missing")?.id == "mbp")
    #expect(home.openLinks(forDevice: "mbp").map(\.id) == ["b"])
    #expect(home.openLinks(forDevice: "studio").isEmpty)
    #expect(work.openLinks(forDevice: "studio").map(\.id) == ["a"])
  }
}
