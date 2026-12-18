#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import AuthenticationServices
import SwiftUI

struct ContinueWithChatGPTButton: View {
  var onConnected: () -> Void = {}

  @Environment(\.webAuthenticationSession) private var webAuthenticationSession

  var body: some View {
    let account = BrowseForMe.shared.chatGPT
    Button {
      Task {
        if await account.signIn(using: webAuthenticationSession) { onConnected() }
      }
    } label: {
      Text("Continue with ChatGPT")
    }
    .buttonStyle(.ardia(.primary, fullWidth: true))
    .loading(account.isSigningIn)
    .accessibilityHint(Text("Signs in with your ChatGPT account so Browse for Me can use your plan"))
  }
}

struct BrowseForMeSettingsView: View {
  let openLink: (URL) -> Void

  @State private var confirmsDisconnect = false

  private var account: ChatGPTAccount { BrowseForMe.shared.chatGPT }

  var body: some View {
    Form {
      Section {
        Label {
          Text(account.isConnected
            ? String(localized: "Answers come from your ChatGPT plan. When it can’t answer, Apple Intelligence writes them on this iPhone.")
            : String(localized: "Answers are written on this iPhone by Apple Intelligence. Without it, Browse for Me quotes key lines from the pages, or uses your ChatGPT Plus or Pro plan."))
            .textRole(.supporting)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        } icon: {
          Image(systemName: "sparkle.magnifyingglass")
            .foregroundStyle(SemanticColor.accent.scheme.style)
        }
      }

      if let label = account.accountLabel {
        Section {
          LabeledContent(String(localized: "ChatGPT"), value: label)
          if account.models.count > 1, let model = account.model {
            Picker(String(localized: "Model"), selection: Binding(get: { model }, set: { account.choose($0) })) {
              ForEach(account.models) { model in
                Text(model.displayName).tag(model)
              }
            }
            .tint(SemanticColor.supporting.color)
          } else if let model = account.model {
            LabeledContent(String(localized: "Model"), value: model.displayName)
          }
          if let model = account.model, !model.efforts.isEmpty {
            Picker(String(localized: "Thinking"), selection: Binding(get: { account.effort ?? "" }, set: { account.chooseEffort($0.isEmpty ? nil : $0) })) {
              Text(model.defaultEffort.map { String(localized: "Automatic (\(ChatGPTEffort.name($0)))") } ?? String(localized: "Automatic")).tag("")
              ForEach(model.efforts, id: \.self) { effort in
                Text(ChatGPTEffort.name(effort)).tag(effort)
              }
            }
            .tint(SemanticColor.supporting.color)
          }
          Button(String(localized: "Check Usage")) { openLink(ChatGPTAccount.usageURL) }
          Button(String(localized: "Disconnect ChatGPT"), role: .destructive) { confirmsDisconnect = true }
        } footer: {
          Text("Your search and the text of the pages it read go straight from this iPhone to OpenAI on your plan, never through a server of ours. Usage counts toward your ChatGPT limits.")
        }
      } else {
        Section {
          ContinueWithChatGPTButton()
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets())
        } footer: {
          VStack(alignment: .leading, spacing: Spacing.hairline) {
            if let problem = account.problem {
              Text(problem)
                .foregroundStyle(SemanticColor.destructive.scheme.style)
            }
            Text("Needs ChatGPT Plus or Pro. Your search and the text of the pages it read go straight from this iPhone to OpenAI, never through a server of ours.")
          }
          .padding(.top, Spacing.tight)
        }
      }

      if TalkToMe.shared.isSupported {
        TalkToMeSections()
      }
    }
    .navigationTitle(String(localized: "Browse for Me"))
    .navigationBarTitleDisplayMode(.inline)
    .onDisappear { account.clearProblem() }
    .confirmationDialog(String(localized: "Disconnect ChatGPT?"), isPresented: $confirmsDisconnect, titleVisibility: .visible) {
      Button(String(localized: "Disconnect"), role: .destructive) { Task { await account.disconnect() } }
    } message: {
      Text("Browse for Me goes back to answering with Apple Intelligence on this iPhone, where it’s available.")
    }
  }
}

struct TalkToMeSections: View {
  @State private var confirmsRemoval = false

  private var talk: TalkToMe { .shared }

  var body: some View {
    Section {
      Toggle(String(localized: "Talk to Me"), isOn: Binding(get: { talk.isOn }, set: { talk.isOn = $0 }))
        .accessibilityHint(Text("Reads Browse for Me answers aloud on this iPhone"))
      if talk.isOn {
        downloadRow
      }
    } footer: {
      Text(TalkToMeCopy.footer(isOn: talk.isOn, download: talk.download))
    }
    .onAppear { talk.refresh() }

    if talk.isOn, talk.isReady {
      Section {
        Picker(String(localized: "Speed"), selection: Binding(get: { talk.speed }, set: { talk.speed = $0 })) {
          ForEach(TalkToMe.speeds, id: \.self) { speed in
            Text(Self.speedLabel(speed)).tag(speed)
          }
        }
        .tint(SemanticColor.supporting.color)
      }

      Section {
        ForEach(TalkToMe.voices) { voice in
          voiceRow(voice)
        }
      } header: {
        Text("Voice")
      } footer: {
        Text("Tap a voice to hear it.")
      }

      Section {
        if case .ready(let bytes?) = talk.download {
          LabeledContent(String(localized: "Voice Download"), value: TalkToMeCopy.size(bytes))
        }
        Button(String(localized: "Remove Voice Download"), role: .destructive) { confirmsRemoval = true }
      }
      .confirmationDialog(String(localized: "Remove the Voice Download?"), isPresented: $confirmsRemoval, titleVisibility: .visible) {
        Button(String(localized: "Remove"), role: .destructive) { talk.removeDownload() }
      } message: {
        Text("Talk to Me turns off. You can download the voice again any time.")
      }
    }
  }

  @ViewBuilder
  private var downloadRow: some View {
    switch talk.download {
    case .checking:
      HStack(spacing: Spacing.small) {
        ProgressView()
        Text("Checking for the voice")
          .foregroundStyle(SemanticColor.supporting.scheme.style)
      }
      .accessibilityElement(children: .combine)
    case .absent(let bytes):
      Button(bytes.map { String(localized: "Download Voice (\(TalkToMeCopy.size($0)))") } ?? String(localized: "Download Voice")) {
        talk.startDownload()
      }
    case .downloading(let fraction):
      VStack(alignment: .leading, spacing: Spacing.tight) {
        HStack {
          Text("Downloading Voice")
          Spacer()
          Text(fraction, format: .percent.precision(.fractionLength(0)))
            .monospacedDigit()
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        }
        ProgressView(value: fraction)
      }
      .accessibilityElement(children: .combine)
      .accessibilityValue(Text(fraction, format: .percent.precision(.fractionLength(0))))
      Button(String(localized: "Cancel Download"), role: .cancel) { talk.cancelDownload() }
    case .failed(let problem):
      Text(problem)
        .foregroundStyle(SemanticColor.destructive.scheme.style)
        .fixedSize(horizontal: false, vertical: true)
      Button(String(localized: "Try Again")) { talk.startDownload() }
    case .ready:
      EmptyView()
    }
  }

  private func voiceRow(_ voice: TalkToMe.Voice) -> some View {
    let chosen = talk.voice == voice.id
    return Button {
      talk.sample(voice.id)
    } label: {
      HStack(spacing: Spacing.small) {
        VStack(alignment: .leading, spacing: 2) {
          Text(verbatim: voice.id)
            .foregroundStyle(SemanticColor.text.scheme.style)
          Text(voice.accent)
            .textRole(.caption)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        }
        Spacer()
        if talk.sampling == voice.id {
          Image(systemName: "speaker.wave.2.fill")
            .symbolEffect(.variableColor.iterative)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .accessibilityHidden(true)
        }
        if chosen {
          Image(systemName: "checkmark")
            .textRole(.label)
            .foregroundStyle(SemanticColor.accent.scheme.style)
            .accessibilityHidden(true)
        }
      }
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaRow)
    .accessibilityElement(children: .combine)
    .accessibilityAddTraits(chosen ? .isSelected : [])
    .accessibilityHint(Text("Chooses this voice and plays a sample"))
  }

  static func speedLabel(_ speed: Double) -> String {
    speed.formatted(.number.precision(.fractionLength(0...2))) + "×"
  }
}

enum ChatGPTEffort {
  static func name(_ effort: String) -> String {
    switch effort {
    case "none": String(localized: "None")
    case "minimal": String(localized: "Minimal")
    case "low": String(localized: "Low")
    case "medium": String(localized: "Medium")
    case "high": String(localized: "High")
    case "xhigh": String(localized: "Extra High")
    default: effort.capitalized
    }
  }
}
#endif
