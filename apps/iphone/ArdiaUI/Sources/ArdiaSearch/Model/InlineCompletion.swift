nonisolated enum InlineCompletion {
  static func carry(_ completion: String, from old: String, to new: String, isDeletion: Bool) -> String {
    guard !isDeletion, !completion.isEmpty, new.count > old.count, new.hasPrefix(old) else { return "" }
    let added = new.dropFirst(old.count)
    guard added.count < completion.count,
      completion.prefix(added.count).lowercased() == added.lowercased()
    else { return "" }
    return String(completion.dropFirst(added.count))
  }

  static func spoken(typed: String, completion: String) -> String {
    completion.isEmpty ? typed : "\(typed), suggested: \(typed + completion)"
  }
}
