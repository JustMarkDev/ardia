import { Audio } from "@remotion/media";
import type { ReactNode } from "react";
import { AbsoluteFill, Img, interpolate, OffthreadVideo, Sequence, staticFile, useCurrentFrame } from "remotion";
import { Headline, Signature } from "../components/BrandMark";
import { Stage } from "../components/Stage";
import { ComparisonLabel, rateOf, WindowFrame, type FrameBox } from "../components/WindowFrame";
import { loadDesignFonts } from "../design/fonts";
import { clamp, smoothInOut } from "../design/motion";
import { canvas, light, radius, timing, type StageTone } from "../design/tokens";
import type { ChangelogSegment, Segment, UIComparison } from "./types";

loadDesignFonts();

function launchFilm(release: string, shots: { frames: number; content: ReactNode }[], score?: string) {
  if (!shots.length) throw new Error("A launch film needs at least one recording");
  let end = 0;
  const timeline = shots.map(({ frames, content }) => {
    if (!Number.isInteger(frames) || frames < 2) throw new Error("Invalid shot duration");
    const start = end;
    end += frames;
    return <Sequence key={start} from={start} durationInFrames={frames}>{content}</Sequence>;
  });
  function Video() {
    return (
      <Stage>
        {score && <Audio src={staticFile(score)} />}
        {timeline}
        <Sequence from={end} durationInFrames={timing.closer}>
          <Signature release={release} />
        </Sequence>
      </Stage>
    );
  }
  return { Video, meta: { width: canvas.width, height: canvas.height, fps: canvas.fps, durationInFrames: end + timing.closer } };
}

type Pose = [left: number, top: number, width: number, yaw: number, roll: number];
type Shot = {
  from: number;
  to: number;
  start: Pose;
  end: Pose;
  settle?: [number, number];
  caption?: { text: string; left: number; top: number; size: number; delay: number };
};

function Take({ source, shot }: { source: string; shot: Shot }) {
  const frame = useCurrentFrame();
  const { start, end, settle, caption } = shot;
  const progress = settle
    ? interpolate(frame, settle, [0, 1], { ...clamp, easing: smoothInOut })
    : frame / (shot.to - shot.from - 1);
  const [left, top, width, yaw, roll] = start.map((v, i) => v + (end[i] - v) * progress);
  return (
    <AbsoluteFill>
      <div style={{
        position: "absolute", left, top, width,
        transformOrigin: "top left",
        transform: `perspective(5800px) rotateY(${yaw}deg) rotateZ(${roll}deg)`,
        borderRadius: width * 0.011, overflow: "hidden", boxShadow: light.shadow,
      }}>
        <OffthreadVideo muted src={staticFile(source)} trimBefore={shot.from} style={{ width: "100%", display: "block" }} />
      </div>
      {caption && (
        <div style={{ position: "absolute", left: caption.left, top: caption.top }}>
          <Headline text={caption.text} size={caption.size} delay={caption.delay} />
        </div>
      )}
    </AbsoluteFill>
  );
}

export function productDemoChangelog({ release, source, shots, score }: { release: string; source: string; shots: Shot[]; score?: string }) {
  return launchFilm(release, shots.map(shot => ({ frames: shot.to - shot.from, content: <Take source={source} shot={shot} /> })), score);
}

const STAGE_AREA = { top: 164, bottom: 944 };
const STAGE_HEIGHT = STAGE_AREA.bottom - STAGE_AREA.top;
const STAGE_WIDTH = canvas.width - canvas.marginX * 2;
function comparisonBox(seg: Segment): FrameBox {
  const [, , width, height] = seg.cam;
  const scale = Math.min(STAGE_WIDTH / width, STAGE_HEIGHT / height);
  const w = Math.round(width * scale);
  const h = Math.round(height * scale);
  return { left: Math.round((canvas.width - w) / 2), top: STAGE_AREA.top + Math.round((STAGE_HEIGHT - h) / 2), w, h };
}

function StillPair({ seg, before, release }: { seg: UIComparison; before: string; release: string }) {
  const [, , width, height] = seg.cam;
  const gap = canvas.marginX;
  const scale = Math.min((STAGE_WIDTH - gap) / (2 * width), STAGE_HEIGHT / height);
  const w = Math.round(width * scale);
  const h = Math.round(height * scale);
  return (
    <AbsoluteFill style={{ justifyContent: "center", alignItems: "center" }}>
      <div style={{ position: "absolute", top: 54 }}>
        <Headline text={seg.title} size={seg.title.length > 46 ? 58 : 72} />
      </div>
      <div style={{ display: "flex", gap }}>
        {[seg.before, seg.after].map((src, index) => (
          <div key={src} style={{ position: "relative", width: w, height: h }}>
            <Img src={staticFile(src)} style={{ width: w, height: h, objectFit: "contain", borderRadius: radius.frame, boxShadow: light.shadow }} />
            <ComparisonLabel after={index === 1} version={index === 1 ? seg.afterVersion ?? release : seg.beforeVersion ?? before} />
          </div>
        ))}
      </div>
    </AbsoluteFill>
  );
}

export interface ProductChangelogConfig {
  id: string;
  release: string;
  before: string;
  channel: "nightly" | "stable";
  tone?: StageTone;
  score?: string;
  segments: ChangelogSegment[];
}

export function productChangelog({ id, release, before, tone = "frost", score, segments }: ProductChangelogConfig) {
  const symbols = `footage/${id}/symbols`;
  const shots = segments.flatMap(seg => {
    if ("kind" in seg) {
      return [{ frames: Math.round(seg.length * canvas.fps), content: <StillPair {...{ seg, before, release }} /> }];
    }
    const play = Math.round(seg.length * canvas.fps / rateOf(seg));
    const place = comparisonBox(seg);
    const versions = [
      { clip: seg.before, after: false, version: seg.beforeVersion ?? before },
      { clip: seg.after, after: true, version: seg.afterVersion ?? release },
    ];
    return versions.flatMap(({ clip, after, version }) => clip ? [{
      frames: timing.holdIn + play + timing.holdOut,
      content: (
        <AbsoluteFill>
          <div style={{ position: "absolute", top: 54, alignSelf: "center" }}>
            <Headline text={seg.title} size={seg.title.length > 46 ? 58 : 72} />
          </div>
          <WindowFrame {...{ clip, seg, play, place, after, version, symbols, tone }} />
        </AbsoluteFill>
      ),
    }] : []);
  });
  return launchFilm(release, shots, score);
}
