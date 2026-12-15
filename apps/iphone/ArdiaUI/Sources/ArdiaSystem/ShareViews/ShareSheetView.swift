#if os(iOS)
  import ArdiaDesign
  import SwiftUI

  public struct ShareSheetView: View {
    @Bindable var model: ShareSheetModel
    let icon: Image?

    public init(model: ShareSheetModel, icon: Image? = nil) {
      self.model = model
      self.icon = icon
    }

    public var body: some View {
      NavigationStack {
        content
          .navigationTitle(titleText)
          .navigationBarTitleDisplayMode(.inline)
          .modifier(ShareMacMenu(macs: model.macs, selection: $model.macId))
          .toolbar {
            ToolbarItem(placement: .cancellationAction) {
              Button(role: .close, action: model.cancel)
            }
          }
      }
      .sensoryFeedback(.success, trigger: model.completions)
      .sensoryFeedback(.error, trigger: model.failures)
    }

    private var titleText: Text {
      switch model.title {
      case .app: Text("Ardia")
      case .anyMac: Text("Send to Mac")
      case .mac(let name): Text("Send to \(name)")
      }
    }

    @ViewBuilder
    private var content: some View {
      switch model.phase {
      case .loading:
        ProgressView()
          .frame(maxWidth: .infinity, maxHeight: .infinity)
      case .ready:
        if model.isSearchable {
          list.searchable(text: $model.query, placement: .navigationBarDrawer(displayMode: .always), prompt: Text("Spaces"))
        } else {
          list
        }
      }
    }

    private var list: some View {
      List {
        switch model.item.content {
        case .page:
          Section {
            SharePageHeader(item: model.item, icon: icon)
              .listRowInsets(EdgeInsets())
          }
          if let note = model.saveNote { Section { ShareNoteRow(note: note) } }
          if let status = model.status { Section { ShareNoteRow(note: ShareNote(status)) } }
          macSection
          phoneSection
        case .links(let links):
          Section {
            ForEach(links, id: \.self) { link in
              Button {
                model.choose(link)
              } label: {
                ShareLinkRow(link: link)
              }
            }
          } header: {
            Text("Choose a Link")
          }
        case .refused:
          Section { ShareNoteRow(note: .refused) }
        case .nothing:
          Section { ShareNoteRow(note: .unsupported) }
        }
      }
      .listStyle(.insetGrouped)
      .listSectionSpacing(Spacing.page)
      .contentMargins(.top, Spacing.tight, for: .scrollContent)
      .allowsHitTesting(!model.isFinished)
      .animation(Motion.handoff.animation, value: model.done)
    }

    @ViewBuilder
    private var macSection: some View {
      if let mac = model.mac {
        Section {
          if model.spaces.isEmpty {
            Button {
              model.send(to: nil)
            } label: {
              ShareTargetRow(title: Text(verbatim: mac.name), done: model.done == .mac(mac.id)) {
                Image(systemName: mac.symbol)
              }
            }
          } else {
            ForEach(model.visibleSpaces) { space in
              Button {
                model.send(to: space)
              } label: {
                ShareTargetRow(title: Text(verbatim: space.name), done: model.done == .space(space.id)) {
                  ShareSpaceMark(space: space)
                }
              }
              .accessibilityHint(Text("Sends to \(mac.name)"))
            }
          }
        }
      }
    }

    private var phoneSection: some View {
      Section {
        if model.phoneSpaces.count > 1 {
          Menu {
            ForEach(model.phoneSpaces) { space in
              Button(space.name) { model.addToPhone(space) }
            }
          } label: {
            ShareTargetRow(title: Text("Add to iPhone"), done: model.done == .phone) { Image(systemName: "iphone") }
          }
        } else {
          Button {
            model.addToPhone(model.phoneSpaces.first)
          } label: {
            ShareTargetRow(title: Text("Add to iPhone"), done: model.done == .phone) { Image(systemName: "iphone") }
          }
        }
        Button {
          Task { await model.openInArdia() }
        } label: {
          ShareTargetRow(title: Text("Open in Ardia"), done: model.done == .open && model.opensLater) {
            Image(systemName: "arrow.up.forward.app")
          }
        }
      } footer: {
        if model.opensLater { Text("Opens when you open Ardia.") }
      }
    }
  }
#endif
