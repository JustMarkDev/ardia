import CoreGraphics

nonisolated enum OnboardingLayout {
  static let heroTile: CGFloat = 104
  static let heroGlyph: CGFloat = 50
  static let heroRadius: CGFloat = 28
  static let heroGap: CGFloat = 24
  static let welcomeIconBottom: CGFloat = 24
  static let welcomeActionsTop: CGFloat = 24
  static let illustrationInset: CGFloat = 16
  static let wordsTop: CGFloat = 20
  static let wordsInset: CGFloat = 32
  static let wordsGap: CGFloat = 12
  static let actionsTop: CGFloat = 24
  static let actionsInset: CGFloat = 24
  static let actionsBottom: CGFloat = 12
  static let actionsGap: CGFloat = 8
  static let rowHeight: CGFloat = 56
  static let rowInset: CGFloat = 16
  static let cardInset: CGFloat = 4
  static let cardRadius: CGFloat = 16
  static let sketchScale: CGFloat = 1.22
  static let minPage: CGFloat = 560
  static let scrollsAboveFontScale: CGFloat = 1.35
  static let primaryHeight: CGFloat = 63.33
  static let primaryRadius: CGFloat = 16
  static let secondaryHeight: CGFloat = 50
  static let welcomeIcon: CGFloat = 104
  static let welcomeIconFrame: CGFloat = 5
  static let appIconCorner: CGFloat = 0.225
  static let sharingGap: CGFloat = 8
  static let browserPanelRadius: CGFloat = 38
  static let browserPanelTop: CGFloat = 16
  static let browserPanelBottom: CGFloat = 12
  static let browserColumnGap: CGFloat = 24
  static let browserColumnInset: CGFloat = 20
  static let browserColumnTop: CGFloat = 16
  static let browserWordsGap: CGFloat = 8
  static let browserStepHeight: CGFloat = 52
  static let browserStepGap: CGFloat = 12
  static let browserDividerInset: CGFloat = 56
  static let browserStepTile: CGFloat = 29
  static let browserStepTileRadius: CGFloat = 7
  static let browserListsStepsAtFontScale: CGFloat = 1.5
  static let artInset: CGFloat = 32

  static func scrolls(fontScale: CGFloat) -> Bool {
    fontScale > scrollsAboveFontScale
  }

  static func appIconRadius(side: CGFloat) -> CGFloat {
    side * appIconCorner
  }
}
