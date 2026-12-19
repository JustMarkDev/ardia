import { Icon, LiquidGlass, TextInput } from "ardia/widgets";
import { parsePageInput } from "../keys.ts";
import { DIVIDER, ICON_ITEM, ITEM, ITEM_ACTIVE, ITEM_IDLE, PAPER, TOOLS, percent } from "../look.ts";
import { HIGHLIGHT_COLORS } from "../store.ts";
import type { DocumentStore } from "../store.ts";
import type { Paper, RowSetting, Tool } from "../types.ts";
import type { SetUi, Ui } from "../view-state.ts";

type Props = { doc: DocumentStore; ui: Ui; setUi: SetUi; onOriginal: () => void; onOpen: () => void };

const NARROW = 760;
const COMPACT_TOOLS: Tool[] = ["select", "highlight", "note", "ink"];

let hintTimer: ReturnType<typeof setTimeout> | null = null;

function scheduleHint(setUi: SetUi, label: string | null): void {
  if (hintTimer !== null) {
    clearTimeout(hintTimer);
    hintTimer = null;
  }
  if (!label) {
    setUi((current) => (current.hint ? { hint: null } : current));
    return;
  }
  hintTimer = setTimeout(() => {
    hintTimer = null;
    setUi({ hint: label });
  }, 420);
}

function IconButton(props: { id: string; icon: string; label: string; active?: boolean; color?: string; setUi: SetUi; onClick: () => void; children?: unknown }) {
  return (
    <div
      key={props.id}
      class={`${ICON_ITEM} relative ${props.active ? ITEM_ACTIVE : ITEM_IDLE}`}
      onClick={() => {
        scheduleHint(props.setUi, null);
        props.onClick();
      }}
      onHover={(event: { hovered: boolean }) => scheduleHint(props.setUi, event.hovered ? props.label : null)}
    >
      <Icon name={props.icon} size={15} color={props.color ?? (props.active ? "accent" : "foreground")} />
      {props.children ?? null}
    </div>
  );
}

function Counter(props: Props) {
  const { doc, ui, setUi } = props;
  const count = doc.sizes.length;
  if (ui.jump) {
    return (
      <div class="flex flex-row items-center h-8 w-[72px] px-2 rounded-full bg-surface border border-border">
        <TextInput
          value={ui.jumpText}
          placeholder={`${doc.page + 1}`}
          onChange={(value: string) => setUi({ jumpText: value })}
          onSubmit={(value: string) => {
            const page = parsePageInput(value, count);
            if (page !== null) doc.goToPage(page);
            setUi({ jump: false, jumpText: "" });
          }}
        />
      </div>
    );
  }
  return (
    <div
      class={`${ITEM} px-3 ${ITEM_IDLE}`}
      onClick={() => {
        scheduleHint(setUi, null);
        setUi({ jump: true, jumpText: "", menu: false, colors: false });
      }}
      onHover={(event: { hovered: boolean }) => scheduleHint(setUi, event.hovered ? "Go to page" : null)}
    >
      <div class="text-sm text-foreground whitespace-nowrap">{count ? `${doc.page + 1} / ${count}` : "–"}</div>
    </div>
  );
}

function ZoomPill(props: Props) {
  const { doc, setUi } = props;
  const zoom = doc.sizes.length ? doc.layout().zoom : doc.zoom;
  const label = doc.zoomMode === "fitWidth" ? "Width" : doc.zoomMode === "fitPage" ? "Page" : percent(zoom);
  return (
    <div class="flex flex-row items-center h-8 rounded-full">
      <IconButton id="zoom-out" icon="minus" label="Zoom out  ⌘−" setUi={setUi} onClick={() => doc.zoomStep(-1)} />
      <div
        class={`${ITEM} w-[52px] ${ITEM_IDLE}`}
        onClick={() => {
          scheduleHint(setUi, null);
          doc.cycleZoom();
        }}
        onHover={(event: { hovered: boolean }) => scheduleHint(setUi, event.hovered ? "Fit width, fit page or 100%" : null)}
      >
        <div class="text-sm text-foreground whitespace-nowrap">{label}</div>
      </div>
      <IconButton id="zoom-in" icon="plus" label="Zoom in  ⌘=" setUi={setUi} onClick={() => doc.zoomStep(1)} />
    </div>
  );
}

function ToolPills(props: Props) {
  const { doc, ui, setUi } = props;
  const narrow = doc.viewport.width > 0 && doc.viewport.width < NARROW;
  const tools = narrow ? TOOLS.filter((entry) => COMPACT_TOOLS.includes(entry.tool)) : TOOLS;
  return (
    <div class="flex flex-row items-center gap-0.5">
      {tools.map((entry) => (
        <IconButton
          id={`tool-${entry.tool}`}
          icon={entry.icon}
          label={`${entry.label}  ${entry.key}`}
          active={doc.tool === entry.tool}
          setUi={setUi}
          onClick={() => {
            if (entry.tool === "highlight" && doc.tool === "highlight") {
              setUi({ colors: !ui.colors, menu: false });
              return;
            }
            doc.setTool(entry.tool);
            setUi({ colors: false, menu: false });
          }}
        >
          {entry.tool === "highlight" ? <div class={`absolute bottom-[5px] right-[6px] size-[6px] rounded-full bg-[${doc.color}]`} /> : null}
        </IconButton>
      ))}
    </div>
  );
}

function ModeSwitch(props: Props) {
  const { doc } = props;
  const item = (mode: "page" | "read", label: string) => (
    <div
      key={`mode-${mode}`}
      class={`flex flex-row items-center justify-center h-7 px-3 rounded-full cursor-pointer ${doc.mode === mode ? "bg-surface-hover" : ""}`}
      onClick={() => void doc.setMode(mode)}
    >
      <div class={doc.mode === mode ? "text-xs text-foreground font-medium" : "text-xs text-muted"}>{label}</div>
    </div>
  );
  return (
    <div class="flex flex-row items-center h-8 p-0.5 rounded-full border border-border">
      {item("page", "Page")}
      {item("read", "Read")}
    </div>
  );
}

function ReadControls(props: Props) {
  const { doc, setUi } = props;
  const papers: Paper[] = ["light", "sepia", "dark"];
  return (
    <div class="flex flex-row items-center gap-1">
      {papers.map((paper) => (
        <div
          key={`read-${paper}`}
          class={`${ITEM} px-3 gap-1.5 ${doc.readPaper === paper ? ITEM_ACTIVE : ITEM_IDLE}`}
          onClick={() => doc.setReadPaper(paper)}
        >
          <div class={`size-3 rounded-full border border-border bg-[${PAPER[paper].page}]`} />
          <div class={doc.readPaper === paper ? "text-xs text-accent font-medium" : "text-xs text-foreground"}>{PAPER[paper].label}</div>
        </div>
      ))}
      <div class={DIVIDER} />
      <IconButton id="read-smaller" icon="textformat.size.smaller" label="Smaller text" setUi={setUi} onClick={() => doc.stepReadSize(-1)} />
      <div class="text-xs text-muted w-6 text-center">{`${doc.readSize}`}</div>
      <IconButton id="read-larger" icon="textformat.size.larger" label="Larger text" setUi={setUi} onClick={() => doc.stepReadSize(1)} />
    </div>
  );
}

function ColorPopover(props: Props) {
  const { doc, setUi } = props;
  return (
    <div class="relative rounded-full overflow-hidden border border-border shadow-lg">
      <LiquidGlass radius={20} />
      <div class="relative flex flex-row items-center gap-1.5 p-1.5">
        {HIGHLIGHT_COLORS.map((color) => (
          <div
            key={`swatch-${color}`}
            class={`flex items-center justify-center size-7 rounded-full cursor-pointer ${doc.color === color ? "border-2 border-accent" : "border-2 border-transparent hover:border-border"}`}
            onClick={() => {
              doc.setColor(color);
              setUi({ colors: false });
            }}
          >
            <div class={`size-5 rounded-full bg-[${color}]`} />
          </div>
        ))}
      </div>
    </div>
  );
}

function MenuRow(props: { id: string; icon: string; label: string; checked?: boolean; danger?: boolean; onClick: () => void }) {
  return (
    <div key={props.id} class="flex flex-row items-center gap-2.5 h-8 px-2.5 rounded-lg cursor-pointer hover:bg-surface-hover" onClick={() => props.onClick()}>
      <Icon name={props.icon} size={14} color={props.danger ? "danger" : "muted"} />
      <div class={`flex-1 min-w-0 truncate text-sm ${props.danger ? "text-danger" : "text-foreground"}`}>{props.label}</div>
      {props.checked ? <Icon name="checkmark" size={12} color="accent" /> : null}
    </div>
  );
}

function Menu(props: Props) {
  const { doc, setUi } = props;
  const close = (run: () => void) => () => {
    setUi({ menu: false });
    run();
  };
  const rows: RowSetting[] = ["auto", 1, 2, 4, 8];
  const rowLabel = (row: RowSetting) => (row === "auto" ? "Auto" : row === 1 ? "Single page" : row === 2 ? "Two pages" : `${row} per row`);
  const papers: Paper[] = ["light", "sepia", "dark"];
  return (
    <div class="relative w-[248px] rounded-xl overflow-hidden border border-border shadow-lg">
      <LiquidGlass radius={12} />
      <div class="relative flex flex-col p-1.5 gap-0.5">
        <MenuRow id="menu-open" icon="folder" label="Open PDF…" onClick={close(props.onOpen)} />
        <MenuRow id="menu-save-as" icon="square.and.arrow.down.on.square" label="Save a copy…" onClick={close(() => void doc.save(true))} />
        <MenuRow id="menu-print" icon="printer" label="Print…" onClick={close(() => void doc.print())} />
        <MenuRow id="menu-export" icon="doc.richtext" label="Export as Markdown…" onClick={close(() => void doc.exportMarkdown())} />
        <MenuRow id="menu-ocr" icon="text.viewfinder" label="Recognize text on this page" onClick={close(() => void doc.runOcr(doc.page))} />
        <div class="h-px bg-border my-1 mx-2" />
        <div class="px-2.5 pt-1 pb-0.5 text-xs text-muted">Pages per row</div>
        {rows.map((row) => (
          <MenuRow key={`row-${row}`} id={`menu-row-${row}`} icon={row === "auto" ? "square.grid.2x2" : row === 1 ? "rectangle.portrait" : "rectangle.split.2x1"} label={rowLabel(row)} checked={doc.perRow === row} onClick={close(() => doc.setPerRow(row))} />
        ))}
        <MenuRow id="menu-cover" icon="book.closed" label="Show cover alone" checked={doc.cover} onClick={close(() => doc.toggleCover())} />
        <MenuRow id="menu-r2l" icon="arrow.left" label="Right to left" checked={doc.r2l} onClick={close(() => doc.toggleR2l())} />
        <div class="h-px bg-border my-1 mx-2" />
        <div class="px-2.5 pt-1 pb-0.5 text-xs text-muted">Paper</div>
        {papers.map((paper) => (
          <MenuRow key={`paper-${paper}`} id={`menu-paper-${paper}`} icon="circle.lefthalf.filled" label={PAPER[paper].label} checked={doc.paper === paper} onClick={close(() => doc.setPaper(paper))} />
        ))}
        <div class="h-px bg-border my-1 mx-2" />
        <MenuRow id="menu-original" icon="arrow.uturn.backward" label="Use the original PDF viewer" onClick={close(props.onOriginal)} />
      </div>
    </div>
  );
}

export function Toolbar(props: Props) {
  const { doc, ui, setUi } = props;
  const reading = doc.mode === "read";
  return (
    <div class="absolute top-3 left-0 right-0 flex flex-row justify-center px-4">
      <div class="relative flex flex-col items-center">
        <div class="relative h-10 rounded-full overflow-hidden border border-border shadow-md">
          <LiquidGlass radius={20} />
          <div class="relative flex flex-row items-center h-full p-1 gap-0.5">
            <IconButton id="sidebar" icon="sidebar.left" label="Sidebar  ⌥⌘S" active={doc.sidebarOpen} setUi={setUi} onClick={() => doc.toggleSidebar()} />
            <Counter {...props} />
            {reading ? null : <ZoomPill {...props} />}
            <div class={DIVIDER} />
            {reading ? <ReadControls {...props} /> : <ToolPills {...props} />}
            <div class={DIVIDER} />
            <ModeSwitch {...props} />
            <IconButton id="find" icon="magnifyingglass" label="Find  ⌘F" active={doc.find.open} setUi={setUi} onClick={() => (doc.find.open ? doc.closeFind() : doc.openFind())} />
            <IconButton id="save" icon="square.and.arrow.down" label={doc.dirty ? "Save changes  ⌘S" : "Save  ⌘S"} setUi={setUi} onClick={() => void doc.save(false)}>
              {doc.dirty ? <div class="absolute top-[6px] right-[6px] size-[6px] rounded-full bg-accent" /> : null}
            </IconButton>
            <IconButton id="menu" icon="ellipsis" label="More" active={ui.menu} setUi={setUi} onClick={() => setUi({ menu: !ui.menu, colors: false })} />
          </div>
        </div>
        {ui.colors && !reading ? (
          <div class="absolute top-[48px] left-0 right-0 flex flex-row justify-center">
            <ColorPopover {...props} />
          </div>
        ) : null}
        {ui.menu ? (
          <div class="absolute top-[48px] right-0">
            <Menu {...props} />
          </div>
        ) : null}
        {ui.hint && !ui.menu && !ui.colors ? (
          <div class="absolute top-[46px] left-0 right-0 flex flex-row justify-center">
            <div class="px-2 py-1 rounded-md bg-foreground text-background text-xs whitespace-nowrap shadow-sm">{ui.hint}</div>
          </div>
        ) : null}
      </div>
    </div>
  );
}
