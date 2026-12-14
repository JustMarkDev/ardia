import ArdiaDesign

nonisolated enum OnboardingInk {
  static let welcome = SchemeColor(light: RGBA(hex: 0xFFFFFF), dark: RGBA(hex: 0x000000))
  static let steps = SchemeColor(light: RGBA(hex: 0xF2F2F7), dark: RGBA(hex: 0x000000))
  static let subtitle = SchemeColor(light: RGBA(red: 60, green: 60, blue: 67, alpha: 0.88), dark: RGBA(red: 235, green: 235, blue: 245, alpha: 0.8))
  static let groupFill = SchemeColor(light: RGBA(hex: 0xFFFFFF), dark: RGBA(hex: 0x1C1C1E))
  static let cardShadow = SchemeColor(light: RGBA(.black, alpha: 0.11), dark: RGBA(.black, alpha: 0.4))
  static let floatingShadow = SchemeColor(light: RGBA(.black, alpha: 0.1), dark: RGBA(.black, alpha: 0.3))
  static let appIconFill = ColorRoles.appIconFill
  static let welcomeIconShadow = RGBA(.black, alpha: 0.18)
  static let appIconShadow = RGBA(.black, alpha: 0.12)

  static func background(for step: OnboardingStep) -> SchemeColor {
    step == .welcome ? welcome : steps
  }
}
