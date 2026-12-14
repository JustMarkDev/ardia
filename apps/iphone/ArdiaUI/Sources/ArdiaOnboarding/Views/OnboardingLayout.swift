import ArdiaDesign
import CoreGraphics

nonisolated enum OnboardingLayout {
  static let heroTile: CGFloat = 104
  static let heroGlyph: CGFloat = 50
  static let heroRadius: CGFloat = 28
  static let heroGap: CGFloat = Spacing.large
  static let welcomeIconBottom: CGFloat = Spacing.large
  static let welcomeActionsTop: CGFloat = Spacing.large
  static let illustrationInset: CGFloat = Spacing.page
  static let wordsTop: CGFloat = Spacing.medium
  static let wordsInset: CGFloat = Spacing.section
  static let wordsGap: CGFloat = Spacing.small
  static let actionsTop: CGFloat = Spacing.large
  static let actionsInset: CGFloat = Spacing.large
  static let actionsBottom: CGFloat = Spacing.small
  static let actionsGap: CGFloat = Spacing.tight
  static let rowHeight: CGFloat = 56
  static let rowInset: CGFloat = Spacing.page
  static let cardInset: CGFloat = Spacing.hairline
  static let cardRadius: CGFloat = Radius.card
  static let sketchScale: CGFloat = 1.22
  static let minPage: CGFloat = 560
  static let scrollsAboveFontScale: CGFloat = 1.35
  static let primaryHeight: CGFloat = 63.33
  static let primaryRadius: CGFloat = Radius.card
  static let secondaryHeight: CGFloat = 50
  static let welcomeIcon: CGFloat = 104
  static let welcomeIconFrame: CGFloat = 5
  static let appIconCorner: CGFloat = 0.225
  static let sharingGap: CGFloat = Spacing.tight
  static let browserPanelRadius: CGFloat = Radius.sheet
  static let browserPanelTop: CGFloat = Spacing.page
  static let browserPanelBottom: CGFloat = Spacing.small
  static let browserColumnGap: CGFloat = Spacing.large
  static let browserColumnInset: CGFloat = Spacing.medium
  static let browserColumnTop: CGFloat = Spacing.page
  static let browserWordsGap: CGFloat = Spacing.tight
  static let browserStepHeight: CGFloat = 52
  static let browserStepGap: CGFloat = Spacing.small
  static let browserDividerInset: CGFloat = 56
  static let browserStepTile: CGFloat = SettingsIconTile.side
  static let browserStepTileRadius: CGFloat = 7
  static let browserListsStepsAtFontScale: CGFloat = 1.5
  static let artInset: CGFloat = Spacing.section

  static func scrolls(fontScale: CGFloat) -> Bool {
    fontScale > scrollsAboveFontScale
  }

  static func appIconRadius(side: CGFloat) -> CGFloat {
    side * appIconCorner
  }
}
