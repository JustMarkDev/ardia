import type { CSSProperties } from "react";
import { Easing, Img, interpolate, OffthreadVideo, Sequence, staticFile, useCurrentFrame } from "remotion";
import { clamp } from "../design/motion";
import { accent, canvas, font, radius, stages, timing, type StageTone } from "../design/tokens";
import type { Clip, Event, Pointer, Segment } from "../templates/types";
import { AlertReplica, CalloutToast, ClickRipples, FocusGlow, KeycapBadge, MenuReplica, NoteTag, NotificationBanner, OverlayWindow, PageGoneCover, WindowGoneCover } from "./Annotations";

const CURSOR_PT_W = 112 / 2.72;
const CURSOR_PT_H = 160 / 2.72;
const CURSOR_HOT_X = 20 / 2.72;
const CURSOR_HOT_Y = 20 / 2.72;
const HELD_RATE = 0.0001;

export type FrameBox = { left: number; top: number; w: number; h: number };

export function rateOf(seg: Segment) {
  return seg.rate ?? 1;
}

export function pointerAt(events: Event[], t: number): Pointer {
  let at: Event | null = null;
  let pressed = false;
  for (const e of events) {
    if (e.t > t) {
      break;
    }
    if (e.hide) {
      at = null;
    } else if (e.x !== undefined && e.y !== undefined) {
      at = e;
    }
    if (e.down) {
      pressed = true;
    }
    if (e.up) {
      pressed = false;
    }
  }
  return at ? { x: at.x ?? 0, y: at.y ?? 0, pressed } : null;
}

export function useClipTime(clip: Clip, seg: Segment, play: number) {
  const frame = useCurrentFrame();
  return clip.inS + interpolate(frame, [timing.holdIn, timing.holdIn + play], [0, (play / canvas.fps) * rateOf(seg)], clamp);
}

export function ComparisonLabel({ after, version, rate = 1 }: { after: boolean; version: string; rate?: number }) {
  return (
    <div style={{
      position: "absolute", top: "calc(100% + 20px)", left: "50%", transform: "translateX(-50%)",
      display: "flex", gap: 22, alignItems: "baseline", whiteSpace: "nowrap", color: accent.spruce,
    }}>
      <span style={{ fontFamily: font.sans, fontSize: 60, lineHeight: 1, fontWeight: 640, letterSpacing: "-0.035em" }}>
        {after ? "After" : "Before"}
      </span>
      <span style={{ fontFamily: font.mono, fontSize: 22, fontWeight: 480 }}>
        {version}{rate !== 1 && ` · ${rate}× speed`}
      </span>
    </div>
  );
}

export function WindowFrame({
  clip,
  seg,
  play,
  place,
  after,
  version,
  symbols,
  tone,
}: {
  clip: Clip;
  seg: Segment;
  play: number;
  place: FrameBox;
  after: boolean;
  version: string;
  symbols: string;
  tone: StageTone;
}) {
  const palette = stages[tone];
  const t = useClipTime(clip, seg, play);
  const rate = rateOf(seg);
  const zoomed = seg.zoom ? interpolate(t - clip.inS, [seg.zoom.from, seg.zoom.to], [0, 1], { ...clamp, easing: Easing.inOut(Easing.cubic) }) : 0;
  const camAt = (i: number) => seg.cam[i]! + ((seg.zoom?.cam[i] ?? seg.cam[i]!) - seg.cam[i]!) * zoomed;
  const [cx, cy, cw] = [camAt(0), camAt(1), camAt(2)];
  const k = place.w / cw;
  const logicalW = clip.w / clip.scale;
  const logicalH = clip.h / clip.scale;
  const p = seg.cursor === false ? null : pointerAt(clip.events, t);
  const mediaStyle: CSSProperties = {
    position: "absolute",
    left: 0,
    top: 0,
    width: logicalW,
    height: logicalH,
    maxWidth: "none",
  };
  const video = clip.file ? (
    <OffthreadVideo
      src={staticFile(clip.file)}
      trimBefore={Math.round(clip.inS * canvas.fps)}
      trimAfter={Math.round(clip.outS * canvas.fps) + 2}
      muted
      playbackRate={rate}
      style={mediaStyle}
    />
  ) : null;
  const heldAt = (frameIndex: number) =>
    clip.file ? <OffthreadVideo src={staticFile(clip.file)} trimBefore={frameIndex} muted playbackRate={HELD_RATE} style={mediaStyle} /> : null;
  const gone = clip.gone;

  return (
    <div
      style={{
        position: "absolute",
        left: place.left,
        top: place.top,
        width: place.w,
        height: place.h,
        overflow: "visible",
        borderRadius: radius.frame,
        background: palette.surface,
        boxShadow: palette.frameShadow,
      }}
    >
      <div style={{ position: "absolute", inset: 0, borderRadius: "inherit", overflow: "hidden" }}>
        <div
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            width: logicalW,
            height: logicalH,
            transform: `translate3d(${-cx * k}px, ${-cy * k}px, 0) scale(${k})`,
            transformOrigin: "0 0",
          }}
        >
          {video ? (
            <>
              <Sequence durationInFrames={timing.holdIn} layout="none">
                {heldAt(Math.round(clip.inS * canvas.fps))}
              </Sequence>
              <Sequence from={timing.holdIn} durationInFrames={play} layout="none">
                {video}
              </Sequence>
              <Sequence from={timing.holdIn + play} layout="none">
                {heldAt(Math.round(clip.inS * canvas.fps + (play - 1) * rate))}
              </Sequence>
            </>
          ) : (
            <Img src={staticFile(clip.still ?? "")} style={{ ...mediaStyle, imageRendering: "auto" }} />
          )}
          {(clip.overlays ?? []).map((o) => (
            <OverlayWindow key={o.file} overlay={o} clip={clip} play={play} rate={rate} />
          ))}
          {(clip.dialogs ?? []).map((d) => (
            <AlertReplica key={`${d.t}`} dialog={d} t={t} />
          ))}
          {clip.highlights ? <FocusGlow highlights={clip.highlights} t={t} /> : null}
          {seg.ripple ? <ClickRipples events={clip.events} t={t} /> : null}
          {(clip.notes ?? []).map((n) => (
            <NoteTag key={`${n.t}`} note={n} t={t} />
          ))}
          {(clip.menus ?? []).map((m) => (
            <MenuReplica key={`${m.t}`} menu={m} t={t} p={p} symbols={symbols} />
          ))}
          {p && !(gone && t >= gone.t) && (
            <div style={{
              position: "absolute", left: p.x, top: p.y, width: 56, height: 56, borderRadius: "50%",
              transform: `translate(-50%, -50%) scale(${p.pressed ? 0.82 : 1})`,
              background: `radial-gradient(circle, transparent 45%, ${accent.frost}44 98%)`,
              boxShadow: `inset 1px 1px 2px ${stages.frost.surfaceElevated}, 0 0 24px ${accent.solstice}66`,
            }} />
          )}
          {p && !(gone && t >= gone.t) ? (
            <Img
              src={staticFile("brand/cursor-arrow.png")}
              style={{
                position: "absolute",
                left: p.x - CURSOR_HOT_X,
                top: p.y - CURSOR_HOT_Y,
                width: CURSOR_PT_W,
                height: CURSOR_PT_H,
                transform: `scale(${p.pressed ? 0.86 : 1})`,
                transformOrigin: `${(CURSOR_HOT_X / CURSOR_PT_W) * 100}% ${(CURSOR_HOT_Y / CURSOR_PT_H) * 100}%`,
              }}
            />
          ) : null}
        </div>
        {(clip.banners ?? []).map((b) => (
          <NotificationBanner key={`${b.t}`} banner={b} t={t} />
        ))}
        {gone ? "reopen" in gone ? <WindowGoneCover gone={gone} t={t} tone={tone} /> : <PageGoneCover gone={gone} t={t} tone={tone} /> : null}
        {clip.callouts ? <CalloutToast callouts={clip.callouts} t={t} width={place.w} height={place.h} /> : null}
        <KeycapBadge events={clip.events} t={t} right={place.w - 20} top={place.h - 20} tone={tone} />
      </div>
      <ComparisonLabel after={after} version={version} rate={rate} />
    </div>
  );
}
