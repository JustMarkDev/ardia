import system from "./system.json";

export type StageTone = "frost" | "alpine";

export interface StagePalette {
  ground: string;
  groundGlow: string;
  surface: string;
  surfaceElevated: string;
  ink: string;
  inkMuted: string;
  hairline: string;
  frameShadow: string;
  keycapBg: string;
  keycapFg: string;
  trackBg: string;
}

export const stages: Record<StageTone, StagePalette> = {
  frost: {
    ground: "#F2F6FA",
    groundGlow: "radial-gradient(1200px 760px at 72% 14%, rgba(196, 220, 242, 0.56), rgba(242, 246, 250, 0) 68%)",
    surface: "#E6EEF6",
    surfaceElevated: "#FFFFFF",
    ink: "#0F1823",
    inkMuted: "#4C5D70",
    hairline: "rgba(15, 24, 35, 0.10)",
    frameShadow: "0 36px 84px rgba(15, 24, 35, 0.16), 0 8px 22px rgba(15, 24, 35, 0.07), 0 0 0 1px rgba(15, 24, 35, 0.09)",
    keycapBg: "#0F1823",
    keycapFg: "#F2F6FA",
    trackBg: "rgba(15, 24, 35, 0.12)",
  },
  alpine: {
    ground: "#0A111A",
    groundGlow: "radial-gradient(1200px 760px at 72% 16%, rgba(36, 82, 114, 0.36), rgba(10, 17, 26, 0) 68%)",
    surface: "#121C29",
    surfaceElevated: "#182536",
    ink: "#F2F6FA",
    inkMuted: "#8FA4BA",
    hairline: "rgba(242, 246, 250, 0.11)",
    frameShadow: "0 40px 92px rgba(0, 0, 0, 0.56), 0 10px 26px rgba(0, 0, 0, 0.30), 0 0 0 1px rgba(242, 246, 250, 0.11)",
    keycapBg: "#1D2C3E",
    keycapFg: "#F2F6FA",
    trackBg: "rgba(242, 246, 250, 0.16)",
  },
};

export const accent = system.accent;

export const font = {
  sans: `"${system.faces.sans.family}", -apple-system, "Helvetica Neue", sans-serif`,
  mono: `"${system.faces.mono.family}", ui-monospace, "SF Mono", monospace`,
} as const;

export const typeScale = {
  display: {
    fontFamily: font.sans,
    fontSize: 112,
    fontWeight: 720,
    letterSpacing: "-0.032em",
    lineHeight: 0.98,
  },
} as const;

export const canvas = system.canvas;

export const radius = system.radius;

export const timing = {
  holdIn: Math.round(0.28 * canvas.fps),
  holdOut: Math.round(0.58 * canvas.fps),
  closer: Math.round(2.4 * canvas.fps),
} as const;

export const light = {
  paper: "#fcfaf7",
  sky: "radial-gradient(ellipse at 5% 88%, #e2ddea 0%, transparent 53%), radial-gradient(ellipse at 94% 16%, #f9e5de 0%, transparent 48%), radial-gradient(ellipse at 80% 98%, #f5eeda 0%, transparent 52%)",
  shadow: "0 55px 110px -42px rgba(53, 38, 56, 0.32), 0 12px 32px -12px rgba(53, 38, 56, 0.14)",
} as const;
