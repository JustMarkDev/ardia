import { ScrollView } from "ardia/widgets";
import { READ_PAPER, px } from "../look.ts";
import type { DocumentStore } from "../store.ts";
import type { FlowBlock } from "../types.ts";

function Block(props: { block: FlowBlock; index: number; size: number; ink: string; soft: string }) {
  const { block, size, ink, soft } = props;
  const key = `block-${props.index}`;
  if (block.kind === "heading") {
    const level = Math.min(3, Math.max(1, block.level || 1));
    const scale = level === 1 ? 1.6 : level === 2 ? 1.3 : 1.12;
    return (
      <div key={key} class={`pt-4 text-[${px(size * scale)}] leading-tight font-semibold text-[${ink}]`}>
        {block.text}
      </div>
    );
  }
  if (block.kind === "list") {
    return (
      <div key={key} class="flex flex-col gap-1">
        {block.text.split("\n").map((line, at) => (
          <div key={`${key}-${at}`} class="flex flex-row gap-2">
            <div class={`text-[${px(size)}] text-[${soft}]`}>•</div>
            <div class={`flex-1 min-w-0 text-[${px(size)}] leading-relaxed text-[${ink}]`}>{line.replace(/^[-•*]\s*/, "")}</div>
          </div>
        ))}
      </div>
    );
  }
  if (block.kind === "quote") {
    return (
      <div key={key} class={`pl-4 border-l-2 border-[${soft}] text-[${px(size)}] leading-relaxed italic text-[${ink}]`}>
        {block.text}
      </div>
    );
  }
  if (block.kind === "code") {
    return (
      <div key={key} class={`p-3 rounded-lg bg-[${soft}1a] text-[${px(size * 0.85)}] whitespace-normal text-[${ink}]`}>
        {block.text}
      </div>
    );
  }
  if (block.kind === "caption") {
    return (
      <div key={key} class={`text-[${px(size * 0.82)}] text-center text-[${soft}]`}>
        {block.text}
      </div>
    );
  }
  return (
    <div key={key} class={`text-[${px(size)}] leading-relaxed text-[${ink}]`}>
      {block.text}
    </div>
  );
}

export function ReadMode(props: { doc: DocumentStore }) {
  const { doc } = props;
  const paper = READ_PAPER[doc.readPaper];
  const blocks = doc.flow ?? [];
  const body = () => {
    if (doc.flowLoading || !doc.flow) {
      return <div class={`pt-24 text-sm text-center text-[${paper.soft}]`}>Making a reading view…</div>;
    }
    if (!blocks.length) {
      return (
        <div class="flex flex-col items-center gap-2 pt-24">
          <div class={`text-base font-medium text-[${paper.ink}]`}>No text to read on these pages</div>
          <div class={`max-w-[360px] text-sm text-center text-[${paper.soft}]`}>Scanned pages need their text recognized first. Choose Recognize text on this page from the More menu.</div>
        </div>
      );
    }
    const out: unknown[] = [];
    let page = -1;
    blocks.forEach((block, index) => {
      if (block.page !== page && page >= 0) {
        out.push(
          <div key={`marker-${index}`} class="flex flex-row items-center gap-3 py-2">
            <div class={`flex-1 h-px bg-[${paper.soft}33]`} />
            <div class={`text-xs text-[${paper.soft}]`}>{`Page ${block.page + 1}`}</div>
            <div class={`flex-1 h-px bg-[${paper.soft}33]`} />
          </div>,
        );
      }
      page = block.page;
      out.push(<Block block={block} index={index} size={doc.readSize} ink={paper.ink} soft={paper.soft} />);
    });
    return out;
  };
  return (
    <ScrollView direction="vertical" class={`size-full bg-[${paper.ground}]`}>
      <div class="flex flex-row justify-center w-full px-6 pt-20 pb-24">
        <div class="flex flex-col gap-4 w-full max-w-[680px]">
          {doc.info && doc.info.title ? <div class={`text-[${px(doc.readSize * 1.9)}] leading-tight font-bold text-[${paper.ink}]`}>{doc.info.title}</div> : null}
          {doc.info && doc.info.author ? <div class={`text-sm text-[${paper.soft}]`}>{doc.info.author}</div> : null}
          {body()}
        </div>
      </div>
    </ScrollView>
  );
}
