#if os(iOS)
  import SwiftUI

  struct ShareMacMenu: ViewModifier {
    let macs: [SystemMac]
    @Binding var selection: String?

    func body(content: Content) -> some View {
      if macs.count > 1 {
        content.toolbarTitleMenu {
          Picker(selection: $selection) {
            ForEach(macs) { mac in
              Label(mac.name, systemImage: mac.symbol).tag(Optional(mac.id))
            }
          } label: {
            Text("Mac")
          }
        }
      } else {
        content
      }
    }
  }
#endif
