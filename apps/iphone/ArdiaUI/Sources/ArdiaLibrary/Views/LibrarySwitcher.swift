#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct LibrarySwitcher: View {
  @Binding var section: LibrarySection
  let budget: CGFloat

  @Environment(\.haptics) private var haptics
  @ScaledMetric(relativeTo: .body) private var bodySize: CGFloat = LibrarySwitcherFit.nameSize
  @State private var frames: [LibrarySection: LibrarySwitcherFit.Frame] = [:]

  private nonisolated static let space = "librarySwitcher"

  var body: some View {
    let showsName = LibrarySwitcherFit.showsName(section.title, fontScale: Double(bodySize / LibrarySwitcherFit.nameSize), segments: LibrarySwitcherFit.segmentCount, budget: Double(budget))
    HStack(spacing: 0) {
      ForEach(LibrarySection.allCases, id: \.self) { item in
        segment(item, named: showsName && item == section)
          .onGeometryChange(for: CGRect.self) { proxy in
            proxy.frame(in: .named(Self.space))
          } action: { frame in
            frames[item] = LibrarySwitcherFit.Frame(x: Double(frame.minX), width: Double(frame.width))
          }
      }
    }
    .coordinateSpace(.named(Self.space))
    .contentShape(.rect)
    .gesture(DragGesture(minimumDistance: 0).onEnded { value in pick(at: value.location.x) })
    .accessibilityElement(children: .contain)
  }

  private func segment(_ item: LibrarySection, named: Bool) -> some View {
    let selected = item == section
    return HStack(spacing: LibrarySwitcherFit.nameGap) {
      Image(systemName: item.systemImage)
        .font(.system(size: LibrarySwitcherFit.glyph))
      if named {
        Text(item.title)
          .textRole(.label)
          .lineLimit(1)
          .dynamicTypeSize(...DynamicTypeSize.xxLarge)
      }
    }
    .foregroundStyle((selected ? SemanticColor.text : .icon).scheme.style)
    .padding(.horizontal, named ? LibrarySwitcherFit.namePadding : 0)
    .frame(minWidth: LibrarySwitcherFit.target, minHeight: LibrarySwitcherFit.target)
    .background {
      if selected {
        Capsule().fill(SemanticColor.rest.scheme.style)
      }
    }
    .contentShape(.rect)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(item.title))
    .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    .accessibilityAction { choose(item) }
  }

  private func pick(at x: CGFloat) {
    let sections = LibrarySection.allCases
    guard let index = LibrarySwitcherFit.segment(at: Double(x), frames: sections.map { frames[$0] }), sections.indices.contains(index) else { return }
    choose(sections[index])
  }

  private func choose(_ item: LibrarySection) {
    guard item != section else { return }
    _ = haptics?.play(.selection)
    withAnimation(Motion.snap.animation) { section = item }
  }
}
#endif
