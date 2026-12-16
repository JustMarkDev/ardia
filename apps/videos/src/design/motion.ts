import { Easing, interpolate } from "remotion";

export const clamp = {
  extrapolateLeft: "clamp",
  extrapolateRight: "clamp",
} as const;

export const expoOut = Easing.bezier(0.22, 1, 0.36, 1);
export const smoothInOut = Easing.bezier(0.65, 0, 0.35, 1);

export function shownBetween(t: number, from: number, until: number | undefined) {
  if (t < from) {
    return 0;
  }
  const enter = interpolate(t, [from, from + 0.08], [0, 1], clamp);
  return until === undefined ? enter : enter * interpolate(t, [until, until + 0.16], [1, 0], clamp);
}
