import { useState, type ComponentProps, type ReactNode } from "react";
import type { StyleProp, ViewProps, ViewStyle } from "react-native";
import { usePreferences } from "../../state/settings/store";
import { GlassGroup, glassGroupIsNative, SystemGlass, systemGlassIsNative } from "../../platform/systemGlass";
import { barGlassDarkOverride, barGlassTint, barUsesSystemGlass, inkOnGlass, type PlusTint } from "./barGlassRules";
import { useBarTint } from "./barTint";
import { ChromeSurface, floatingBarLayout, SurfaceInkProvider, useDesign, useTheme } from "../ui";

export const BAR_GLASS_MERGE = Math.min(12, floatingBarLayout.gap);

export const barMergeTravel = (progress: number, reduceMotion = false) => {
  "worklet";
  if (reduceMotion) return 0;
  return Math.min(Math.max(progress, 0), 1) * (floatingBarLayout.control + floatingBarLayout.gap);
};

export function useBarSystemGlass() {
  const design = useDesign();
  const interfaceStyle = usePreferences((p) => p.interfaceStyle);
  const clarity = usePreferences((p) => p.glassClarity);
  return barUsesSystemGlass(systemGlassIsNative(), design, interfaceStyle, clarity);
}

export const usePlusTint = (incognito: boolean, dark?: boolean): PlusTint => {
  const native = useBarSystemGlass();
  return useBarTint("plus", incognito, native ? undefined : dark);
};

type BarGlassProps = Omit<ComponentProps<typeof ChromeSurface>, "children" | "glassTint"> & {
  tint?: string | null;
  followsPage?: boolean;
  children?: ReactNode;
};

export function BarGlass({ tint, followsPage, ...props }: BarGlassProps) {
  const theme = useTheme();
  const native = useBarSystemGlass();
  const barMatchesPage = usePreferences((p) => p.barMatchesPage);
  const [glassDark, setGlassDark] = useState<boolean | null>(null);
  const incognito = props.incognito ?? false;
  const side = useBarTint("side", incognito, native ? undefined : props.dark);
  const glassTint = tint === undefined ? side.glass : tint;
  if (!native) return <ChromeSurface {...props} glassTint={glassTint} />;
  const lockedDark = barGlassDarkOverride(incognito, followsPage ?? barMatchesPage, props.dark, theme.dark);
  return (
    <SystemGlass
      testID={props.testID}
      collapsable={false}
      style={props.style}
      interactive={props.interactive ?? true}
      incognito={incognito}
      dark={lockedDark}
      tint={barGlassTint(incognito, glassTint)}
      shown={props.shown ?? true}
      shownMs={props.shownMs ?? 0}
      onInkChange={(event) => setGlassDark(event.nativeEvent.dark)}
    >
      <SurfaceInkProvider dark={inkOnGlass(incognito, glassDark, props.dark ?? theme.dark, lockedDark)}>{props.children}</SurfaceInkProvider>
    </SystemGlass>
  );
}

export function useBarGlassGroup() {
  return useBarSystemGlass() && glassGroupIsNative();
}

export function BarGlassGroup({ incognito = false, dark, followsPageEdge = false, followsPage, style, onLayout, children }: { incognito?: boolean; dark?: boolean; followsPageEdge?: boolean; followsPage?: boolean; style?: StyleProp<ViewStyle>; onLayout?: ViewProps["onLayout"]; children: ReactNode }) {
  const theme = useTheme();
  const barMatchesPage = usePreferences((p) => p.barMatchesPage);
  const native = useBarGlassGroup();
  if (!native) return <>{children}</>;
  const lockedDark = barGlassDarkOverride(incognito, followsPage ?? barMatchesPage, dark, theme.dark);
  return (
    <GlassGroup testID="barGlassGroup" collapsable={false} spacing={BAR_GLASS_MERGE} incognito={incognito} dark={lockedDark} followsPageEdge={followsPageEdge} style={style} onLayout={onLayout}>
      {children}
    </GlassGroup>
  );
}
