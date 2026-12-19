import { Canvas, Icon, Modal, TextInput } from "ardia/widgets";
import { maskEdit, masked } from "../keys.ts";
import { PRIMARY } from "../look.ts";
import { buildSignature } from "../store.ts";
import type { DocumentStore, Registry } from "../store.ts";
import type { SavedSignature } from "../types.ts";
import { SIGNATURE_PAD } from "../view-state.ts";
import type { SetUi, Ui } from "../view-state.ts";

type Pointer = { x: number; y: number; pressed?: boolean };

function Pill(props: { children?: unknown }) {
  return (
    <div class="absolute bottom-4 left-4 right-4 flex flex-row justify-center">
      <div class="flex flex-row items-center gap-2 h-10 pl-3 pr-1 max-w-[560px] rounded-full bg-surface border border-border shadow-lg">{props.children}</div>
    </div>
  );
}

export function ProblemPill(props: { doc: DocumentStore }) {
  const { doc } = props;
  const problem = doc.problem;
  if (!problem || doc.status === "error") return null;
  return (
    <Pill>
      <Icon name="exclamationmark.circle" size={15} color="danger" />
      <div class="text-sm text-foreground font-medium whitespace-nowrap">{problem.title}</div>
      <div class="flex-1 min-w-0 truncate text-sm text-muted">{problem.message}</div>
      {problem.retry ? (
        <div class="flex flex-row items-center h-8 px-3 rounded-full cursor-pointer hover:bg-surface-hover" onClick={() => void doc.retry()}>
          <div class="text-sm text-accent font-medium">Try again</div>
        </div>
      ) : null}
      <div class="flex flex-row items-center h-8 px-3 rounded-full cursor-pointer hover:bg-surface-hover" onClick={() => doc.dismissProblem()}>
        <div class="text-sm text-foreground">Close</div>
      </div>
    </Pill>
  );
}

export function StatusPill(props: { doc: DocumentStore }) {
  const { doc } = props;
  if (doc.problem && doc.status !== "error") return null;
  const text = doc.busy ?? doc.notice?.text ?? null;
  if (!text) return null;
  return (
    <div class="absolute bottom-4 left-4 right-4 flex flex-row justify-center">
      <div class="flex flex-row items-center gap-2 h-9 px-4 rounded-full bg-surface border border-border shadow-md">
        {doc.busy ? <Icon name="hourglass" size={13} color="muted" /> : <Icon name="checkmark.circle" size={13} color="success" />}
        <div class="text-sm text-foreground whitespace-nowrap">{text}</div>
      </div>
    </div>
  );
}

export function PasswordSheet(props: { doc: DocumentStore; ui: Ui; setUi: SetUi }) {
  const { doc, ui, setUi } = props;
  if (doc.status !== "password") return null;
  const submit = () => {
    const secret = ui.password;
    setUi({ password: "" });
    void doc.submitPassword(secret);
  };
  return (
    <Modal
      open={true}
      title="This PDF is locked"
      message={`Enter the password for “${doc.name}” to open it.`}
      confirmLabel="Open"
      cancelLabel="Cancel"
      onConfirm={() => submit()}
      onCancel={() => {
        setUi({ password: "" });
        doc.cancelPassword();
      }}
      onDismiss={() => {
        setUi({ password: "" });
        doc.cancelPassword();
      }}
    >
      <div class="flex flex-col gap-1.5 w-[300px]">
        <div class={`flex flex-row items-center gap-2 h-9 px-3 rounded-lg bg-surface border ${doc.passwordWrong ? "border-danger" : "border-border"}`}>
          <Icon name="lock" size={13} color={doc.passwordWrong ? "danger" : "muted"} />
          <div class="flex-1 min-w-0">
            <TextInput value={masked(ui.password)} placeholder="Password" onChange={(value: string) => setUi((current) => ({ password: maskEdit(current.password, value) }))} onSubmit={() => submit()} />
          </div>
        </div>
        {doc.passwordWrong ? (
          <div class="flex flex-row items-center gap-1.5">
            <Icon name="exclamationmark.circle" size={12} color="danger" />
            <div class="text-xs text-danger">That password didn't work. Check it and try again.</div>
          </div>
        ) : null}
      </div>
    </Modal>
  );
}

function SavedRow(props: { signature: SavedSignature; onPlace: () => void; onRemove: () => void }) {
  const { signature } = props;
  const scale = Math.min(120 / Math.max(1, signature.width), 36 / Math.max(1, signature.height));
  return (
    <div key={`saved-${signature.id}`} class="flex flex-row items-center gap-2 h-12 px-2 rounded-lg border border-border cursor-pointer hover:bg-surface-hover" onClick={() => props.onPlace()}>
      <div class="flex-1 min-w-0 h-10">
        {signature.text ? (
          <div class="text-lg italic text-foreground truncate">{signature.text}</div>
        ) : (
          <Canvas
            class="size-full"
            commands={signature.strokes.map((stroke) => ({ type: "polyline", points: stroke.map(([x, y]) => [x * scale + 4, y * scale + 2]), stroke: "foreground", width: 1.5 }))}
          />
        )}
      </div>
      <div class="flex items-center justify-center size-6 rounded-full cursor-pointer hover:bg-surface" onClick={() => props.onRemove()}>
        <Icon name="trash" size={11} color="muted" />
      </div>
    </div>
  );
}

export function SignatureDrawer(props: { doc: DocumentStore; registry: Registry; ui: Ui; setUi: SetUi; now: () => number }) {
  const { doc, registry, ui, setUi } = props;
  if (!doc.signatureSheet) return null;
  const reset = { signatureStrokes: [], signatureText: "", signatureDrawing: false };
  const place = (signature: SavedSignature, remember: boolean) => {
    setUi(reset);
    void doc.placeSignature(signature, remember);
  };
  const confirm = () => {
    const signature = buildSignature(`sig-${props.now().toString(36)}`, ui.signatureMode === "draw" ? ui.signatureStrokes : [], ui.signatureMode === "type" ? ui.signatureText : null);
    if (!signature) return;
    place(signature, ui.signatureRemember);
  };
  const tab = (mode: "draw" | "type", label: string) => (
    <div
      key={`sig-${mode}`}
      class={`flex flex-1 flex-row items-center justify-center h-full rounded-md cursor-pointer ${ui.signatureMode === mode ? "bg-surface-hover" : ""}`}
      onClick={() => setUi({ signatureMode: mode })}
    >
      <div class={ui.signatureMode === mode ? "text-xs text-foreground font-medium" : "text-xs text-muted"}>{label}</div>
    </div>
  );
  return (
    <Modal
      open={true}
      title="Sign this PDF"
      message="Draw or type your signature. Saved signatures stay on this computer."
      confirmLabel="Place signature"
      cancelLabel="Cancel"
      onConfirm={() => confirm()}
      onCancel={() => {
        setUi(reset);
        doc.closeSignatureSheet();
      }}
      onDismiss={() => {
        setUi(reset);
        doc.closeSignatureSheet();
      }}
    >
      <div class={`flex flex-col gap-3 w-[${SIGNATURE_PAD.width}px]`}>
        {registry.signatures.length ? (
          <div class="flex flex-col gap-1.5">
            <div class="text-xs text-muted font-medium">Saved</div>
            {registry.signatures.map((signature) => (
              <SavedRow signature={signature} onPlace={() => place(signature, false)} onRemove={() => void registry.removeSignature(signature.id)} />
            ))}
          </div>
        ) : null}
        <div class="flex flex-row items-center h-8 p-0.5 rounded-lg bg-background border border-border">
          {tab("draw", "Draw")}
          {tab("type", "Type")}
        </div>
        {ui.signatureMode === "draw" ? (
          <div class={`relative w-[${SIGNATURE_PAD.width}px] h-[${SIGNATURE_PAD.height}px] rounded-lg bg-white border border-border`}>
            <div class="absolute left-4 right-4 bottom-8 h-px bg-[#d9d9e0]" />
            <Canvas
              class="absolute inset-0 cursor-crosshair"
              commands={ui.signatureStrokes.filter((stroke) => stroke.length > 1).map((stroke) => ({ type: "polyline", points: stroke, stroke: "#1c1c24", width: 2 }))}
              onPointerDown={(event: Pointer) => setUi((current) => ({ signatureDrawing: true, signatureStrokes: [...current.signatureStrokes, [[event.x, event.y]]] }))}
              onPointerMove={(event: Pointer) => {
                if (event.pressed === false) return;
                setUi((current) => {
                  if (!current.signatureDrawing || !current.signatureStrokes.length) return {};
                  const strokes = current.signatureStrokes.slice();
                  strokes[strokes.length - 1] = [...strokes[strokes.length - 1], [event.x, event.y]];
                  return { signatureStrokes: strokes };
                });
              }}
              onPointerUp={() => setUi({ signatureDrawing: false })}
            />
            {ui.signatureStrokes.length ? (
              <div class="absolute top-2 right-2 flex flex-row items-center h-6 px-2 rounded-full bg-surface border border-border cursor-pointer" onClick={() => setUi({ signatureStrokes: [] })}>
                <div class="text-xs text-foreground">Clear</div>
              </div>
            ) : (
              <div class="absolute left-0 right-0 top-[52px] flex flex-row justify-center">
                <div class="text-sm text-[#9a9aa6]">Sign here</div>
              </div>
            )}
          </div>
        ) : (
          <div class="flex flex-col gap-2">
            <div class="flex flex-row items-center h-9 px-3 rounded-lg bg-surface border border-border">
              <TextInput value={ui.signatureText} placeholder="Your name" onChange={(value: string) => setUi({ signatureText: value })} onSubmit={() => confirm()} />
            </div>
            <div class="flex flex-row items-center justify-center h-[72px] rounded-lg bg-white border border-border">
              <div class="text-2xl italic text-[#1c1c24]">{ui.signatureText || " "}</div>
            </div>
          </div>
        )}
        <div class="flex flex-row items-center gap-2 cursor-pointer" onClick={() => setUi({ signatureRemember: !ui.signatureRemember })}>
          <div class={`flex items-center justify-center size-4 rounded-[4px] ${ui.signatureRemember ? "bg-accent" : "border border-border"}`}>
            {ui.signatureRemember ? <Icon name="checkmark" size={10} color="accent-foreground" /> : null}
          </div>
          <div class="text-sm text-foreground">Save this signature for next time</div>
        </div>
      </div>
    </Modal>
  );
}

export function EmptyState(props: { onOpen: () => void }) {
  return (
    <div class="flex flex-col items-center justify-center size-full gap-3 bg-background text-foreground px-6">
      <div class="flex items-center justify-center size-14 rounded-2xl bg-surface border border-border">
        <Icon name="doc.richtext" size={24} color="accent" />
      </div>
      <div class="text-xl font-semibold">Open a PDF</div>
      <div class="max-w-[380px] text-sm text-muted text-center">Read, search, mark up, fill and sign PDFs. Everything is rendered on this computer and nothing is uploaded.</div>
      <div class="pt-2">
        <div class={PRIMARY} onClick={() => props.onOpen()}>
          Open PDF…
        </div>
      </div>
      <div class="text-xs text-muted pt-1">PDF links you open in Ardia show up here too.</div>
    </div>
  );
}
