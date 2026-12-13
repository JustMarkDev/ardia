nonisolated public enum AllSetTips {
  public static func tips(archive: ArchiveInterval) -> [String] {
    [
      "Tap + to search.",
      "Flick a tab up to close it.",
      "Swipe a page to go back.",
      archive.tip,
    ]
  }
}
