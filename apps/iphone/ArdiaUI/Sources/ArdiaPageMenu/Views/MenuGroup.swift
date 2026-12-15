#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct MenuGroup: View {
  let rows: [PageMenuRow]
  let isLast: Bool
  let run: (PageMenuAction) -> Void
  let confirmTranslate: () -> Void
  let openSite: () -> Void
  @ScaledMetric(relativeTo: .body) private var iconColumn: CGFloat = MenuRow.iconColumn

  var body: some View {
    VStack(spacing: 0) {
      ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
        if index > 0 { Divider().padding(.leading, Spacing.page + iconColumn + MenuRow.iconGap) }
        MenuRow(row: row, run: run, confirmTranslate: confirmTranslate, openSite: openSite)
      }
    }
    .background(Color(.secondarySystemGroupedBackground))
    .clipShape(
      ConcentricRectangle(
        uniformTopCorners: .fixed(PageMenuLayout.groupCorner),
        uniformBottomCorners: isLast ? .concentric(minimum: .fixed(PageMenuLayout.groupCorner)) : .fixed(PageMenuLayout.groupCorner)
      )
    )
  }
}

struct MenuRow: View {
  static let iconColumn: CGFloat = 30
  static let iconGap: CGFloat = 14

  let row: PageMenuRow
  let run: (PageMenuAction) -> Void
  let confirmTranslate: () -> Void
  let openSite: () -> Void
  @ScaledMetric(relativeTo: .body) private var iconColumn: CGFloat = MenuRow.iconColumn

  var body: some View {
    switch row {
    case .contentBlockers(let isOn, let blocked):
      label(trailing: {
        HStack(spacing: Spacing.tight) {
          if isOn, blocked > 0 {
            Text(blocked.formatted())
              .font(.subheadline)
              .monospacedDigit()
              .foregroundStyle(.secondary)
          }
          Toggle(row.title, isOn: Binding(get: { isOn }, set: { run(.setBlockers($0)) }))
            .labelsHidden()
        }
      })
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(row.title))
      .accessibilityValue(Text(isOn ? "Blocked \(blocked)" : "Off"))
      .accessibilityHint(Text("Closes the menu and reloads the page."))
      .accessibilityAddTraits(.isToggle)
      .accessibilityAction { run(.setBlockers(!isOn)) }
    case .sendToDevices(let devices):
      Menu {
        ForEach(devices) { device in
          Button(device.name, systemImage: device.kind == .mac ? "laptopcomputer" : "iphone") { run(.send(deviceID: device.id)) }
        }
      } label: {
        label(trailing: {
          Image(systemName: "chevron.up.chevron.down")
            .font(.footnote.weight(.semibold))
            .foregroundStyle(.tertiary)
        })
      }
      .buttonStyle(.ardiaRow)
    default:
      Button(action: tap) {
        label(trailing: {
          if row == .siteSettings {
            Image(systemName: "chevron.right")
              .font(.footnote.weight(.semibold))
              .foregroundStyle(.tertiary)
              .accessibilityHidden(true)
          }
        })
      }
      .buttonStyle(.ardiaRow)
    }
  }

  private func tap() {
    switch row {
    case .summarize: run(.summarize)
    case .sendTo(let device): run(.send(deviceID: device.id))
    case .fillPassword: run(.fillPassword)
    case .translate: confirmTranslate()
    case .print: run(.print)
    case .addToHomeScreen: run(.addToHomeScreen)
    case .siteSettings: openSite()
    case .openInApp: run(.openInApp)
    case .openInDefaultBrowser: run(.openInDefaultBrowser)
    case .readingList: run(.toggleReadingList)
    case .hideDistractingItems: run(.hideDistractingItems)
    case .showHiddenItems: run(.showHiddenItems)
    case .contentBlockers, .sendToDevices: break
    }
  }

  private func label(@ViewBuilder trailing: () -> some View) -> some View {
    HStack(spacing: Self.iconGap) {
      Image(systemName: row.systemImage)
        .font(.title3)
        .foregroundStyle(.primary)
        .frame(width: iconColumn)
        .accessibilityHidden(true)
      Text(row.title)
        .font(.body)
        .foregroundStyle(.primary)
        .padding(.vertical, Spacing.tight)
      Spacer(minLength: Spacing.tight)
      trailing()
    }
    .padding(.horizontal, Spacing.page)
    .frame(minHeight: 52)
    .contentShape(.rect)
  }
}
#endif
