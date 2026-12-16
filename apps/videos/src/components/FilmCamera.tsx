import { AbsoluteFill, interpolate, OffthreadVideo, staticFile, useCurrentFrame } from "remotion";
import { clamp, smoothInOut } from "../design/motion";
import { light } from "../design/tokens";

export type Framing = [frame: number, left: number, top: number, width: number];

export function FilmCamera({ source, keys, trim = 0 }: { source: string; keys: Framing[]; trim?: number }) {
  const frame = useCurrentFrame();
  const at = (index: number) => interpolate(frame, keys.map(key => key[0]), keys.map(key => key[index]), {
    ...clamp, easing: smoothInOut,
  });
  const width = at(3);
  return (
    <AbsoluteFill>
      <div style={{
        position: "absolute", left: at(1), top: at(2), width, borderRadius: width * 0.011,
        overflow: "hidden", boxShadow: light.shadow,
      }}>
        <OffthreadVideo muted src={staticFile(source)} trimBefore={trim} style={{ width: "100%", display: "block" }} />
      </div>
    </AbsoluteFill>
  );
}
