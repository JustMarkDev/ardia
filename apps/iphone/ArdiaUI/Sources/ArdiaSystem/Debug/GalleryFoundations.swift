import ArdiaDesign
import SwiftUI

struct GalleryFoundations: View {
  let preset: SpacePreset
  @Binding var clarity: Double
  @Environment(\.colorScheme) private var scheme

  static let spacing: [(String, CGFloat)] = [
    ("hairline", Spacing.hairline),
    ("tight", Spacing.tight),
    ("small", Spacing.small),
    ("page", Spacing.page),
    ("medium", Spacing.medium),
    ("large", Spacing.large),
    ("section", Spacing.section),
  ]

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.large) {
      colors
      contrast
      radii
      spacing
      typography
      glassClarity
    }
  }

  private var colors: some View {
    GalleryCard("Colors", detail: "Twelve semantic roles, resolved for the current appearance") {
      LazyVGrid(columns: [GridItem(.adaptive(minimum: GalleryMetrics.colorColumn), spacing: Spacing.small, alignment: .leading)], alignment: .leading, spacing: Spacing.small) {
        ForEach(SemanticColor.allCases, id: \.self) { role in
          HStack(spacing: Spacing.small) {
            RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
              .fill(role.scheme.style)
              .overlay {
                RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
                  .strokeBorder(SemanticColor.border.scheme.style, lineWidth: 1)
              }
              .frame(width: GalleryMetrics.colorChip, height: GalleryMetrics.colorChip)
            VStack(alignment: .leading, spacing: Spacing.scale[1]) {
              Text(role.title).textRole(.label)
              Text(verbatim: Self.describe(role.scheme.resolved(for: scheme)))
                .textRole(.caption)
                .monospaced()
                .foregroundStyle(SemanticColor.supporting.scheme.style)
            }
          }
          .accessibilityElement(children: .combine)
        }
      }
    }
  }

  private var contrast: some View {
    GalleryCard("Contrast", detail: "Text and icon contrast on each sample background") {
      VStack(spacing: Spacing.small) {
        ForEach(SemanticPair.all) { pair in
          let ratio = pair.ratio(scheme: scheme)
          let passes = pair.passes(scheme: scheme)
          HStack(spacing: Spacing.small) {
            Text(pair.sample)
              .textRole(.label)
              .lineLimit(1)
              .minimumScaleFactor(0.8)
              .foregroundStyle(pair.ink.style)
              .frame(width: GalleryMetrics.contrastSample, height: HitTarget.minimum)
              .background(pair.fill.style, in: .rect(cornerRadius: Radius.control, style: .continuous))
            VStack(alignment: .leading, spacing: Spacing.scale[1]) {
              Text(pair.title).textRole(.label)
              Text(pair.floor.title).textRole(.caption).foregroundStyle(SemanticColor.supporting.scheme.style)
            }
            Spacer(minLength: 0)
            VStack(alignment: .trailing, spacing: Spacing.scale[2]) {
              Text(verbatim: ratio.formatted(.number.precision(.fractionLength(2))) + ":1")
                .textRole(.caption)
                .monospacedDigit()
              ArdiaBadge(passes ? "Pass" : "Fail", tone: passes ? .success : .destructive)
            }
          }
          .accessibilityElement(children: .combine)
        }
      }
    }
  }

  private var radii: some View {
    GalleryCard("Radii", detail: "Five corner tiers") {
      LazyVGrid(columns: [GridItem(.adaptive(minimum: GalleryMetrics.radiusSample), spacing: Spacing.small)], spacing: Spacing.small) {
        ForEach(CornerTier.allCases, id: \.self) { tier in
          VStack(spacing: Spacing.hairline) {
            RoundedRectangle(cornerRadius: tier.radius, style: .continuous)
              .fill(SemanticColor.rest.scheme.style)
              .overlay {
                RoundedRectangle(cornerRadius: tier.radius, style: .continuous)
                  .strokeBorder(SemanticColor.border.scheme.style, lineWidth: 1)
              }
              .frame(height: GalleryMetrics.radiusSample)
            Text(tier.title).textRole(.label)
            Text(verbatim: "\(Int(tier.radius)) pt").textRole(.caption).foregroundStyle(SemanticColor.supporting.scheme.style)
          }
          .accessibilityElement(children: .combine)
        }
      }
    }
  }

  private var spacing: some View {
    GalleryCard("Spacing", detail: "Named steps from the spacing scale") {
      VStack(alignment: .leading, spacing: Spacing.tight) {
        ForEach(Self.spacing, id: \.0) { name, value in
          HStack(spacing: Spacing.small) {
            Text(verbatim: name).textRole(.supporting).frame(width: GalleryMetrics.radiusSample, alignment: .leading)
            Capsule()
              .fill(SemanticColor.accent.scheme.style)
              .frame(width: value * 4, height: GalleryMetrics.spacingBarHeight)
            Text(verbatim: "\(Int(value))").textRole(.caption).monospacedDigit().foregroundStyle(SemanticColor.supporting.scheme.style)
          }
          .accessibilityElement(children: .combine)
        }
      }
    }
  }

  private var typography: some View {
    GalleryCard("Typography", detail: "Text roles scale with Dynamic Type") {
      VStack(alignment: .leading, spacing: Spacing.small) {
        ForEach(TextRole.allCases, id: \.self) { role in
          VStack(alignment: .leading, spacing: Spacing.scale[1]) {
            Text(role.title).textRole(role)
            Text(verbatim: "\(Int(role.referenceSize)) pt · \(role.weight.galleryName) · \(role.style)")
              .textRole(.caption)
              .foregroundStyle(SemanticColor.supporting.scheme.style)
          }
          .accessibilityElement(children: .combine)
        }
      }
    }
  }

  private var glassClarity: some View {
    let value = GlassClarity(clarity)
    return GalleryCard("Glass Clarity", detail: "Liquid Glass from Frosted to Clear") {
      GalleryStage(preset: preset) {
        VStack {
          Spacer(minLength: 0)
          GlassBarSample(preset: preset, clarity: value)
        }
      }
      HStack {
        Text("Clarity").textRole(.label)
        Spacer()
        Text(value.title()).textRole(.supporting).monospacedDigit().foregroundStyle(SemanticColor.supporting.scheme.style)
      }
      Slider(value: $clarity, in: 0...1, step: 0.01) { Text("Clarity") }
      HStack(spacing: Spacing.tight) {
        ForEach([GlassClarity.frosted, .standard, .clear], id: \.self) { option in
          Button(option.title()) { clarity = option.value }
            .buttonStyle(.ardia(option == value ? .primary : .secondary, fullWidth: true))
        }
      }
    }
  }

  static func describe(_ color: RGBA) -> String {
    guard color.alpha < 1 else { return color.rgb.hexString }
    return color.rgb.hexString + " " + color.alpha.formatted(.percent.precision(.fractionLength(0)))
  }
}
