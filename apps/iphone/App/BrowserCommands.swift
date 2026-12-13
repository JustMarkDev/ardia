import ArdiaDeck
import SwiftUI

struct BrowserCommands: Commands {
  let keys: BrowserKeyCommands

  var body: some Commands {
    CommandGroup(replacing: .newItem) {
      button(.newTab)
      button(.newIncognitoTab)
      button(.openLocation)
      button(.closeTab)
    }
    CommandGroup(after: .textEditing) {
      button(.find)
    }
    CommandGroup(after: .toolbar) {
      button(.reload)
      button(.showAllTabs)
    }
    CommandMenu("History") {
      button(.back)
      button(.forward)
      button(.reopenClosedTab)
    }
    CommandGroup(after: .windowArrangement) {
      ForEach(BrowserKeyCommand.tabNumbers, id: \.self) { number in
        button(.showTab(number))
      }
    }
  }

  private func button(_ command: BrowserKeyCommand) -> some View {
    Button(command.title) { keys.perform(command) }
      .keyboardShortcut(command.key, modifiers: command.modifiers)
      .disabled(!keys.isEnabled(command))
  }
}
