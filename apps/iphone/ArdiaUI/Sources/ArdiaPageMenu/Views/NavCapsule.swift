#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct NavCapsule: View {
  let facts: PageMenuFacts
  let feedback: String?
  let run: (PageMenuAction) -> Void
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var colorScheme

  private var titleBelow: Bool {
    Typography.fontScale(for: dynamicTypeSize) >= LargeTextThreshold.pageMenuTitleBelowButtons
  }

  var body: some View {
    VStack(spacing: 0) {
      HStack(spacing: 0) {
        glyph("chevron.left", label: String(localized: "Back"), enabled: facts.canGoBack) { run(.back) }
        glyph("chevron.right", label: String(localized: "Forward"), enabled: facts.canGoForward) { run(.forward) }
        if titleBelow {
          Spacer(minLength: 0)
        } else {
          title.frame(maxWidth: .infinity)
        }
        if PageMenuLayout.showsPin(facts) {
          let pinned = PageMenuLayout.isPinned(facts)
          glyph(pinned ? "star.fill" : "star", label: pinned ? String(localized: "Pinned to Mac") : String(localized: "Pin to Mac"), enabled: PageMenuLayout.pinEnabled(facts)) { run(.togglePin) }
        }
        if facts.isLoading {
          glyph("xmark", label: String(localized: "Stop Loading"), enabled: true) { run(.stop) }
        } else {
          glyph("arrow.clockwise", label: String(localized: "Reload"), enabled: facts.isWebPage) { run(.reload) }
        }
      }
      if titleBelow {
        Divider().padding(.leading, Spacing.page)
        title
          .frame(maxWidth: .infinity, alignment: .leading)
          .padding(.vertical, Spacing.tight)
          .padding(.horizontal, Spacing.small)
      }
    }
    .padding(.horizontal, Spacing.hairline)
    .frame(minHeight: 46)
    .background(Color(.secondarySystemGroupedBackground), in: UnevenRoundedRectangle(topLeadingRadius: PageMenuLayout.capsuleTopCorner, bottomLeadingRadius: PageMenuLayout.groupCorner, bottomTrailingRadius: PageMenuLayout.groupCorner, topTrailingRadius: PageMenuLayout.capsuleTopCorner, style: .continuous))
  }

  private var title: some View {
    Button { run(.editAddress) } label: {
      Group {
        if let feedback {
          Text(feedback)
            .textRole(.label)
            .foregroundStyle(RGBA(SpaceInk.accent(for: model.spaceLook, dark: colorScheme == .dark).ink).color)
            .lineLimit(2)
            .multilineTextAlignment(.center)
            .transition(.opacity)
        } else {
          titleText
            .textRole(.supporting)
            .lineLimit(1)
            .truncationMode(.tail)
            .transition(.opacity)
        }
      }
      .frame(minHeight: 46)
      .padding(.horizontal, Spacing.hairline)
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaFilled)
    .foregroundStyle(SemanticColor.text.scheme.style)
    .accessibilityHint(Text("Edits the search"))
  }

  private var titleText: Text {
    let parts = PageMenuLayout.titleParts(url: facts.url, title: facts.title, isWebPage: facts.isWebPage)
    if titleBelow {
      return Text("\(Text(parts.host))\(Text(parts.rest).foregroundStyle(SemanticColor.supporting.color))")
    }
    return Text("\(Text(parts.host).fontWeight(.semibold))\(Text(parts.rest).foregroundStyle(SemanticColor.supporting.color))")
  }

  private func glyph(_ systemImage: String, label: String, enabled: Bool, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: systemImage)
        .font(.system(size: TextRole.body.referenceSize))
        .foregroundStyle(enabled ? SemanticColor.text.color : ColorRoles.tertiaryInk.color)
        .frame(width: HitTarget.minimum, height: 46)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .disabled(!enabled)
    .accessibilityLabel(Text(label))
  }
}
#endif
