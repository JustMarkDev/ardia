import { Canvas, Icon, LiquidGlass, ScrollView, TextInput } from "ardia/widgets";
import { LABEL, isGrid, pageRect, rectToView, tileFrame, windowSpan } from "../layout.ts";
import type { Layout } from "../layout.ts";
import {
  ACTIVE_MATCH_EDGE,
  ACTIVE_MATCH_FILL,
  FIELD_EDGE,
  FIELD_FILL,
  MATCH_FILL,
  PAPER,
  PRIMARY,
  REDACT_EDGE,
  REDACT_FILL,
  SECONDARY,
  SELECTION_FILL,
  box,
  imageSrc,
  px,
} from "../look.ts";
import type { DocumentStore } from "../store.ts";
import type { Rect } from "../types.ts";

type Pointer = { x: number; y: number; clickCount?: number; modifiers?: { shift?: boolean }; pressed?: boolean };
type Viewport = { scrollTop: number; scrollLeft: number; viewportWidth: number; viewportHeight: number; scaleFactor: number };
type Pinch = { delta: number; localX: number; localY: number; phase?: string };
type Wheel = { dx: number; dy: number; unit: "pixels" | "lines"; localX: number; localY: number; modifiers?: { platform?: boolean; control?: boolean } };
type Command = Record<string, unknown>;

const OVERSCAN = 256;
const MAX_COMMANDS = 900;

function overlay(doc: DocumentStore, page: number, zoom: number): Command[] {
  const commands: Command[] = [];
  const scaled = (rect: Rect) => ({ x: rect.x * zoom, y: rect.y * zoom, w: rect.w * zoom, h: rect.h * zoom });
  if (doc.tool === "select") {
    for (const field of doc.fields) {
      if (field.page !== page || field.readOnly) continue;
      commands.push({ type: "rect", ...scaled(field.rect), radius: 2, fill: FIELD_FILL, stroke: FIELD_EDGE, width: 1 });
    }
  }
  const active = doc.find.matches[doc.find.active];
  if (doc.find.open) {
    for (const match of doc.find.matches) {
      if (match.page !== page || match === active) continue;
      for (const rect of match.rects) commands.push({ type: "rect", ...scaled(rect), radius: 2, fill: MATCH_FILL });
      if (commands.length > MAX_COMMANDS) break;
    }
    if (active && active.page === page) {
      for (const rect of active.rects) commands.push({ type: "rect", ...scaled(rect), radius: 2, fill: ACTIVE_MATCH_FILL, stroke: ACTIVE_MATCH_EDGE, width: 1.5 });
    }
  }
  if (doc.selection && doc.selection.page === page) {
    for (const rect of doc.selection.rects) commands.push({ type: "rect", ...scaled(rect), radius: 1, fill: SELECTION_FILL });
  }
  if (doc.stroke && doc.stroke.page === page && doc.stroke.points.length > 1) {
    commands.push({ type: "polyline", points: doc.stroke.points.map(([x, y]) => [x * zoom, y * zoom]), stroke: doc.color, width: Math.max(1, doc.inkWidth * zoom) });
  }
  if (doc.drag && doc.drag.page === page) {
    const { from, to } = doc.drag;
    commands.push({ type: "rect", x: Math.min(from.x, to.x) * zoom, y: Math.min(from.y, to.y) * zoom, w: Math.abs(from.x - to.x) * zoom, h: Math.abs(from.y - to.y) * zoom, fill: REDACT_FILL, stroke: REDACT_EDGE, width: 1 });
  }
  if (doc.draft && doc.draft.page === page) {
    commands.push({ type: "circle", cx: doc.draft.at.x * zoom, cy: doc.draft.at.y * zoom, r: 5, fill: doc.color, stroke: "#00000040", width: 1 });
  }
  return commands;
}

function cursorFor(doc: DocumentStore): string {
  if (doc.tool === "select" || doc.tool === "highlight" || doc.tool === "underline" || doc.tool === "strikeout") return "cursor-text";
  return "cursor-crosshair";
}

function Page(props: { doc: DocumentStore; layout: Layout; page: number; inset: number }) {
  const { doc, layout, page, inset } = props;
  const rect = pageRect(layout, page);
  const zoom = layout.zoom;
  const paper = PAPER[doc.paper];
  const preview = doc.previewFor(page);
  const view: Rect = { x: doc.scroll.x - rect.x - OVERSCAN, y: doc.scroll.y - rect.y - OVERSCAN, w: doc.viewport.width + 2 * OVERSCAN, h: doc.viewport.height + 2 * OVERSCAN };
  const sharp = isGrid(layout.arrange)
    ? []
    : doc.sharpTilesFor(page).filter((tile) => {
        const frame = tileFrame(layout, tile.scaleQ, { x: tile.x, y: tile.y, w: tile.w, h: tile.h });
        return frame.x < view.x + view.w && frame.x + frame.w > view.x && frame.y < view.y + view.h && frame.y + frame.h > view.y;
      });
  const pointer = (event: Pointer) => ({
    page,
    point: { x: event.x / zoom, y: event.y / zoom },
    clickCount: event.clickCount ?? 1,
    shift: !!event.modifiers?.shift,
    pressed: event.pressed !== false,
  });
  const card = { x: rect.x, y: rect.y + inset, w: rect.w, h: rect.h };
  return (
    <div key={`page-${page}`} class={`${box(card)} rounded-[4px] border border-[${paper.edge}] shadow-md overflow-hidden bg-[${paper.page}]`}>
      {preview && preview.path ? <img key={`preview-${preview.key}`} src={imageSrc(preview.path)} class="absolute left-0 top-0 size-full" /> : null}
      {preview && !preview.path && preview.solid ? <div class={`absolute inset-0 bg-[${preview.solid}]`} /> : null}
      {sharp.map((tile) => {
        const frame = tileFrame(layout, tile.scaleQ, { x: tile.x, y: tile.y, w: tile.w, h: tile.h });
        if (!tile.path) return <div key={`tile-${tile.key}`} class={`${box(frame)} bg-[${tile.solid ?? paper.page}]`} />;
        return <img key={`tile-${tile.key}`} src={imageSrc(tile.path)} class={box(frame)} />;
      })}
      <Canvas
        class={`absolute inset-0 ${cursorFor(doc)}`}
        commands={overlay(doc, page, zoom)}
        onPointerDown={(event: Pointer) => doc.pointerDown(pointer(event))}
        onPointerMove={(event: Pointer) => doc.pointerMove(pointer(event))}
        onPointerUp={(event: Pointer) => doc.pointerUp(pointer(event))}
      />
    </div>
  );
}

function PageLabel(props: { doc: DocumentStore; layout: Layout; page: number; inset: number }) {
  const rect = pageRect(props.layout, props.page);
  const current = props.page === props.doc.page;
  return (
    <div key={`label-${props.page}`} class={`absolute left-[${px(rect.x)}] top-[${px(rect.y + rect.h + props.inset + 2)}] w-[${px(rect.w)}] h-[${px(LABEL - 2)}] flex flex-row justify-center`}>
      <div class={current ? "text-xs text-accent font-medium" : "text-xs text-muted"}>{`${props.page + 1}`}</div>
    </div>
  );
}

function SelectionBar(props: { doc: DocumentStore; layout: Layout; inset: number }) {
  const { doc, layout, inset } = props;
  const selection = doc.selection;
  if (!selection || !selection.rects.length || doc.isPressing()) return null;
  const first = rectToView(layout, selection.page, selection.rects[0]);
  const last = rectToView(layout, selection.page, selection.rects[selection.rects.length - 1]);
  const width = 292;
  const left = Math.max(8, Math.min(layout.width - width - 8, first.x + first.w / 2 - width / 2));
  const above = first.y + inset - 44;
  const top = above < doc.scroll.y + inset + 8 ? last.y + last.h + inset + 8 : above;
  const action = (id: string, icon: string, label: string, run: () => void, color?: string) => (
    <div key={id} class="flex flex-row items-center gap-1.5 h-7 px-2.5 rounded-full cursor-pointer hover:bg-surface-hover" onClick={() => run()}>
      {color ? <div class={`size-2.5 rounded-full bg-[${color}]`} /> : <Icon name={icon} size={13} color="foreground" />}
      <div class="text-xs text-foreground whitespace-nowrap">{label}</div>
    </div>
  );
  return (
    <div class={`absolute left-[${px(left)}] top-[${px(top)}] h-9 rounded-full overflow-hidden border border-border shadow-lg`}>
      <LiquidGlass radius={18} />
      <div class="relative flex flex-row items-center h-full p-1 gap-0.5">
        {action("sel-highlight", "highlighter", "Highlight", () => void doc.markSelection("highlight"), doc.color)}
        {action("sel-underline", "underline", "Underline", () => void doc.markSelection("underline"))}
        {action("sel-strike", "strikethrough", "Strike", () => void doc.markSelection("strikeout"))}
        {action("sel-copy", "doc.on.doc", "Copy", () => void doc.copySelection(false))}
        {action("sel-md", "number", "MD", () => void doc.copySelection(true))}
        {action("sel-redact", "eye.slash", "Redact", () => void doc.markSelection("redact"))}
      </div>
    </div>
  );
}

function Editor(props: { left: number; top: number; value: string; placeholder: string; confirm: string; onChange: (value: string) => void; onConfirm: () => void; onCancel: () => void; options?: string[] }) {
  return (
    <div class={`absolute left-[${px(props.left)}] top-[${px(props.top)}] w-[264px] rounded-xl overflow-hidden border border-border shadow-lg`}>
      <LiquidGlass radius={12} />
      <div class="relative flex flex-col gap-2 p-2">
        {props.options && props.options.length ? (
          <div class="flex flex-col gap-0.5 max-h-[180px] overflow-y-scroll">
            {props.options.map((option) => (
              <div
                key={`option-${option}`}
                class={`flex flex-row items-center h-7 px-2 rounded-md cursor-pointer ${option === props.value ? "bg-accent/15" : "hover:bg-surface-hover"}`}
                onClick={() => props.onChange(option)}
              >
                <div class={option === props.value ? "text-sm text-accent" : "text-sm text-foreground"}>{option}</div>
              </div>
            ))}
          </div>
        ) : (
          <div class="flex flex-row items-center h-8 px-2 rounded-lg bg-surface border border-border">
            <TextInput value={props.value} placeholder={props.placeholder} onChange={(value: string) => props.onChange(value)} onSubmit={() => props.onConfirm()} />
          </div>
        )}
        <div class="flex flex-row items-center justify-end gap-1.5">
          <div class={SECONDARY} onClick={() => props.onCancel()}>
            Cancel
          </div>
          <div class={PRIMARY} onClick={() => props.onConfirm()}>
            {props.confirm}
          </div>
        </div>
      </div>
    </div>
  );
}

function Drafts(props: { doc: DocumentStore; layout: Layout; inset: number }) {
  const { doc, layout, inset } = props;
  if (doc.draft) {
    const draft = doc.draft;
    const at = rectToView(layout, draft.page, { x: draft.at.x, y: draft.at.y, w: 0, h: 0 });
    const left = Math.max(8, Math.min(layout.width - 272, at.x + 10));
    return (
      <Editor
        left={left}
        top={at.y + inset + 10}
        value={draft.text}
        placeholder={draft.kind === "note" ? "Add a note…" : "Type on the page…"}
        confirm={draft.annotId ? "Save" : draft.kind === "note" ? "Add note" : "Add text"}
        onChange={(value) => doc.updateDraft(value)}
        onConfirm={() => void doc.commitDraft()}
        onCancel={() => doc.cancelDraft()}
      />
    );
  }
  if (doc.fieldEdit) {
    const edit = doc.fieldEdit;
    const field = doc.fields.find((entry) => entry.id === edit.fieldId);
    if (!field) return null;
    const rect = rectToView(layout, field.page, field.rect);
    const left = Math.max(8, Math.min(layout.width - 272, rect.x));
    return (
      <Editor
        left={left}
        top={rect.y + rect.h + inset + 6}
        value={edit.value}
        placeholder={field.name || "Value"}
        confirm="Fill"
        options={field.kind === "choice" ? field.options : undefined}
        onChange={(value) => doc.updateFieldEdit(value)}
        onConfirm={() => void doc.commitFieldEdit()}
        onCancel={() => doc.cancelFieldEdit()}
      />
    );
  }
  return null;
}

export function PageCanvas(props: { doc: DocumentStore }) {
  const { doc } = props;
  const layout = doc.layout();
  const base = doc.scrollBase;
  const shift = doc.inset - base;
  const span = windowSpan(layout.height + doc.inset, base);
  const [from, to] = doc.visibleRange();
  const pages: number[] = [];
  for (let page = from; page < to; page++) pages.push(page);
  const desk = PAPER[doc.paper].desk;
  return (
    <ScrollView
      direction="both"
      class={`size-full bg-[${desk}]`}
      scrollTop={doc.target.top - base}
      scrollLeft={doc.target.left}
      scrollNonce={doc.target.nonce}
      onViewport={(event: Viewport) => doc.setViewport(event)}
      onPinch={(event: Pinch) => {
        if (!Number.isFinite(event.delta) || event.delta === 0) return;
        doc.zoomBy(1 + event.delta, { x: event.localX, y: event.localY });
      }}
      onWheel={(event: Wheel) => {
        const mod = !!(event.modifiers?.platform || event.modifiers?.control);
        if (!mod) return;
        const amount = event.unit === "lines" ? event.dy * 16 : event.dy;
        doc.zoomBy(Math.exp(-amount * 0.0045), { x: event.localX, y: event.localY });
      }}
    >
      <div class={`relative w-[${px(layout.width)}] h-[${px(span)}]`}>
        {pages.map((page) => (
          <Page key={`p-${page}`} doc={doc} layout={layout} page={page} inset={shift} />
        ))}
        {isGrid(layout.arrange) ? pages.map((page) => <PageLabel key={`l-${page}`} doc={doc} layout={layout} page={page} inset={shift} />) : null}
        <SelectionBar doc={doc} layout={layout} inset={shift} />
        <Drafts doc={doc} layout={layout} inset={shift} />
      </div>
    </ScrollView>
  );
}

export function DocumentStatus(props: { doc: DocumentStore; onOriginal: () => void }) {
  const { doc } = props;
  if (doc.status === "error" && doc.problem) {
    return (
      <div class="flex flex-col items-center justify-center size-full gap-3 bg-background px-6">
        <Icon name="exclamationmark.circle" size={28} color="danger" />
        <div class="text-lg font-semibold text-foreground">{doc.problem.title}</div>
        <div class="max-w-[420px] text-sm text-muted text-center">{doc.problem.message}</div>
        <div class="flex flex-row items-center gap-2 pt-2">
          <div class={PRIMARY} onClick={() => void doc.retry()}>
            Try again
          </div>
          <div class={SECONDARY} onClick={() => props.onOriginal()}>
            Use the original viewer
          </div>
        </div>
      </div>
    );
  }
  return (
    <div class="flex flex-col items-center justify-center size-full gap-2 bg-background">
      <Icon name="doc.text" size={24} color="muted" />
      <div class="text-sm text-muted">{`Opening ${doc.name}…`}</div>
    </div>
  );
}
