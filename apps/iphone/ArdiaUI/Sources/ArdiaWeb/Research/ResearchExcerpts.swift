import Foundation

nonisolated public enum ResearchExcerpts {
  public static let lineLimit = 5
  public static let lineLengths = 40...320

  public static func answer(query: String, sources: [ResearchSource]) -> String {
    let terms = ResearchDigest.terms(query)
    var lines: [String] = []
    var seen: Set<String> = []
    for source in sources where lines.count < lineLimit {
      guard let sentence = bestSentence(in: source.paragraphs, terms: terms) else { continue }
      guard seen.insert(String(sentence.lowercased().prefix(60))).inserted else { continue }
      lines.append("- \(sentence) [\(source.id)]")
    }
    return lines.joined(separator: "\n")
  }

  static func bestSentence(in paragraphs: [String], terms: Set<String>) -> String? {
    var best: (text: String, score: Int)?
    for (index, sentence) in ResearchDigest.sentences(in: paragraphs.prefix(60)).enumerated() {
      let text = sentence.trimmingCharacters(in: .whitespacesAndNewlines)
      guard lineLengths.contains(text.count), !text.contains("[") else { continue }
      let score = ResearchDigest.score(text, terms: terms) * 4 - index / 8
      if score > (best?.score ?? .min) { best = (text, score) }
    }
    return best?.text
  }
}
