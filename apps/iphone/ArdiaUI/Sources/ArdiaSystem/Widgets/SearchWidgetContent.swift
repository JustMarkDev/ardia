#if os(iOS)
  import ArdiaDesign
  import SwiftUI
  import WidgetKit

  public struct SearchWidgetContent: View {
    public var size: SystemWidgetSize
    public var showsBackground: Bool
    public var key: LinkKey?

    @Environment(\.widgetRenderingMode) private var renderingMode

    public init(size: SystemWidgetSize, showsBackground: Bool, key: LinkKey?) {
      self.size = size
      self.showsBackground = showsBackground
      self.key = key
    }

    private var onBackdrop: Bool { showsBackground && renderingMode == .fullColor }

    private var ink: AnyShapeStyle { onBackdrop ? AnyShapeStyle(Color.white) : AnyShapeStyle(WidgetPalette.accent) }

    public var body: some View {
      VStack(alignment: .leading, spacing: 0) {
        HStack(alignment: .top) {
          ArdiaLogoMark()
            .frame(width: 46, height: 37)
            .shadow(color: .black.opacity(onBackdrop ? 0.12 : 0.08), radius: 6, y: 3)
          Spacer(minLength: 0)
          if size != .small {
            Text("Ardia")
              .textRole(.supporting).fontDesign(.rounded).bold()
              .foregroundStyle(ink)
              .widgetAccentable()
          }
        }
        Spacer(minLength: Spacing.tight)
        HStack(spacing: Spacing.tight) {
          if let search = SystemLink.search(query: nil).url(signedWith: key) {
            Link(destination: search) { searchCapsule }
          }
          if size != .small, let voice = SystemLink.voiceSearch.url(signedWith: key) {
            Link(destination: voice) { roundButton(symbol: "mic.fill", label: "Voice Search") }
          }
          if size != .small, let incognito = SystemLink.incognito.url(signedWith: key) {
            Link(destination: incognito) { roundButton(symbol: "eyes", label: "New Incognito Tab") }
          }
        }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
      .dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }

    private var searchCapsule: some View {
      HStack(spacing: 6) {
        Image(systemName: "magnifyingglass")
          .textRole(.supporting).bold()
        Text(size == .small ? "Search" : "Search or Enter Address")
          .textRole(.supporting).fontWeight(.semibold)
          .lineLimit(1)
          .minimumScaleFactor(0.8)
        Spacer(minLength: 0)
      }
      .dynamicTypeSize(.large)
      .foregroundStyle(ink)
      .padding(.horizontal, 14)
      .frame(height: HitTarget.minimum)
      .frame(maxWidth: .infinity)
      .background(capsuleFill, in: ContainerRelativeShape())
      .overlay { stroke }
      .widgetAccentable()
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text("Search"))
    }

    private func roundButton(symbol: String, label: LocalizedStringResource) -> some View {
      Image(systemName: symbol)
        .textRole(.label)
        .dynamicTypeSize(.large)
        .foregroundStyle(ink)
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
        .background(capsuleFill, in: ContainerRelativeShape())
        .overlay { stroke }
        .widgetAccentable()
        .accessibilityLabel(Text(label))
    }

    @ViewBuilder
    private var stroke: some View {
      if onBackdrop {
        ContainerRelativeShape().strokeBorder(Color.white.opacity(WidgetPalette.strokeOnBackdropOpacity), lineWidth: 0.5)
      }
    }

    private var capsuleFill: AnyShapeStyle {
      onBackdrop
        ? AnyShapeStyle(Color.white.opacity(WidgetPalette.capsuleOnBackdropOpacity))
        : AnyShapeStyle(Color.primary.opacity(WidgetPalette.capsulePlainOpacity))
    }
  }
#endif
