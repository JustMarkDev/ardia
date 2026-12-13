import ArdiaDesign
import ArdiaShell
import SwiftUI

struct MacWindowSketch: View {
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var colorScheme

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: SyncSketch.macRadius, style: .continuous)
    HStack(spacing: 0) {
      VStack(alignment: .leading, spacing: SyncSketch.sidebarGap) {
        HStack(spacing: SyncSketch.lightGap) {
          ForEach(SyncSketch.trafficLights, id: \.self) { light in
            Circle()
              .fill(light.color)
              .frame(width: SyncSketch.light, height: SyncSketch.light)
          }
        }
        .padding(.bottom, Spacing.hairline)
        ForEach(SyncSketch.tabs, id: \.look) { tab in
          HStack(spacing: SyncSketch.tabGap) {
            RoundedRectangle(cornerRadius: SyncSketch.tabSwatchRadius)
              .fill(RGBA(tab.look.swatch).color)
              .frame(width: SyncSketch.tabSwatch, height: SyncSketch.tabSwatch)
            Capsule()
              .fill(.primary.opacity(0.18))
              .frame(width: tab.width, height: SyncSketch.tabBar)
          }
        }
      }
      .padding(SyncSketch.sidebarPadding)
      .frame(width: SyncSketch.sidebarWidth, alignment: .topLeading)
      .frame(maxHeight: .infinity, alignment: .top)
      .background {
        SpaceGradient(look: model.spaceLook, incognito: false, dark: colorScheme == .dark)
      }
      .clipped()
      VStack(spacing: SyncSketch.qrGap) {
        SketchQR(side: SyncSketch.qr, color: .primary)
        Capsule()
          .fill(.primary.opacity(0.14))
          .frame(width: SyncSketch.lineWide, height: SyncSketch.tabBar)
        Capsule()
          .fill(.primary.opacity(0.1))
          .frame(width: SyncSketch.lineNarrow, height: SyncSketch.tabBar)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .background(OnboardingInk.welcome.style)
    }
    .frame(width: SyncSketch.macWidth, height: SyncSketch.macHeight)
    .clipShape(shape)
    .overlay(shape.strokeBorder(.primary.opacity(0.1), lineWidth: 1))
    .compositingGroup()
    .shadow(color: SyncSketch.macShadow.color, radius: 18, y: 8)
  }
}
