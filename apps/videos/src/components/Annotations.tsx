import type { CSSProperties } from "react";
import { AbsoluteFill, Easing, Freeze, Img, interpolate, OffthreadVideo, Sequence, staticFile } from "remotion";
import { clamp, expoOut, shownBetween } from "../design/motion";
import { accent, canvas, font, radius, stages, timing, type StageTone } from "../design/tokens";
import type { Banner, Callout, Clip, Dialog, Event, Highlight, Menu, MenuGeometry, MenuItem, Note, Overlay, PageGone, Pointer, WindowGone } from "../templates/types";

const DOT_TONE = {
  good: accent.resolved,
  bad: accent.alert,
  plain: accent.frost,
} as const;

const RIPPLE = { life: 0.48, from: 6, to: 34, hold: 16 };

export function CalloutToast({ callouts, t, width, height }: { callouts: Callout[]; t: number; width: number; height: number }) {
  const live = callouts.filter((c) => t >= c.t && (c.until === undefined || t < c.until + 0.18));
  const current = live[live.length - 1];
  if (!current) {
    return null;
  }
  const age = t - current.t;
  const fadeOut = current.until === undefined ? 1 : interpolate(t, [current.until, current.until + 0.18], [1, 0], clamp);
  const opacity = interpolate(age, [0, 0.12], [0, 1], clamp) * fadeOut;
  const lift = interpolate(age, [0, 0.22], [10, 0], { ...clamp, easing: expoOut });
  const dotColor = DOT_TONE[current.tone ?? "plain"];
  const textSize = Math.round(Math.min(24, Math.max(18, width / 38)));
  return (
    <div
      style={{
        position: "absolute",
        left: width / 2,
        top: current.place === "top" ? 24 + lift : height - 26 + lift,
        transform: current.place === "top" ? "translate(-50%, 0)" : "translate(-50%, -100%)",
        opacity,
        display: "flex",
        alignItems: "center",
        gap: Math.round(textSize * 0.45),
        padding: `${Math.round(textSize * 0.42)}px ${Math.round(textSize * 0.75)}px`,
        borderRadius: radius.pill,
        background: "rgba(15, 24, 35, 0.88)",
        boxShadow: "0 14px 36px rgba(0, 0, 0, 0.28), inset 0 0 0 1px rgba(242, 246, 250, 0.14)",
        color: "#F2F6FA",
        fontFamily: font.sans,
        fontWeight: 560,
        letterSpacing: "-0.012em",
        fontSize: textSize,
        lineHeight: 1.1,
        whiteSpace: "nowrap",
      }}
    >
      <div style={{ width: Math.round(textSize * 0.36), height: Math.round(textSize * 0.36), borderRadius: "50%", background: dotColor, flex: "none" }} />
      {current.text}
    </div>
  );
}

export function KeycapBadge({ events, t, right, top, tone }: { events: Event[]; t: number; right: number; top: number; tone: StageTone }) {
  const shown = events.filter((e) => e.mark && t >= e.t && t < e.t + 1.25);
  if (!shown.length) {
    return null;
  }
  const latest = shown[shown.length - 1]!;
  const age = t - latest.t;
  const opacity = interpolate(age, [0, 0.1, 1.05, 1.25], [0, 1, 1, 0], clamp);
  const lift = interpolate(age, [0, 0.18], [6, 0], { ...clamp, easing: expoOut });
  const palette = stages[tone];
  return (
    <div
      style={{
        position: "absolute",
        left: right,
        top: top + lift,
        transform: "translate(-100%, -100%)",
        opacity,
        padding: "8px 14px",
        borderRadius: radius.keycap,
        background: palette.keycapBg,
        color: palette.keycapFg,
        boxShadow: "0 8px 20px rgba(15, 24, 35, 0.22)",
        fontFamily: font.mono,
        fontWeight: 540,
        fontSize: 30,
        lineHeight: 1,
        whiteSpace: "nowrap",
      }}
    >
      {latest.mark}
    </div>
  );
}

export function FocusGlow({ highlights, t }: { highlights: Highlight[]; t: number }) {
  return (
    <>
      {highlights.map((h) => {
        const opacity = interpolate(t, [h.t - 0.05, h.t + 0.08, h.until, h.until + 0.22], [0, 1, 1, 0], clamp);
        if (opacity <= 0) {
          return null;
        }
        return (
          <div
            key={`${h.t}`}
            style={{
              position: "absolute",
              left: h.x - h.w * .45,
              top: h.y - h.h * .75,
              width: h.w * 1.9,
              height: h.h * 2.5,
              opacity,
              background: `radial-gradient(ellipse closest-side, ${accent.solstice}50, ${accent.solstice}22 54%, transparent)`,
            }}
          />
        );
      })}
    </>
  );
}

export function ClickRipples({ events, t }: { events: Event[]; t: number }) {
  const rings: { x: number; y: number; age: number; at: number }[] = [];
  let x: number | null = null;
  let y: number | null = null;
  let held: number | null = null;
  for (const e of events) {
    if (e.t > t) {
      break;
    }
    if (e.x !== undefined && e.y !== undefined) {
      x = e.x;
      y = e.y;
    }
    if (e.down) {
      held = e.t;
    }
    if (e.up) {
      held = null;
    }
    if (e.down && x !== null && y !== null && t - e.t < RIPPLE.life) {
      rings.push({ x, y, age: t - e.t, at: e.t });
    }
  }
  const hold = held !== null && x !== null && y !== null && t - held > 0.18 ? { x, y, grow: interpolate(t - held, [0.18, 0.32], [0, 1], clamp) } : null;
  return (
    <>
      {hold ? (
        <div
          style={{
            position: "absolute",
            left: hold.x - RIPPLE.hold,
            top: hold.y - RIPPLE.hold,
            width: RIPPLE.hold * 2,
            height: RIPPLE.hold * 2,
            borderRadius: "50%",
            background: "rgba(74, 131, 176, 0.24)",
            border: `2px solid ${accent.glacier}`,
            boxSizing: "border-box",
            opacity: hold.grow,
            transform: `scale(${0.65 + 0.35 * hold.grow})`,
          }}
        />
      ) : null}
      {rings.map((r) => {
        const u = r.age / RIPPLE.life;
        const size = interpolate(u, [0, 1], [RIPPLE.from, RIPPLE.to], { ...clamp, easing: Easing.out(Easing.cubic) });
        return (
          <div
            key={`${r.at}`}
            style={{
              position: "absolute",
              left: r.x - size,
              top: r.y - size,
              width: size * 2,
              height: size * 2,
              borderRadius: "50%",
              border: `2px solid ${accent.glacier}`,
              background: "rgba(74, 131, 176, 0.14)",
              opacity: 1 - u,
              boxSizing: "border-box",
            }}
          />
        );
      })}
    </>
  );
}

const ALERT = { w: 260, radius: 24, pad: 20, icon: 64, title: 13, body: 11, button: 28, gap: 8 };

export function AlertReplica({ dialog, t }: { dialog: Dialog; t: number }) {
  const opacity = shownBetween(t, dialog.t, dialog.until);
  if (opacity <= 0) {
    return null;
  }
  const rise = interpolate(t, [dialog.t, dialog.t + 0.22], [0.95, 1], { ...clamp, easing: expoOut });
  const pressed = t >= dialog.press && t < dialog.press + 0.12;
  const button = (primary: boolean): CSSProperties => ({
    height: ALERT.button,
    borderRadius: ALERT.button / 2,
    display: "flex",
    alignItems: "center",
    justifyContent: "center",
    fontSize: ALERT.title,
    fontWeight: primary ? 600 : 500,
    color: primary ? "#FFFFFF" : "rgba(0,0,0,0.85)",
    background: primary ? (pressed ? "#0062D6" : "#0A84FF") : "rgba(0,0,0,0.07)",
  });
  return (
    <div
      style={{
        position: "absolute",
        left: dialog.x - ALERT.w / 2,
        top: dialog.y,
        width: ALERT.w,
        boxSizing: "border-box",
        padding: ALERT.pad,
        borderRadius: ALERT.radius,
        opacity,
        transform: `scale(${rise})`,
        transformOrigin: "50% 0%",
        background: "rgba(246, 248, 250, 0.97)",
        boxShadow: "0 14px 44px rgba(0,0,0,0.26), 0 0 0 0.5px rgba(0,0,0,0.14)",
        fontFamily: '-apple-system, "SF Pro Text", system-ui, sans-serif',
        color: "rgba(0,0,0,0.86)",
        textAlign: "center",
      }}
    >
      {dialog.icon === false ? null : <Img src={staticFile("brand/app-icon.png")} style={{ width: ALERT.icon, height: ALERT.icon, display: "block", margin: "0 auto 10px" }} />}
      <div style={{ fontSize: ALERT.title, fontWeight: 700, lineHeight: 1.3 }}>{dialog.title}</div>
      <div style={{ marginTop: 6, fontSize: ALERT.body, lineHeight: 1.35, color: "rgba(0,0,0,0.7)" }}>{dialog.message}</div>
      {dialog.suppression ? (
        <div style={{ marginTop: 12, display: "flex", alignItems: "center", gap: 6, fontSize: ALERT.body, textAlign: "left" }}>
          <div style={{ width: 14, height: 14, borderRadius: 4, background: "#FFFFFF", boxShadow: "inset 0 0 0 0.75px rgba(0,0,0,0.3)" }} />
          {dialog.suppression}
        </div>
      ) : null}
      <div style={{ marginTop: 14, display: "flex", flexDirection: "column", gap: ALERT.gap }}>
        <div style={button(true)}>{dialog.confirmTitle}</div>
        <div style={button(false)}>{dialog.cancelTitle}</div>
      </div>
    </div>
  );
}

export function PageGoneCover({ gone, t, tone }: { gone: PageGone; t: number; tone: StageTone }) {
  const opacity = interpolate(t, [gone.t, gone.t + 0.06], [0, 1], clamp);
  if (opacity <= 0) {
    return null;
  }
  const palette = stages[tone];
  return (
    <AbsoluteFill style={{ opacity, background: palette.surface, alignItems: "center", justifyContent: "center" }}>
      <div style={{ fontFamily: font.sans, fontSize: 22, fontWeight: 560, color: palette.inkMuted }}>{gone.text}</div>
    </AbsoluteFill>
  );
}

export function NoteTag({ note, t }: { note: Note; t: number }) {
  const opacity = shownBetween(t, note.t, note.until);
  if (opacity <= 0) {
    return null;
  }
  return (
    <div
      style={{
        position: "absolute",
        left: note.x + 16,
        top: note.y + 8,
        opacity,
        fontFamily: font.sans,
        fontSize: 13,
        fontWeight: 560,
        color: "#F2F6FA",
        background: "rgba(15, 24, 35, 0.88)",
        boxShadow: "0 8px 20px rgba(0,0,0,0.22), inset 0 0 0 1px rgba(242,246,250,0.12)",
        padding: "5px 10px",
        borderRadius: radius.pill,
        whiteSpace: "nowrap",
      }}
    >
      {note.text}
    </div>
  );
}

export function OverlayWindow({ overlay, clip, play, rate }: { overlay: Overlay; clip: Clip; play: number; rate: number }) {
  const from = timing.holdIn + Math.round((Math.max(0, overlay.t - clip.inS) / rate) * canvas.fps);
  const end =
    overlay.until === undefined
      ? timing.holdIn + play
      : Math.min(timing.holdIn + play, timing.holdIn + Math.round((Math.max(0, overlay.until - clip.inS) / rate) * canvas.fps));
  const shown = end - from;
  if (shown <= 0) {
    return null;
  }
  const video = (
    <OffthreadVideo
      src={staticFile(overlay.file)}
      trimBefore={Math.round(Math.max(0, clip.inS - overlay.t) * canvas.fps)}
      muted
      playbackRate={rate}
      style={{ width: "100%", height: "100%" }}
    />
  );
  const frameStyle: CSSProperties = {
    position: "absolute",
    left: overlay.x,
    top: overlay.y,
    width: overlay.w,
    height: overlay.h,
    borderRadius: 12,
    overflow: "hidden",
    boxShadow: "0 18px 40px rgba(0,0,0,0.28), 0 0 0 1px rgba(0,0,0,0.12)",
  };
  return (
    <>
      <Sequence from={from} durationInFrames={shown} layout="none">
        <div style={frameStyle}>{video}</div>
      </Sequence>
      {overlay.until === undefined ? (
        <Sequence from={from + shown} layout="none">
          <div style={frameStyle}>
            <Freeze frame={shown - 1}>{video}</Freeze>
          </div>
        </Sequence>
      ) : null}
    </>
  );
}

export function NotificationBanner({ banner, t }: { banner: Banner; t: number }) {
  if (t < banner.t) {
    return null;
  }
  const k = interpolate(t, [banner.t, banner.t + 0.34], [0, 1], { ...clamp, easing: expoOut });
  const chip = interpolate(t, [banner.t + 0.42, banner.t + 0.65], [0, 1], clamp);
  return (
    <div style={{ position: "absolute", right: 18, top: 18, width: 392, opacity: k, transform: `translateX(${(1 - k) * 44}px)` }}>
      <div
        style={{
          display: "flex",
          gap: 12,
          alignItems: "flex-start",
          padding: 14,
          borderRadius: 22,
          background: "rgba(246, 248, 250, 0.96)",
          boxShadow: "0 16px 44px rgba(0,0,0,0.24), 0 0 0 0.5px rgba(0,0,0,0.14)",
          fontFamily: '-apple-system, "SF Pro Text", system-ui, sans-serif',
          color: "rgba(0,0,0,0.85)",
        }}
      >
        <Img src={staticFile("brand/app-icon.png")} style={{ width: 40, height: 40, flex: "none" }} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ display: "flex", justifyContent: "space-between", fontSize: 15, fontWeight: 700, lineHeight: 1.3 }}>
            <span>{banner.title}</span>
            <span style={{ fontSize: 13, fontWeight: 400, color: "rgba(0,0,0,0.45)" }}>now</span>
          </div>
          <div style={{ fontSize: 14, fontWeight: 600, lineHeight: 1.3 }}>{banner.subtitle}</div>
          <div style={{ fontSize: 14, lineHeight: 1.35, color: "rgba(0,0,0,0.75)" }}>{banner.body}</div>
        </div>
      </div>
      <div style={{ display: "flex", justifyContent: "flex-end", marginTop: 10, opacity: chip }}>
        <div
          style={{
            fontFamily: font.sans,
            fontSize: 18,
            fontWeight: 560,
            color: "#F2F6FA",
            background: banner.silent ? accent.glacier : "#0F1823",
            padding: "7px 14px",
            borderRadius: radius.pill,
          }}
        >
          {banner.silent ? "No sound" : "Plays the alert sound"}
        </div>
      </div>
    </div>
  );
}

const MENU_LOOK = {
  radius: 12,
  font: 13,
  gutter: 20,
  icon: 16,
  iconGap: 6,
  highlightInset: 5,
  highlightRadius: 6,
  background: "rgba(38, 42, 48, 0.96)",
  text: "rgba(255, 255, 255, 0.90)",
  highlight: "#0A64D8",
};

function rowsOf(items: MenuItem[], top: number, g: MenuGeometry) {
  let y = top + g.pad;
  return items.map((item) => {
    const h = item.separator ? g.separator : g.row;
    const row = { item, y, h };
    y += h;
    return row;
  });
}

function heightOf(items: MenuItem[], g: MenuGeometry) {
  return g.pad * 2 + items.reduce((sum, i) => sum + (i.separator ? g.separator : g.row), 0);
}

function inside(p: Pointer, x: number, y: number, w: number, h: number) {
  return !!p && p.x >= x && p.x < x + w && p.y >= y && p.y < y + h;
}

function MenuColumn({ items, x, y, width, g, hot, symbols }: { items: MenuItem[]; x: number; y: number; width: number; g: MenuGeometry; hot: MenuItem | null; symbols: string }) {
  const rows = rowsOf(items, y, g);
  return (
    <div
      style={{
        position: "absolute",
        left: x,
        top: y,
        width,
        height: heightOf(items, g),
        borderRadius: MENU_LOOK.radius,
        background: MENU_LOOK.background,
        boxShadow: "0 10px 30px rgba(0,0,0,0.42), 0 0 0 0.5px rgba(255,255,255,0.16)",
        fontFamily: '-apple-system, "SF Pro Text", system-ui, sans-serif',
        fontSize: MENU_LOOK.font,
        color: MENU_LOOK.text,
      }}
    >
      {rows.map(({ item, y: ry, h }, i) =>
        item.separator ? (
          <div key={i} style={{ position: "absolute", left: 10, right: 10, top: ry - y + h / 2, height: 1, background: "rgba(255,255,255,0.14)" }} />
        ) : (
          <div
            key={i}
            style={{
              position: "absolute",
              left: MENU_LOOK.highlightInset,
              right: MENU_LOOK.highlightInset,
              top: ry - y,
              height: h,
              borderRadius: MENU_LOOK.highlightRadius,
              background: hot === item ? MENU_LOOK.highlight : "transparent",
              color: hot === item ? "#FFFFFF" : MENU_LOOK.text,
              display: "flex",
              alignItems: "center",
            }}
          >
            <div style={{ width: MENU_LOOK.gutter - MENU_LOOK.highlightInset, textAlign: "center", fontSize: 11, fontWeight: 600 }}>{item.checked ? "✓" : ""}</div>
            {item.symbol ? <Img src={staticFile(`${symbols}/${item.symbol}.png`)} style={{ width: MENU_LOOK.icon, height: MENU_LOOK.icon, marginRight: MENU_LOOK.iconGap }} /> : null}
            <div style={{ flex: 1, whiteSpace: "nowrap" }}>{item.title}</div>
            {item.children ? <div style={{ paddingRight: 8, fontSize: 12, opacity: 0.7 }}>›</div> : null}
          </div>
        ),
      )}
    </div>
  );
}

export function MenuReplica({ menu, t, p, symbols }: { menu: Menu; t: number; p: Pointer; symbols: string }) {
  if (t < menu.t || t > menu.until + 0.2) {
    return null;
  }
  const g = menu.geometry;
  const opacity = interpolate(t, [menu.t, menu.t + 0.05, menu.until + 0.05, menu.until + 0.2], [0, 1, 1, 0], clamp);
  const parent = menu.items.find((i) => i.children) ?? null;
  const children = parent?.children ?? [];
  const subOpen = menu.sub !== null && t >= menu.sub;
  const hotIn = (items: MenuItem[], x: number, top: number, width: number) =>
    rowsOf(items, top, g).find(({ item, y, h }) => !item.separator && inside(p, x, y, width, h))?.item ?? null;
  const subHot = subOpen ? hotIn(children, g.subX, g.subY, g.subWidth) : null;
  const mainHot = subOpen ? parent : hotIn(menu.items, g.x, g.y, g.width);
  return (
    <div style={{ position: "absolute", inset: 0, opacity }}>
      <MenuColumn items={menu.items} x={g.x} y={g.y} width={g.width} g={g} hot={mainHot} symbols={symbols} />
      {subOpen ? <MenuColumn items={children} x={g.subX} y={g.subY} width={g.subWidth} g={g} hot={subHot} symbols={symbols} /> : null}
    </div>
  );
}

export function WindowGoneCover({ gone, t, tone }: { gone: WindowGone; t: number; tone: StageTone }) {
  const opacity = shownBetween(t, gone.t, gone.until);
  if (opacity <= 0) {
    return null;
  }
  const palette = stages[tone];
  const asking = interpolate(t, [gone.reopen - 0.9, gone.reopen - 0.7], [0, 1], clamp);
  const glide = interpolate(t, [gone.reopen - 0.9, gone.reopen - 0.1], [0, 1], { ...clamp, easing: Easing.inOut(Easing.cubic) });
  const pressed = t >= gone.reopen - 0.08 && t < gone.reopen + 0.06;
  const bounce = interpolate(t, [gone.reopen, gone.reopen + 0.18, gone.reopen + 0.36], [0, -12, 0], clamp);
  return (
    <AbsoluteFill style={{ opacity, background: palette.surface, alignItems: "center", justifyContent: "center" }}>
      <div style={{ fontFamily: font.sans, fontSize: 22, fontWeight: 520, color: palette.inkMuted }}>No window open</div>
      <div style={{ position: "relative", marginTop: 28, width: 136, height: 136 }}>
        <Img src={staticFile("brand/app-icon.png")} style={{ width: 136, height: 136, transform: `translateY(${bounce}px)` }} />
        <Img
          src={staticFile("brand/cursor-arrow.png")}
          style={{
            position: "absolute",
            left: 88 + (1 - glide) * 140,
            top: 84 + (1 - glide) * 64,
            width: 36,
            height: 52,
            opacity: asking,
            transform: `scale(${pressed ? 0.86 : 1})`,
            transformOrigin: "16% 10%",
          }}
        />
      </div>
      <div style={{ marginTop: 24, fontFamily: font.sans, fontSize: 19, fontWeight: 560, color: palette.ink, opacity: asking }}>Click the Dock icon</div>
    </AbsoluteFill>
  );
}
