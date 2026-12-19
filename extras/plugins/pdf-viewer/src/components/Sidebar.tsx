import { Icon, ScrollView } from "ardia/widgets";
import { PAPER, PRIMARY, ROW, bytes, imageSrc, kindLabel, middleTruncate, pointsToSize, px } from "../look.ts";
import type { DocumentStore } from "../store.ts";
import type { Annot, OutlineItem, SidebarTab } from "../types.ts";
import type { SetUi, Ui } from "../view-state.ts";

type Props = { doc: DocumentStore; ui: Ui; setUi: SetUi };
type Viewport = { scrollTop: number; viewportHeight: number };

export const THUMB_WIDTH = 148;
const CARD_GAP = 30;

function Segmented(props: Props) {
  const { doc } = props;
  const tabs: Array<{ id: SidebarTab; label: string }> = [
    { id: "pages", label: "Pages" },
    { id: "outline", label: "Outline" },
    { id: "notes", label: "Notes" },
  ];
  if (doc.layers.length) tabs.push({ id: "layers", label: "Layers" });
  tabs.push({ id: "info", label: "Info" });
  return (
    <div class="flex flex-row items-center h-8 p-0.5 mx-2 mt-2 mb-1 rounded-lg bg-background border border-border shrink-0">
      {tabs.map((tab) => (
        <div
          key={`tab-${tab.id}`}
          class={`flex flex-1 flex-row items-center justify-center h-full rounded-md cursor-pointer ${doc.sidebarTab === tab.id ? "bg-surface-hover" : "hover:bg-surface"}`}
          onClick={() => doc.setSidebarTab(tab.id)}
        >
          <div class={doc.sidebarTab === tab.id ? "text-xs text-foreground font-medium" : "text-xs text-muted"}>{tab.label}</div>
        </div>
      ))}
    </div>
  );
}

function thumbHeights(doc: DocumentStore): number[] {
  return doc.sizes.map((size) => Math.round((THUMB_WIDTH * size.h) / Math.max(1, size.w)));
}

export function thumbRange(heights: number[], scrollTop: number, viewHeight: number): [number, number] {
  let y = 8;
  let first = -1;
  let last = heights.length;
  for (let i = 0; i < heights.length; i++) {
    const bottom = y + heights[i] + CARD_GAP;
    if (first < 0 && bottom >= scrollTop - 200) first = i;
    if (y > scrollTop + viewHeight + 200) {
      last = i;
      break;
    }
    y = bottom;
  }
  return [Math.max(0, first), last];
}

function PageActions(props: { doc: DocumentStore; page: number }) {
  const { doc, page } = props;
  const action = (id: string, icon: string, run: () => void, danger = false) => (
    <div key={id} class="flex flex-row items-center justify-center size-6 rounded-full cursor-pointer hover:bg-surface-hover" onClick={() => run()}>
      <Icon name={icon} size={12} color={danger ? "danger" : "foreground"} />
    </div>
  );
  return (
    <div class="absolute bottom-1.5 left-0 right-0 flex flex-row justify-center">
      <div class="flex flex-row items-center gap-0.5 p-0.5 rounded-full bg-elevated border border-border shadow-sm">
        {action("rotate-left", "rotate.left", () => void doc.rotatePages([page], -90))}
        {action("rotate-right", "rotate.right", () => void doc.rotatePages([page], 90))}
        {action("insert", "plus.rectangle.portrait", () => void doc.insertBlank(page))}
        {action("up", "arrow.up", () => void doc.movePage(page, -1))}
        {action("down", "arrow.down", () => void doc.movePage(page, 1))}
        {action("delete", "trash", () => void doc.deletePages([page]), true)}
      </div>
    </div>
  );
}

function Pages(props: Props) {
  const { doc, ui, setUi } = props;
  const heights = thumbHeights(doc);
  const [from, to] = thumbRange(heights, ui.thumbScroll, ui.thumbHeight);
  void doc.requestThumbs(from, to);
  const paper = PAPER[doc.paper];
  return (
    <ScrollView
      direction="vertical"
      class="flex-1 min-h-0"
      onViewport={(event: Viewport) => {
        if (Math.abs(event.scrollTop - ui.thumbScroll) > 40 || event.viewportHeight !== ui.thumbHeight) setUi({ thumbScroll: event.scrollTop, thumbHeight: event.viewportHeight });
      }}
    >
      <div class="flex flex-col items-center gap-2 pt-2 pb-6">
        {heights.map((height, page) => {
          const active = page === doc.page;
          const visible = page >= from && page < to;
          const thumb = visible ? doc.thumbs.get(page) : undefined;
          return (
            <div
              key={`thumb-${page}`}
              class="flex flex-col items-center gap-1 cursor-pointer"
              onClick={() => doc.goToPage(page)}
              onHover={(event: { hovered: boolean }) => setUi((current) => ({ hoveredThumb: event.hovered ? page : current.hoveredThumb === page ? null : current.hoveredThumb }))}
            >
              <div class={`relative w-[${px(THUMB_WIDTH + 8)}] h-[${px(height + 8)}] p-[2px] rounded-[7px] ${active ? "border-2 border-accent" : "border-2 border-transparent"}`}>
                <div class={`relative size-full rounded-[3px] overflow-hidden border border-border bg-[${paper.page}]`}>
                  {thumb && thumb.path ? <img src={imageSrc(thumb.path)} class="absolute left-0 top-0 size-full" /> : null}
                  {thumb && !thumb.path && thumb.solid ? <div class={`absolute inset-0 bg-[${thumb.solid}]`} /> : null}
                </div>
                {ui.hoveredThumb === page ? <PageActions doc={doc} page={page} /> : null}
              </div>
              <div class={active ? "text-xs text-accent font-medium" : "text-xs text-muted"}>{`${page + 1}`}</div>
            </div>
          );
        })}
      </div>
    </ScrollView>
  );
}

function OutlineRows(props: Props & { items: OutlineItem[]; depth: number }) {
  const { doc, ui, setUi, items, depth } = props;
  return (
    <div class="flex flex-col">
      {items.map((item) => {
        const open = ui.outlineOpen[item.id] ?? depth === 0;
        const current = item.page !== null && item.page === doc.page;
        return (
          <div key={item.id} class="flex flex-col">
            <div class={`${ROW} pl-[${px(depth * 12 + 4)}] ${current ? "bg-accent/15" : ""}`}>
              {item.children.length ? (
                <div class="flex items-center justify-center size-4 cursor-pointer" onClick={() => setUi({ outlineOpen: { ...ui.outlineOpen, [item.id]: !open } })}>
                  <Icon name={open ? "chevron.down" : "chevron.right"} size={10} color="muted" />
                </div>
              ) : (
                <div class="size-4" />
              )}
              <div
                class={`flex-1 min-w-0 truncate text-sm ${current ? "text-accent" : "text-foreground"}`}
                onClick={() => {
                  if (item.page !== null) doc.goToPage(item.page);
                  else if (item.url) void doc.followLink({ rect: { x: 0, y: 0, w: 0, h: 0 }, page: null, url: item.url, point: null });
                }}
              >
                {item.title}
              </div>
              {item.page !== null ? <div class="text-xs text-muted">{`${item.page + 1}`}</div> : null}
            </div>
            {open && item.children.length ? <OutlineRows {...props} items={item.children} depth={depth + 1} /> : null}
          </div>
        );
      })}
    </div>
  );
}

function Outline(props: Props) {
  const { doc } = props;
  if (doc.outline === null || doc.outlineLoading) {
    return <div class="px-4 py-6 text-sm text-muted">{doc.outlineLoading ? "Reading the outline…" : "Loading…"}</div>;
  }
  if (!doc.outline.length) {
    return (
      <div class="flex flex-col items-start gap-3 px-4 py-6">
        <div class="text-sm text-foreground font-medium">No outline</div>
        <div class="text-xs text-muted">This PDF has no bookmarks. Darkline can find its headings and build one.</div>
        <div class={PRIMARY} onClick={() => void doc.loadOutline(true)}>
          Generate outline
        </div>
      </div>
    );
  }
  return (
    <ScrollView direction="vertical" class="flex-1 min-h-0">
      <div class="px-2 pb-6">
        <OutlineRows {...props} items={doc.outline} depth={0} />
      </div>
    </ScrollView>
  );
}

function NoteRow(props: { doc: DocumentStore; annot: Annot }) {
  const { doc, annot } = props;
  const excerpt = annot.contents.trim() || kindLabel(annot.kind);
  return (
    <div key={`annot-${annot.id}`} class="flex flex-row items-start gap-2 px-2 py-1.5 rounded-lg cursor-pointer hover:bg-surface-hover" onClick={() => (annot.kind === "note" || annot.kind === "text" ? doc.editAnnot(annot) : doc.goToPage(annot.page))}>
      <div class={`mt-1 size-2.5 rounded-full shrink-0 bg-[${annot.color}]`} />
      <div class="flex flex-col flex-1 min-w-0 gap-0.5">
        <div class="text-xs text-muted">{kindLabel(annot.kind)}</div>
        <div class="text-sm text-foreground line-clamp-3">{excerpt}</div>
      </div>
      <div class="flex items-center justify-center size-6 rounded-full shrink-0 cursor-pointer hover:bg-surface" onClick={() => void doc.deleteAnnot(annot.id)}>
        <Icon name="trash" size={11} color="muted" />
      </div>
    </div>
  );
}

function Notes(props: Props) {
  const { doc } = props;
  const annots = doc.annots.filter((annot) => annot.kind !== "link" && annot.kind !== "widget" && annot.kind !== "popup");
  if (!annots.length) {
    return (
      <div class="flex flex-col gap-2 px-4 py-6">
        <div class="text-sm text-foreground font-medium">No notes yet</div>
        <div class="text-xs text-muted">Highlights, notes and drawings you add show up here.</div>
      </div>
    );
  }
  const pages = [...new Set(annots.map((annot) => annot.page))].sort((a, b) => a - b);
  return (
    <ScrollView direction="vertical" class="flex-1 min-h-0">
      <div class="flex flex-col gap-1 px-2 pb-6">
        {pages.map((page) => (
          <div key={`notes-${page}`} class="flex flex-col">
            <div class="flex flex-row items-center justify-between px-2 pt-3 pb-1">
              <div class="text-xs text-muted font-medium cursor-pointer" onClick={() => doc.goToPage(page)}>{`Page ${page + 1}`}</div>
            </div>
            {annots
              .filter((annot) => annot.page === page)
              .map((annot) => (
                <NoteRow doc={doc} annot={annot} />
              ))}
          </div>
        ))}
      </div>
    </ScrollView>
  );
}

function Layers(props: Props) {
  const { doc } = props;
  return (
    <div class="flex flex-col gap-0.5 px-2 py-2">
      {doc.layers.map((layer) => (
        <div key={`layer-${layer.id}`} class={ROW} onClick={() => void doc.toggleLayer(layer.id)}>
          <Icon name={layer.visible ? "eye" : "eye.slash"} size={13} color={layer.visible ? "foreground" : "muted"} />
          <div class={`flex-1 min-w-0 truncate text-sm ${layer.visible ? "text-foreground" : "text-muted"}`}>{layer.name}</div>
        </div>
      ))}
    </div>
  );
}

function Fact(props: { label: string; value: string | null }) {
  if (!props.value) return null;
  return (
    <div class="flex flex-row gap-2 px-2 py-1">
      <div class="w-[72px] shrink-0 text-xs text-muted">{props.label}</div>
      <div class="flex-1 min-w-0 text-xs text-foreground">{props.value}</div>
    </div>
  );
}

function Info(props: Props) {
  const { doc } = props;
  const info = doc.info;
  const size = doc.sizes[doc.page];
  return (
    <ScrollView direction="vertical" class="flex-1 min-h-0">
      <div class="flex flex-col gap-1 px-2 py-2 pb-6">
        <div class="px-2 pt-1 pb-2 text-sm font-semibold text-foreground">{middleTruncate(doc.name, 34)}</div>
        <Fact label="Title" value={info?.title ?? null} />
        <Fact label="Author" value={info?.author ?? null} />
        <Fact label="Subject" value={info?.subject ?? null} />
        <Fact label="Pages" value={`${doc.sizes.length}`} />
        <Fact label="Page size" value={size ? pointsToSize(size.w, size.h) : null} />
        <Fact label="Made with" value={info?.producer ?? null} />
        <Fact label="Security" value={info?.encrypted ? "Password protected" : null} />
        {doc.attachments.length ? (
          <div class="flex flex-col gap-0.5 pt-3">
            <div class="px-2 pb-1 text-xs text-muted font-medium">Attachments</div>
            {doc.attachments.map((file) => (
              <div key={`file-${file.name}`} class={ROW} onClick={() => void doc.saveAttachment(file.name)}>
                <Icon name="paperclip" size={12} color="muted" />
                <div class="flex-1 min-w-0 truncate text-sm text-foreground">{middleTruncate(file.name, 28)}</div>
                <div class="text-xs text-muted">{bytes(file.size)}</div>
              </div>
            ))}
          </div>
        ) : null}
        <div class="flex flex-col gap-0.5 pt-3">
          <div class="px-2 pb-1 text-xs text-muted font-medium">Actions</div>
          <div class={ROW} onClick={() => void doc.exportMarkdown()}>
            <Icon name="doc.richtext" size={12} color="muted" />
            <div class="text-sm text-foreground">Export as Markdown…</div>
          </div>
          <div class={ROW} onClick={() => void doc.runOcr(doc.page)}>
            <Icon name="text.viewfinder" size={12} color="muted" />
            <div class="text-sm text-foreground">Recognize text on this page</div>
          </div>
          <div class={ROW} onClick={() => void doc.print()}>
            <Icon name="printer" size={12} color="muted" />
            <div class="text-sm text-foreground">Print…</div>
          </div>
        </div>
      </div>
    </ScrollView>
  );
}

export function Sidebar(props: Props) {
  const { doc } = props;
  const tab = doc.sidebarTab === "layers" && !doc.layers.length ? "pages" : doc.sidebarTab;
  return (
    <div class="flex flex-col w-[236px] h-full shrink-0 border-r border-border bg-surface">
      <Segmented {...props} />
      {tab === "pages" ? <Pages {...props} /> : null}
      {tab === "outline" ? <Outline {...props} /> : null}
      {tab === "notes" ? <Notes {...props} /> : null}
      {tab === "layers" ? <Layers {...props} /> : null}
      {tab === "info" ? <Info {...props} /> : null}
    </div>
  );
}
