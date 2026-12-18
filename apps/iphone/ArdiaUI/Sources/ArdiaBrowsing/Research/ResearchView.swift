#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI
import UIKit

struct ResearchView: View {
  let session: ResearchSession
  let actions: ResearchActions

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var copiedAnswer = 0
  @State private var showsCopied = false
  @State private var showsSettings = false
  private var talk: TalkToMe { .shared }
  private var chatGPT: ChatGPTAccount { BrowseForMe.shared.chatGPT }

  var body: some View {
    NavigationStack {
      ScrollView {
        VStack(alignment: .leading, spacing: Spacing.large) {
          Text(session.query)
            .textRole(.display).fontWeight(.bold)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityAddTraits(.isHeader)
          if !session.isFinished {
            status
          }
          if !chips.isEmpty {
            sourcesStrip
          }
          content
        }
        .padding(.horizontal, Spacing.medium)
        .padding(.top, Spacing.tight)
        .padding(.bottom, Spacing.section)
        .frame(maxWidth: 680, alignment: .leading)
        .frame(maxWidth: .infinity)
      }
      .scrollBounceBehavior(.basedOnSize)
      .safeAreaInset(edge: .bottom) {
        if talk.offersListening(session), talk.isListening(to: session) {
          listenBar
            .padding(.horizontal, Spacing.medium)
            .padding(.bottom, Spacing.tight)
            .frame(maxWidth: 680)
            .transition(.move(edge: .bottom).combined(with: .opacity))
        }
      }
      .animation(reduceMotion ? nil : Motion.layout.animation, value: session.phase)
      .background(ColorRoles.canvasSurface.color)
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .topBarLeading) { moreMenu }
        ToolbarItem(placement: .confirmationAction) {
          Button(String(localized: "Done"), role: .close) { actions.done() }
        }
      }
      .navigationDestination(isPresented: $showsSettings) {
        BrowseForMeSettingsView(openLink: actions.openLink)
      }
    }
    .overlay(alignment: .bottom) { copiedToast }
    .task(id: copiedAnswer) {
      guard copiedAnswer > 0 else { return }
      withAnimation(reduceMotion ? nil : Motion.layout.animation) { showsCopied = true }
      try? await Task.sleep(for: .seconds(1.5))
      withAnimation(reduceMotion ? nil : Motion.layout.animation) { showsCopied = false }
    }
    .overlay { simulatedScreenOff }
    .onAppear { talk.watch(session) }
    .onChange(of: session.answer) { talk.watch(session) }
    .onChange(of: session.phase) { talk.watch(session) }
    .onChange(of: talk.isReady) { talk.watch(session) }
    .onChange(of: talk.isOn) { talk.watch(session) }
  }

  private var listenBar: some View {
    let listening = talk.listening
    let playsAloud = listening.isPlaying && listening.output == .speaker
    return HStack(spacing: Spacing.small) {
      Image(systemName: listening.output == .earpiece ? "ear.fill" : "ear")
        .textRole(.title).fontWeight(.regular)
        .symbolEffect(.variableColor.iterative, isActive: listening.isPlaying && listening.output == .earpiece && !reduceMotion)
        .frame(width: 28)
        .accessibilityHidden(true)
      Text(listenText(listening))
        .textRole(.supporting).fontWeight(.medium)
        .lineLimit(2)
        .frame(maxWidth: .infinity, alignment: .leading)
      Button {
        talk.toggleSpeaker(session)
      } label: {
        Group {
          if talk.isPreparing, listening.isPlaying {
            ProgressView()
          } else {
            Image(systemName: playsAloud ? "pause.fill" : "speaker.wave.2.fill")
              .textRole(.label)
              .contentTransition(.symbolEffect(.replace))
          }
        }
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
        .contentShape(.circle)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel(playsAloud ? Text("Pause") : Text("Play Out Loud"))
    }
    .padding(.leading, Spacing.page)
    .padding(.trailing, Spacing.hairline)
    .padding(.vertical, Spacing.hairline)
    .background(alignment: .bottomLeading) {
      GeometryReader { proxy in
        RoundedRectangle(cornerRadius: Radius.panel, style: .continuous)
          .fill(.tint.opacity(0.18))
          .frame(width: proxy.size.width * talk.spokenFraction)
          .animation(reduceMotion ? nil : .linear(duration: 0.25), value: talk.spokenFraction)
      }
      .clipShape(.rect(cornerRadius: Radius.panel, style: .continuous))
    }
    .clarityGlass(.regular, in: .rect(cornerRadius: Radius.panel, style: .continuous))
    .accessibilityElement(children: .contain)
  }

  private func listenText(_ listening: EarListening) -> String {
    switch listening.state {
    case .waiting: String(localized: "Hold your iPhone to your ear to listen")
    case .playing(.earpiece): String(localized: "Reading at your ear")
    case .playing(.speaker): String(localized: "Reading out loud")
    case .paused(.earpiece): String(localized: "Paused. Hold it to your ear to keep listening")
    case .paused(.speaker): String(localized: "Paused")
    case .finished: String(localized: "Hold it to your ear to hear it again")
    }
  }

  @ViewBuilder
  private var simulatedScreenOff: some View {
    #if targetEnvironment(simulator)
    if talk.isNear, talk.isListening(to: session) {
      Color.black
        .ignoresSafeArea()
        .overlay(alignment: .bottom) {
          Text(verbatim: "Proximity: near")
            .font(TextRole.tiny.font.monospaced())
            .foregroundStyle(.white.opacity(0.75))
            .padding(.bottom, Spacing.section)
        }
        .allowsHitTesting(false)
    }
    #endif
  }

  private var hasAnswer: Bool {
    session.phase == .done && !session.answer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
  }

  private var moreMenu: some View {
    Menu {
      Button(String(localized: "Search the Web"), systemImage: "magnifyingglass") { actions.searchWeb(session.query) }
      if hasAnswer {
        Button(String(localized: "Copy Answer"), systemImage: "doc.on.doc") {
          UIPasteboard.general.string = ResearchAnswer.spoken(session.answer)
          copiedAnswer += 1
        }
      }
      if session.isFinished {
        Button(String(localized: "Browse Again"), systemImage: "arrow.clockwise") { session.retry() }
      }
      Divider()
      Button(String(localized: "Browse for Me Settings"), systemImage: "gearshape") { showsSettings = true }
    } label: {
      Label(String(localized: "More"), systemImage: "ellipsis")
    }
  }

  private var status: some View {
    HStack(spacing: Spacing.small) {
      ProgressView()
      Text(statusText)
        .textRole(.supporting).fontWeight(.medium)
        .monospacedDigit()
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .contentTransition(.numericText())
      Spacer(minLength: 0)
      if session.phase == .writing {
        Button(String(localized: "Stop")) { session.stopEarly() }
          .buttonStyle(.ardia(.secondary))
      }
    }
    .accessibilityElement(children: .contain)
  }

  private var statusText: String {
    switch session.phase {
    case .searching: String(localized: "Searching the web")
    case .reading(let done, let total): String(localized: "Reading \(min(done + 1, total)) of \(total) pages")
    case .writing: String(localized: "Writing your answer")
    case .done, .needsChatGPT, .failed: ""
    }
  }

  private struct Chip: Identifiable {
    var id: String
    var number: Int?
    var url: URL
    var site: String
    var title: String
  }

  private var chips: [Chip] {
    if !session.sources.isEmpty {
      return session.sources.map { Chip(id: $0.url.absoluteString, number: $0.id, url: $0.url, site: $0.siteName, title: $0.title) }
    }
    return session.links.filter { ResearchAddressPolicy.allows($0.url) }.prefix(ResearchSearch.resultLimit).map { link in
      Chip(id: link.url.absoluteString, number: nil, url: link.url, site: link.url.host()?.replacingOccurrences(of: "www.", with: "") ?? "", title: link.title)
    }
  }

  private var sourcesStrip: some View {
    ScrollView(.horizontal) {
      HStack(spacing: Spacing.tight) {
        ForEach(chips) { chip in
          Button {
            actions.openSource(chip.url)
          } label: {
            chipLabel(chip)
          }
          .buttonStyle(.ardiaRow)
          .accessibilityLabel(Text(verbatim: "\(chip.site), \(chip.title)"))
        }
      }
      .scrollTargetLayout()
    }
    .scrollIndicators(.hidden)
    .scrollClipDisabled()
    .opacity(session.sources.isEmpty ? 0.6 : 1)
  }

  private func chipLabel(_ chip: Chip) -> some View {
    VStack(alignment: .leading, spacing: Spacing.hairline) {
      HStack(spacing: 6) {
        Favicon(image: nil, pageURL: chip.url.absoluteString, size: FaviconSize.pill + 3)
        Text(chip.site)
          .textRole(.tiny).fontWeight(.semibold)
          .lineLimit(1)
        Spacer(minLength: 0)
        if let number = chip.number {
          Text(verbatim: "\(number)")
            .textRole(.badge).fontWeight(.bold).monospacedDigit()
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        }
      }
      Text(chip.title)
        .textRole(.caption)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .lineLimit(2, reservesSpace: true)
        .multilineTextAlignment(.leading)
    }
    .padding(Spacing.small)
    .frame(width: 176, alignment: .leading)
    .background(SemanticColor.rest.color, in: .rect(cornerRadius: Radius.card, style: .continuous))
  }

  @ViewBuilder
  private var content: some View {
    switch session.phase {
    case .failed(let message):
      VStack(alignment: .leading, spacing: Spacing.small) {
        Text(message)
          .textRole(.body)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
        HStack(spacing: Spacing.tight) {
          Button(String(localized: "Try Again")) { session.retry() }
            .buttonStyle(.ardia(.primary))
          Button(String(localized: "Search the Web")) { actions.searchWeb(session.query) }
            .buttonStyle(.ardia(.secondary))
        }
      }
    case .needsChatGPT(let note):
      needsChatGPT(note: note)
    default:
      VStack(alignment: .leading, spacing: Spacing.small) {
        VStack(alignment: .leading, spacing: Spacing.small) {
          ForEach(Array(ResearchAnswer.blocks(session.answer).enumerated()), id: \.offset) { _, block in
            blockView(block)
          }
        }
        .textSelection(.enabled)
        .environment(\.openURL, OpenURLAction { url in
          guard url.scheme == ResearchCitation.scheme else { return .systemAction }
          guard let number = url.host().flatMap({ Int($0) }), let source = session.source(number) else { return .discarded }
          actions.openSource(source.url)
          return .handled
        })
        if session.phase == .done, let note = provenanceNote {
          HStack(alignment: .top, spacing: Spacing.tight) {
            Image(systemName: session.writer == .excerpts ? "text.quote" : "sparkles")
              .textRole(.caption)
              .foregroundStyle(SemanticColor.supporting.scheme.style)
              .accessibilityHidden(true)
            Text(note)
              .textRole(.caption)
              .foregroundStyle(SemanticColor.supporting.scheme.style)
          }
          .padding(.top, Spacing.small)
        }
        if session.phase == .done, session.writer == .excerpts, !chatGPT.isConnected {
          VStack(alignment: .leading, spacing: Spacing.tight) {
            ContinueWithChatGPTButton { session.rewrite() }
            Text(chatGPT.problem ?? String(localized: "For a written answer, continue with ChatGPT Plus or Pro. Your search and the text of the pages go straight from this iPhone to OpenAI."))
              .textRole(.caption)
              .foregroundStyle(chatGPT.problem == nil ? SemanticColor.supporting.color : SemanticColor.destructive.color)
          }
          .padding(.top, Spacing.small)
        }
      }
    }
  }

  private var provenanceNote: String? {
    let prefix = session.stoppedEarly ? String(localized: "Stopped early. ") : ""
    switch session.writer {
    case .onDevice:
      if session.chatGPTFellBack {
        return prefix + String(localized: "ChatGPT couldn’t answer, so Apple Intelligence wrote this on your iPhone.")
      }
      return prefix + String(localized: "Written on this iPhone by Apple Intelligence.")
    case .chatGPT:
      return prefix + String(localized: "Written by ChatGPT on your plan from these pages.")
    case .excerpts:
      let quoted = String(localized: "Key lines quoted from these pages. Nothing was written by a model.")
      return [session.note, quoted].compactMap(\.self).joined(separator: " ")
    case nil:
      return session.stoppedEarly ? String(localized: "Stopped early.") : nil
    }
  }

  @ViewBuilder
  private func blockView(_ block: ResearchAnswer.Block) -> some View {
    switch block {
    case .heading(let text):
      Text(cited(text))
        .textRole(.title)
        .padding(.top, Spacing.tight)
        .accessibilityAddTraits(.isHeader)
    case .bullet(let text):
      HStack(alignment: .firstTextBaseline, spacing: Spacing.tight) {
        Text(verbatim: "•")
          .foregroundStyle(SemanticColor.supporting.scheme.style)
        Text(cited(text))
          .fixedSize(horizontal: false, vertical: true)
      }
      .textRole(.body)
    case .paragraph(let text):
      Text(cited(text))
        .textRole(.body)
        .fixedSize(horizontal: false, vertical: true)
    }
  }

  private func cited(_ text: String) -> AttributedString {
    ResearchCitation.attributed(text) { session.source($0) != nil }
  }

  private func needsChatGPT(note: String?) -> some View {
    let shownNote = chatGPT.problem.map { note?.replacingOccurrences(of: $0, with: "").trimmingCharacters(in: .whitespaces) } ?? note
    return VStack(alignment: .leading, spacing: Spacing.medium) {
      if let shownNote, !shownNote.isEmpty {
        Text(shownNote)
          .textRole(.body)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
      }
      Text("Continue with ChatGPT to use Browse for Me on this iPhone. It takes ChatGPT Plus or Pro.")
        .textRole(.body)
      VStack(alignment: .leading, spacing: Spacing.tight) {
        ContinueWithChatGPTButton { session.rewrite() }
        Text(chatGPT.problem ?? String(localized: "Your search and the text of the pages go straight from this iPhone to OpenAI, never through a server of ours."))
          .textRole(.caption)
          .foregroundStyle(chatGPT.problem == nil ? SemanticColor.supporting.color : SemanticColor.destructive.color)
      }
    }
  }

  @ViewBuilder
  private var copiedToast: some View {
    if showsCopied {
      Label(String(localized: "Copied Answer"), systemImage: "doc.on.doc")
        .textRole(.supporting).fontWeight(.semibold)
        .padding(.horizontal, Spacing.medium)
        .padding(.vertical, Spacing.small)
        .clarityGlass(.regular, in: .capsule)
        .padding(.bottom, Spacing.section * 3)
        .transition(.move(edge: .bottom).combined(with: .opacity))
        .accessibilityAddTraits(.updatesFrequently)
    }
  }
}

enum ResearchCitation {
  static let scheme = "ardia-cite"

  static func attributed(_ text: String, isLinked: (Int) -> Bool) -> AttributedString {
    var result = AttributedString()
    var cursor = text.startIndex
    let citationFont = TextRole.tiny.font.weight(.semibold).monospacedDigit()
    for run in ResearchAnswer.citationRuns(in: text) {
      result += AttributedString(String(text[cursor..<run.range.lowerBound]))
      var lead = AttributedString("\u{2009}")
      lead.font = citationFont
      lead.baselineOffset = 4
      result += lead
      for (index, number) in run.numbers.enumerated() {
        if index > 0 {
          var separator = AttributedString(",")
          separator.font = citationFont
          separator.foregroundColor = SemanticColor.supporting.color
          separator.baselineOffset = 4
          result += separator
        }
        var token = AttributedString(String(number))
        token.font = citationFont
        token.baselineOffset = 4
        if isLinked(number), let link = URL(string: "\(scheme)://\(number)") {
          token.foregroundColor = SemanticColor.accent.color
          token.link = link
        } else {
          token.foregroundColor = SemanticColor.supporting.color
        }
        result += token
      }
      cursor = run.range.upperBound
    }
    result += AttributedString(String(text[cursor...]))
    return result
  }
}
#endif
