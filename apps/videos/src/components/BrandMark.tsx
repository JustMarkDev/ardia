import { AbsoluteFill, Img, interpolate, staticFile, useCurrentFrame } from "remotion";
import { clamp, expoOut, smoothInOut } from "../design/motion";
import { font, stages, typeScale } from "../design/tokens";

export function Headline({ text, size, delay = 0 }: { text: string; size: number; delay?: number }) {
  const frame = useCurrentFrame();
  return (
    <div style={{ ...typeScale.display, fontSize: size, fontWeight: 560, letterSpacing: "-0.038em", color: stages.frost.ink }}>
      {text.split("\n").map((line, i) => {
        const at = delay + i * 6;
        const rise = interpolate(frame, [at, at + 32], [1, 0], { ...clamp, easing: expoOut });
        return (
          <div key={i} style={{ overflow: "hidden", padding: "0.08em", margin: "-0.08em" }}>
            <div style={{ whiteSpace: "nowrap", transform: `translateY(${rise * 120}%)` }}>{line}</div>
          </div>
        );
      })}
    </div>
  );
}

export function Signature({ release }: { release: string }) {
  const frame = useCurrentFrame();
  const pull = interpolate(frame, [0, 58], [0, 1], { ...clamp, easing: smoothInOut });
  const lock = interpolate(frame, [42, 84], [0, 1], { ...clamp, easing: expoOut });
  const size = 144 * Math.pow(15, 1 - pull);
  return (
    <AbsoluteFill style={{ alignItems: "center", justifyContent: "center" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 36 }}>
        <div style={{ width: 144, height: 144, position: "relative" }}>
          <Img src={staticFile("brand/mark.svg")} style={{
            position: "absolute", width: size, height: size,
            left: 72 + 207 * (1 - lock), top: 72 + (frame * 2 - 8) * (1 - pull),
            transform: "translate(-50%, -50%)",
          }} />
        </div>
        <Headline text="Ardia" size={164} delay={54} />
      </div>
      <div style={{ position: "absolute", top: 678, fontFamily: font.mono, fontSize: 26, color: stages.frost.ink, opacity: interpolate(frame, [74, 98], [0, 1], clamp) }}>{release}</div>
    </AbsoluteFill>
  );
}
