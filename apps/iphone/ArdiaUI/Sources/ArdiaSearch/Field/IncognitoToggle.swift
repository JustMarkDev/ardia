import ArdiaDesign
import SwiftUI

struct SearchFieldAccessoryButton: View {
  let title: LocalizedStringKey
  let systemImage: String
  let ink: Color
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      Label(title, systemImage: systemImage)
        .labelStyle(.iconOnly)
        .font(.system(size: SearchGeometry.accessoryGlyph))
        .foregroundStyle(ink)
        .padding(.leading, SearchGeometry.accessoryLead)
        .frame(width: SearchGeometry.accessorySlot, height: SearchGeometry.accessorySlot)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
  }
}

struct IncognitoToggle: View {
  let isOn: Bool
  let showsAccessory: Bool
  let voice: () -> Void
  let toggle: () -> Void

  @Environment(\.colorScheme) private var scheme
  @Environment(\.haptics) private var haptics

  var body: some View {
    HStack(spacing: 0) {
      if showsAccessory {
        accessory
      }
      Button(action: flip) {
        IncognitoEyes(isOpen: !isOn, size: IncognitoEyes.Size.searchToggle)
          .foregroundStyle(SearchInk.color(isOn ? SearchInk.primary : SearchInk.tertiary, scheme: scheme, incognito: isOn))
          .frame(width: SearchGeometry.accessorySlot, height: SearchGeometry.accessorySlot)
          .contentShape(.rect)
      }
      .accessibilityLabel("Incognito")
      .accessibilityValue(isOn ? "On" : "Off")
      .accessibilityAddTraits(.isToggle)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
  }

  private var accessory: some View {
    ViewThatFits(in: .horizontal) {
      Button(action: flip) {
        Text("Incognito")
          .textRole(.caption)
          .fontWeight(.semibold)
          .foregroundStyle(IncognitoColors.toggleWord.color)
          .lineLimit(1)
          .padding(.trailing, Spacing.scale[2])
          .frame(minWidth: SearchGeometry.accessorySlot, minHeight: SearchGeometry.accessorySlot)
          .contentShape(.rect)
      }
      .fixedSize()
      .opacity(isOn ? 1 : 0)
      .animation(isOn ? fadeIn : fadeOut, value: isOn)
      .allowsHitTesting(isOn)
      .accessibilityHidden(true)
      Color.clear.frame(width: SearchGeometry.accessorySlot, height: SearchGeometry.accessorySlot)
    }
    .overlay(alignment: .trailing) {
      if !isOn, VoiceAvailability.isAvailable {
        SearchFieldAccessoryButton(
          title: "Voice Search",
          systemImage: "mic",
          ink: SearchInk.color(SearchInk.tertiary, scheme: scheme, incognito: false),
          action: voice
        )
        .presentationSource(.voice)
        .transition(.asymmetric(insertion: .opacity.animation(fadeIn), removal: .opacity.animation(fadeOut)))
      }
    }
    .animation(Motion.fade, value: isOn)
  }

  private var fadeOut: Animation { Motion.contentOut.animation }
  private var fadeIn: Animation { Motion.contentOut.animation.delay(Motion.contentOut.duration) }

  private func flip() {
    haptics?.play(.selection)
    toggle()
  }
}
