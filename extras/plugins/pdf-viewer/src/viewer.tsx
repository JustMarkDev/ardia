import type { KeyPayload, ViewContext } from "ardia/ui";
import { active } from "ardia/tabs";
import { FindBar } from "./components/FindBar.tsx";
import { EmptyState, PasswordSheet, ProblemPill, SignatureDrawer, StatusPill } from "./components/Overlays.tsx";
import { DocumentStatus, PageCanvas } from "./components/PageCanvas.tsx";
import { ReadMode } from "./components/ReadMode.tsx";
import { Sidebar } from "./components/Sidebar.tsx";
import { Toolbar } from "./components/Toolbar.tsx";
import { isMac, openPicked, registry, watcher } from "./host.ts";
import { keyAction } from "./keys.ts";
import type { DocumentStore } from "./store.ts";
import { initialUi } from "./view-state.ts";
import type { SetUi, Ui } from "./view-state.ts";

type Props = { tabId?: string };

const MAX_WAITS = 40;

function handleKey(doc: DocumentStore, ui: Ui, setUi: SetUi, event: KeyPayload): void {
  const typing = doc.find.open || !!doc.draft || !!doc.fieldEdit || doc.status === "password" || !!doc.signatureSheet || ui.jump;
  const action = keyAction(event, { typing, mac: isMac() });
  if (!action) return;
  if (typeof action === "object") {
    doc.setTool(action.tool);
    return;
  }
  switch (action) {
    case "escape":
      if (ui.menu || ui.colors || ui.jump) setUi({ menu: false, colors: false, jump: false });
      else doc.escape();
      return;
    case "find":
      doc.openFind();
      return;
    case "findNext":
      doc.stepMatch(1);
      return;
    case "findPrevious":
      doc.stepMatch(-1);
      return;
    case "zoomIn":
      doc.zoomStep(1);
      return;
    case "zoomOut":
      doc.zoomStep(-1);
      return;
    case "fitWidth":
      doc.setZoomMode("fitWidth");
      return;
    case "fitPage":
      doc.setZoomMode("fitPage");
      return;
    case "save":
      void doc.save(false);
      return;
    case "saveAs":
      void doc.save(true);
      return;
    case "print":
      void doc.print();
      return;
    case "undo":
      void doc.undo();
      return;
    case "redo":
      void doc.redo();
      return;
    case "copy":
      void doc.copySelection(false);
      return;
    case "copyMarkdown":
      void doc.copySelection(true);
      return;
    case "selectAll":
      void doc.selectAll();
      return;
    case "nextPage":
      doc.stepPage(1);
      return;
    case "previousPage":
      doc.stepPage(-1);
      return;
    case "screenDown":
      doc.scrollScreen(1);
      return;
    case "screenUp":
      doc.scrollScreen(-1);
      return;
    case "firstPage":
      doc.goToPage(0);
      return;
    case "lastPage":
      doc.goToPage(doc.sizes.length - 1);
      return;
    case "toggleSidebar":
      doc.toggleSidebar();
      return;
    case "toggleReadMode":
      doc.toggleReadMode();
      return;
    default:
      return;
  }
}

export default function PdfViewer(props: Props, cx: ViewContext<Props>) {
  const docs = registry();
  const tabId = props && typeof props.tabId === "string" ? props.tabId : null;
  const doc = tabId ? docs.get(tabId) : null;
  const [, setVersion] = cx.useState<number>(0);
  const [ui, setUiState] = cx.useState<Ui>(() => initialUi());
  const bound = cx.useRef<DocumentStore | null>(null);
  const waits = cx.useRef<number>(0);
  const setUi: SetUi = (patch) => setUiState((current) => ({ ...current, ...(typeof patch === "function" ? patch(current) : patch) }));
  if (doc && bound.current !== doc) {
    bound.current = doc;
    doc.bind(`view:${cx.viewId}`, (version: number) => setVersion(version));
  }
  const onOpen = () => {
    void openPicked(tabId ?? active()?.id ?? null);
  };
  if (!tabId) return <EmptyState onOpen={onOpen} />;
  if (!doc) {
    if (waits.current < MAX_WAITS) {
      waits.current++;
      setTimeout(() => setVersion((version) => version + 1), 50);
    }
    return <div class="size-full bg-background" />;
  }
  const onOriginal = () => {
    void watcher().toggleOriginal(tabId);
  };
  const shown = doc.status === "ready" || (doc.status === "loading" && !!doc.info);
  return (
    <div class="relative flex flex-row size-full bg-background text-foreground overflow-hidden" onKeyDown={(event: KeyPayload) => handleKey(doc, ui, setUi, event)}>
      {shown && doc.sidebarOpen ? <Sidebar doc={doc} ui={ui} setUi={setUi} /> : null}
      <div class="relative flex-1 min-w-0 h-full">
        {shown ? doc.mode === "read" ? <ReadMode doc={doc} /> : <PageCanvas doc={doc} /> : <DocumentStatus doc={doc} onOriginal={onOriginal} />}
        {shown ? <Toolbar doc={doc} ui={ui} setUi={setUi} onOriginal={onOriginal} onOpen={onOpen} /> : null}
        {shown && doc.find.open ? <FindBar doc={doc} /> : null}
        <ProblemPill doc={doc} />
        <StatusPill doc={doc} />
      </div>
      <PasswordSheet doc={doc} ui={ui} setUi={setUi} />
      <SignatureDrawer doc={doc} registry={docs} ui={ui} setUi={setUi} now={() => Date.now()} />
    </div>
  );
}
