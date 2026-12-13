#if os(iOS)
import ArdiaDesign
import ArdiaShell
import Foundation
import SwiftUI
import UIKit

public enum DeckDemo {
  public static func controller(
    app: AppModel, arguments: [String], thumbnails share: (@escaping TabThumbnails.Locate) -> TabThumbnails = { TabThumbnails(locate: $0) }
  ) -> DeckController {
    guard let plan = DeckDemoPlan(arguments: arguments) else { return DeckController(app: app, thumbnails: share { _ in nil }) }
    let folder = FileManager.default.temporaryDirectory.appending(path: "deck-demo", directoryHint: .isDirectory)
    let files = DeckDemoFiles()
    let thumbnails = share { id in
      guard let name = files.name(for: id) else { return nil }
      let file = folder.appending(path: name)
      return FileManager.default.fileExists(atPath: file.path) ? file : nil
    }
    let spaces = plan.spaces ? demoSpaces : []
    let source = ShellDeckSource(model: app, spaces: spaces, syncOn: plan.spaces, devices: plan.spaces ? ["Luke’s MacBook Pro"] : [])
    let controller = DeckController(app: app, source: source, thumbnails: thumbnails)
    seed(plan, app: app, source: source, folder: folder, files: files)
    if plan.grid { controller.deck.layout = .grid }
    controller.deck.refresh()
    return controller
  }

  static let demoSpaces = [
    DeckSpace(id: "home", name: "Home", symbol: "house", look: SpaceLook(preset: .blue)),
    DeckSpace(id: "work", name: "Work", symbol: "briefcase", look: SpaceLook(preset: .orange)),
    DeckSpace(id: "reading", name: "Reading", symbol: "book", look: SpaceLook(preset: .green)),
  ]

  private static func seed(_ plan: DeckDemoPlan, app: AppModel, source: ShellDeckSource, folder: URL, files: DeckDemoFiles) {
    let core = app.core
    let now = Int64(Date().timeIntervalSince1970 * 1000)
    if plan.tabs != nil || plan.incognito > 0 {
      for tab in core.tabsSnapshot().tabs { _ = try? core.apply(.close(id: tab.id), nowMs: now) }
    }
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    var lastNormal: String?
    var lastPrivate: String?
    let count = plan.tabs ?? 0
    for index in 0..<count {
      let site = DeckDemoSites.all[index % DeckDemoSites.all.count]
      guard let id = open(site, isPrivate: false, core: core, now: now + Int64(index)) else { continue }
      source.setTitle(id, site.title)
      if plan.spaces {
        let space = index % 5 == 3 ? "work" : (index % 7 == 5 ? "reading" : "home")
        source.assign(id, to: space)
      }
      if plan.received, index == count - 2 { source.markReceived(id, from: "Luke’s MacBook Pro") }
      if plan.snapshots { files.assign(id, render(site, key: "site-\(index % DeckDemoSites.all.count)", into: folder)) }
      lastNormal = id
    }
    for index in 0..<plan.incognito {
      let site = DeckDemoSites.incognito[index % DeckDemoSites.incognito.count]
      guard let id = open(site, isPrivate: true, core: core, now: now + Int64(count + index)) else { continue }
      source.setTitle(id, site.title)
      lastPrivate = id
    }
    let selected = plan.incognitoSide ? lastPrivate ?? lastNormal : lastNormal ?? lastPrivate
    _ = try? core.apply(.select(id: selected), nowMs: now)
    app.refreshTabs()
  }

  private static func open(_ site: DeckDemoSites.Site, isPrivate: Bool, core: any CoreServices, now: Int64) -> String? {
    guard let snapshot = try? core.apply(.open(url: site.url, isPrivate: isPrivate, fromAnotherApp: false), nowMs: now) else { return nil }
    return snapshot.selectedId
  }

  private static func render(_ site: DeckDemoSites.Site, key: String, into folder: URL) -> String {
    let name = key + ".jpg"
    let file = folder.appending(path: name)
    if FileManager.default.fileExists(atPath: file.path) { return name }
    let renderer = ImageRenderer(content: DeckDemoPage(site: site).frame(width: 402, height: 874))
    renderer.scale = 2
    if let image = renderer.uiImage, let data = image.jpegData(compressionQuality: 0.8) {
      try? data.write(to: file, options: .atomic)
    }
    return name
  }
}

struct DeckDemoPage: View {
  let site: DeckDemoSites.Site

  var body: some View {
    let ink = RGBA(RGB(hex: site.ink)).color
    let host = URL(string: site.url)?.host() ?? ""
    VStack(alignment: .leading, spacing: 14) {
      HStack {
        RoundedRectangle(cornerRadius: 6).fill(ink).frame(width: 28, height: 28)
        Text(host).font(.system(size: 15, weight: .semibold)).foregroundStyle(ink)
        Spacer()
        Capsule().fill(ink.opacity(0.12)).frame(width: 64, height: 26)
      }
      .padding(.top, 70)
      LinearGradient(colors: [ink.opacity(0.85), ink.opacity(0.45)], startPoint: .topLeading, endPoint: .bottomTrailing)
        .frame(height: 230)
        .clipShape(RoundedRectangle(cornerRadius: 14))
      Text(site.title)
        .font(.system(size: 28, weight: .bold))
        .foregroundStyle(Color(white: 0.1))
        .lineLimit(3)
      ForEach(0..<9, id: \.self) { line in
        Capsule()
          .fill(Color(white: 0.86))
          .frame(width: line % 3 == 2 ? 220 : 350, height: 10)
      }
      HStack(spacing: 12) {
        ForEach(0..<2, id: \.self) { _ in
          RoundedRectangle(cornerRadius: 12).fill(ink.opacity(0.15)).frame(height: 120)
        }
      }
      Spacer(minLength: 0)
    }
    .padding(.horizontal, 20)
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    .background(Color.white)
    .environment(\.colorScheme, .light)
  }
}
#endif
