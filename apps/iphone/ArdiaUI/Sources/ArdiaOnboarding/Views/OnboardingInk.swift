import ArdiaDesign

nonisolated enum OnboardingInk {
  static let welcome = ColorRoles.canvasSurface
  static let steps = ColorRoles.groupedCanvasSurface
  static let subtitle = SemanticColor.supporting.scheme
  static let groupFill = SemanticColor.panel.scheme
  static let cardShadow = SchemeColor(light: RGBA(.black, alpha: 0.11), dark: RGBA(.black, alpha: 0.4))
  static let floatingShadow = SchemeColor(light: RGBA(.black, alpha: 0.1), dark: RGBA(.black, alpha: 0.3))
  static let appIconFill = ColorRoles.appIconFill
  static let welcomeIconShadow = RGBA(.black, alpha: 0.18)
  static let appIconShadow = RGBA(.black, alpha: 0.12)

  static func background(for step: OnboardingStep) -> SchemeColor {
    step == .welcome ? welcome : steps
  }
}
