import type { ReactNode } from "react";
import { AbsoluteFill, useCurrentFrame } from "remotion";
import { light, stages } from "../design/tokens";

export function Stage({ children }: { children: ReactNode }) {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ background: light.paper, color: stages.frost.ink, overflow: "hidden" }}>
      <AbsoluteFill style={{
        background: light.sky,
        transform: `scale(1.25) translate(${7 * Math.sin(frame / 240)}%, ${6 * Math.cos(frame / 195)}%)`,
      }} />
      {children}
    </AbsoluteFill>
  );
}
