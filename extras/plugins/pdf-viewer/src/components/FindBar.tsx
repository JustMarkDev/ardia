import { Icon, LiquidGlass, TextInput } from "ardia/widgets";
import { countLabel } from "../look.ts";
import type { DocumentStore } from "../store.ts";

function Toggle(props: { id: string; label: string; on: boolean; onClick: () => void }) {
  return (
    <div
      key={props.id}
      class={`flex flex-row items-center justify-center h-7 min-w-[28px] px-1.5 rounded-[10px] cursor-pointer ${props.on ? "bg-accent/15" : "hover:bg-surface-hover"}`}
      onClick={() => props.onClick()}
    >
      <div class={props.on ? "text-xs text-accent font-semibold" : "text-xs text-muted font-medium"}>{props.label}</div>
    </div>
  );
}

function Step(props: { id: string; icon: string; onClick: () => void }) {
  return (
    <div key={props.id} class="flex flex-row items-center justify-center size-7 rounded-[10px] cursor-pointer hover:bg-surface-hover" onClick={() => props.onClick()}>
      <Icon name={props.icon} size={13} color="foreground" />
    </div>
  );
}

export function FindBar(props: { doc: DocumentStore }) {
  const { doc } = props;
  const find = doc.find;
  const label = countLabel(find);
  return (
    <div class="absolute right-4 top-[62px]">
      <div class="relative h-10 rounded-[14px] overflow-hidden border border-border shadow-md">
        <LiquidGlass radius={14} />
        <div class="relative flex flex-row items-center h-full gap-1 pl-3 pr-1.5">
          <Icon name="magnifyingglass" size={13} color="muted" />
          <div class="w-[176px] min-w-0">
            <TextInput
              value={find.query}
              placeholder="Find in PDF"
              onChange={(value: string) => doc.setQuery(value)}
              onSubmit={() => doc.stepMatch(1)}
            />
          </div>
          {label ? <div class="text-xs text-muted whitespace-nowrap">{label}</div> : null}
          <div class="w-px h-4 bg-border mx-0.5" />
          <Step id="find-previous" icon="chevron.up" onClick={() => doc.stepMatch(-1)} />
          <Step id="find-next" icon="chevron.down" onClick={() => doc.stepMatch(1)} />
          <Toggle id="find-case" label="Aa" on={find.caseSensitive} onClick={() => doc.toggleFindOption("caseSensitive")} />
          <Toggle id="find-word" label="W" on={find.wholeWord} onClick={() => doc.toggleFindOption("wholeWord")} />
          <Toggle id="find-regex" label=".*" on={find.regex} onClick={() => doc.toggleFindOption("regex")} />
          <Step id="find-close" icon="xmark" onClick={() => doc.closeFind()} />
        </div>
      </div>
    </div>
  );
}
