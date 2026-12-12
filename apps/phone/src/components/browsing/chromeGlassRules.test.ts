import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { compositeOver, inkContrastOverGray, PLATE_INK, READABLE_GLYPH, READABLE_TEXT } from "../../lib/readableInk.ts";
import { barGlassDarkOverride, barGlassTint, barTintFor, barUsesSystemGlass, INCOGNITO_GLASS_TINT, inkOnGlass, UNTINTED } from "./barGlassRules.ts";
import { CARRIED_FADE_MS, carriedFadeMs, carriedFadesTogether, carriedTravel, chromeUsesSystemGlass, systemGlassRadius } from "./chromeGlassRules.ts";
import { nativePlateShown, plateLatchAfter, plateLatchAfterFade } from "../ui/fadePlate.ts";

const BROWSING_DIR = dirname(fileURLToPath(import.meta.url));

type RenderedNode = { type: unknown; props: Record<string, unknown> };

const transpileCjs = (filePath: string) =>
  ts.transpileModule(readFileSync(filePath, "utf8"), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.React, target: ts.ScriptTarget.ES2022 },
  }).outputText;

const findNodes = (node: unknown, match: (el: RenderedNode) => boolean, out: RenderedNode[] = []): RenderedNode[] => {
  if (!node || typeof node !== "object") return out;
  if (Array.isArray(node)) {
    for (const item of node) findNodes(item, match, out);
    return out;
  }
  const el = node as RenderedNode;
  if (match(el)) out.push(el);
  const children = el.props?.children;
  if (typeof children === "function") {
    findNodes((children as (arg: Record<string, unknown>) => unknown)({ onPress: () => undefined, onLongPress: () => undefined, roles: { label: "#111111" }, chrome: { foreground: "#111111", secondary: "#666666" }, dark: false }), match, out);
  } else {
    findNodes(children, match, out);
  }
  return out;
};

const expandTree = (node: unknown): unknown => {
  if (!node || typeof node !== "object") return node;
  if (Array.isArray(node)) return node.map(expandTree);
  const el = node as RenderedNode;
  if (typeof el.type === "function") return expandTree((el.type as (p: Record<string, unknown>) => unknown)(el.props));
  return { ...el, props: { ...el.props, children: expandTree(el.props.children) } };
};

const contrastOnBackdrop = (veil: string, ink: string, backdrop: string) => {
  const seen = compositeOver(veil, backdrop);
  const gray = (parseInt(seen.slice(1, 3), 16) * 0.2126 + parseInt(seen.slice(3, 5), 16) * 0.7152 + parseInt(seen.slice(5, 7), 16) * 0.0722) / 255;
  return inkContrastOverGray(ink, gray);
};

test("deck, start, Reader, mini player and Duo chrome draw iOS's own glass only at standard clarity in redesigned Glass style", () => {
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "glass"), true);
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "glass", 0.5), true);
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "glass", 0), false, "frosted clarity falls back to ChromeSurface");
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "glass", 0.25), false);
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "glass", 0.8), false);
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "glass", 1), false, "clear clarity falls back to ChromeSurface");
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "classic", 0.5), false, "Classic keeps its solid fills");
  assert.equal(chromeUsesSystemGlass(false, "redesigned", "glass", 0.5), false, "Android and builds without the module keep their drawn glass");
  assert.equal(chromeUsesSystemGlass(true, "material", "glass", 0.5), false, "Material You never draws iOS SystemGlass");
  assert.equal(chromeUsesSystemGlass(true, "original", "glass", 0.5), false);
});

test("a preview of a style shows that style's glass at standard clarity and falls back for custom clarity or Classic", () => {
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "classic", 0.5, "glass"), true, "the Glass picture is glass while Classic is chosen");
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "glass", 0.5, "classic"), false, "the Classic picture is solid while Glass is chosen");
  assert.equal(chromeUsesSystemGlass(true, "redesigned", "glass", 0.2, "glass"), false, "custom clarity falls back in previews too");
  assert.equal(chromeUsesSystemGlass(false, "redesigned", "classic", 0.5, "glass"), false, "Android never uses SystemGlass in previews");
});

test("only rounded rectangles give the glass a radius; circles and capsules use the system's capsule", () => {
  assert.equal(systemGlassRadius("rounded", 14), 14);
  assert.equal(systemGlassRadius("capsule", 24), undefined);
  assert.equal(systemGlassRadius("circle", 24), undefined);
});

test("content carried on glass fades with it, instantly under Reduce Motion unless it asks to keep fading", () => {
  assert.equal(carriedFadeMs(150, false, false), 150);
  assert.equal(carriedFadeMs(undefined, false, false), CARRIED_FADE_MS);
  assert.equal(carriedFadeMs(150, true, false), 0);
  assert.equal(carriedFadeMs(150, true, true), 150);
  assert.equal(carriedFadesTogether(true, true, true, true), true);
  assert.equal(carriedFadesTogether(true, false, true, true), true);
  assert.equal(carriedFadesTogether(true, true, false, true), false);
  assert.equal(carriedFadesTogether(true, true, true, false), false);
  assert.equal(carriedFadesTogether(false, true, true, true), false);
  assert.equal(carriedFadesTogether(true, undefined, true, true), false);
});

test("carried glass travels its full distance while hidden and none once shown", () => {
  assert.equal(carriedTravel(0, 8), 8);
  assert.equal(carriedTravel(1, 8), 0);
  assert.equal(carriedTravel(0.5, 8), 4);
  assert.equal(carriedTravel(-1, 8), 8);
  assert.equal(carriedTravel(2, 8), 0);
});

test("ChromeGlass enforces Incognito WCAG contrast, locks light/dark appearance, falls back on custom clarity/Classic/Android, and preserves tints", () => {
  const chromeGlassPath = resolve(BROWSING_DIR, "ChromeGlass.tsx");
  const code = transpileCjs(chromeGlassPath);
  const baseRequire = createRequire(chromeGlassPath);

  const loadChromeGlass = (
    prefs: { interfaceStyle: "glass" | "classic"; glassClarity: number; barMatchesPage: boolean; barTint?: "bar" | "plus" | "none" },
    options: { native: boolean; design?: "redesigned" | "material" | "original"; themeDark: boolean; reducedMotion?: boolean; profileTint?: string; deferTiming?: boolean; tintScope?: "bar" | "untinted" | null },
  ) => {
    const SystemGlass = Symbol("SystemGlass");
    const ChromeSurface = Symbol("ChromeSurface");
    const SurfaceInkProvider = Symbol("SurfaceInkProvider");
    const AnimatedView = Symbol("Animated.View");
    const effects: (() => (() => void) | void)[] = [];
    const cancelled: unknown[] = [];
    const timingCalls: { to: number; config: Record<string, unknown> }[] = [];
    const pendingTimings: (() => void)[] = [];
    const refs: { current: unknown }[] = [];
    const states: unknown[] = [];
    const sharedValues: { value: unknown }[] = [];
    let refCursor = 0;
    let stateCursor = 0;
    let sharedCursor = 0;
    const ReduceMotion = { System: "system", Always: "always", Never: "never" };
    const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): RenderedNode => ({
      type,
      props: { ...(props ?? {}), ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }) },
    });
    const react = {
      Fragment: Symbol("Fragment"),
      createElement,
      useEffect: (fn: () => (() => void) | void) => {
        effects.push(fn);
      },
      useRef: <T,>(initial: T) => {
        const idx = refCursor++;
        if (!refs[idx]) refs[idx] = { current: initial };
        return refs[idx] as { current: T };
      },
      useState: <T,>(initial: T) => {
        const idx = stateCursor++;
        if (!(idx in states)) states[idx] = initial;
        return [
          states[idx] as T,
          (next: T | ((prev: T) => T)) => {
            states[idx] = typeof next === "function" ? (next as (prev: T) => T)(states[idx] as T) : next;
          },
        ] as const;
      },
    };
    const mocks: Record<string, unknown> = {
      react,
      "react-native": { StyleSheet: { create: <T,>(s: T) => s } },
      "react-native-reanimated": {
        __esModule: true,
        default: { View: AnimatedView },
        cancelAnimation: (v: unknown) => {
          cancelled.push(v);
        },
        Easing: { out: () => () => 0, in: () => () => 0, quad: () => 0 },
        ReduceMotion,
        runOnJS: (fn: unknown) => fn,
        useAnimatedStyle: (fn: () => unknown) => fn(),
        useReducedMotion: () => options.reducedMotion ?? false,
        useSharedValue: <T,>(value: T) => {
          const idx = sharedCursor++;
          if (!sharedValues[idx]) sharedValues[idx] = { value };
          return sharedValues[idx] as { value: T };
        },
        withTiming: (to: number, cfg: Record<string, unknown>, cb?: (finished: boolean) => void) => {
          timingCalls.push({ to, config: cfg });
          if (options.deferTiming) {
            pendingTimings.push(() => cb?.(true));
          } else {
            cb?.(true);
          }
          return to;
        },
      },
      "../../lib/profileLook": { lookGlassTint: (look: { tint?: string }) => look.tint },
      "../../state/settings/store": { usePreferences: (selector: (p: typeof prefs) => unknown) => selector(prefs) },
      "../../platform/systemGlass": { SystemGlass, systemGlassIsNative: () => options.native },
      "./barGlassRules": { barGlassDarkOverride, barGlassTint, inkOnGlass },
      "./barTint": {
        useBarTintScope: () => options.tintScope ?? null,
        useBarTint: (part: "plus" | "side", incognito: boolean) =>
          incognito || options.tintScope === "untinted"
            ? UNTINTED
            : barTintFor(prefs.barTint ?? "none", part, !options.profileTint, options.profileTint ?? "#000000", options.themeDark),
      },
      "./chromeGlassRules": { carriedFadeMs, carriedFadesTogether, carriedTravel, chromeUsesSystemGlass, systemGlassRadius },
      "../ui": {
        ChromeSurface,
        SurfaceInkProvider,
        useDesign: () => options.design ?? "redesigned",
        useProfileLook: () => ({ tint: options.profileTint }),
        useTheme: () => ({ dark: options.themeDark }),
      },
      "../ui/fadePlate": { nativePlateShown, plateLatchAfter, plateLatchAfterFade },
    };
    const module = { exports: {} as Record<string, unknown> };
    const localRequire = (specifier: string) => (specifier in mocks ? mocks[specifier] : baseRequire(specifier));
    new Function("require", "module", "exports", "React", code)(localRequire, module, module.exports, react);
    const renderOnly = (props: Record<string, unknown>) => {
      refCursor = 0;
      stateCursor = 0;
      sharedCursor = 0;
      effects.length = 0;
      return expandTree((module.exports.ChromeGlass as (p: Record<string, unknown>) => RenderedNode)(props));
    };
    return {
      ChromeGlass: (props: Record<string, unknown>) => {
        const tree = renderOnly(props);
        for (const run of effects) run();
        return tree;
      },
      renderOnly,
      flushEffects: () => {
        for (const run of effects) run();
      },
      flushTimings: () => {
        const queued = pendingTimings.splice(0, pendingTimings.length);
        for (const done of queued) done();
      },
      SystemGlass,
      ChromeSurface,
      SurfaceInkProvider,
      AnimatedView,
      ReduceMotion,
      cancelled,
      timingCalls,
    };
  };

  const nativeLightSystem = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false });

  const incognitoTree = nativeLightSystem.ChromeGlass({ testID: "deckBarIncognito", shape: "circle", cornerRadius: 24, incognito: true, dark: false });
  const incognitoGlass = findNodes(incognitoTree, (el) => el.type === nativeLightSystem.SystemGlass)[0]!;
  const incognitoInk = findNodes(incognitoTree, (el) => el.type === nativeLightSystem.SurfaceInkProvider)[0]!;
  assert.equal(incognitoGlass.props.incognito, true);
  assert.equal(incognitoGlass.props.dark, true);
  assert.equal(incognitoGlass.props.tint, INCOGNITO_GLASS_TINT);
  assert.equal(incognitoGlass.props.radius, undefined);
  assert.equal(incognitoInk.props.dark, true);
  for (const backdrop of ["#FFFFFF", "#E5E5EA", "#808080", "#1C1D22", "#000000"]) {
    const contrast = contrastOnBackdrop(INCOGNITO_GLASS_TINT, PLATE_INK.onDark, backdrop);
    assert.ok(contrast >= READABLE_TEXT, `ChromeGlass Incognito contrast over ${backdrop} is ${contrast.toFixed(2)}:1`);
    assert.ok(contrast >= READABLE_GLYPH);
  }

  const spaceTint = "rgba(178, 91, 107, 0.15)";
  const tintedSpace = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false, profileTint: spaceTint });
  const omittedTintTree = tintedSpace.ChromeGlass({ testID: "duoAddress", shape: "capsule", cornerRadius: 20, dark: false });
  assert.equal(findNodes(omittedTintTree, (el) => el.type === tintedSpace.SystemGlass)[0]!.props.tint, spaceTint, "omitted tint preserves the current Space tint at standard clarity");
  const nullTintTree = tintedSpace.ChromeGlass({ testID: "duoAddress", shape: "capsule", cornerRadius: 20, dark: false, tint: null });
  assert.equal(findNodes(nullTintTree, (el) => el.type === tintedSpace.SystemGlass)[0]!.props.tint, undefined, "explicit null tint stays untinted in a tinted Space");
  const explicitTintTree = tintedSpace.ChromeGlass({ testID: "duoAddress", shape: "capsule", cornerRadius: 20, dark: false, tint: "rgba(176,89,238,0.15)" });
  assert.equal(findNodes(explicitTintTree, (el) => el.type === tintedSpace.SystemGlass)[0]!.props.tint, "rgba(176,89,238,0.15)", "explicit tint overrides Space tint");
  const incognitoInSpace = tintedSpace.ChromeGlass({ testID: "duoAddress", shape: "capsule", cornerRadius: 20, incognito: true, dark: false });
  assert.equal(findNodes(incognitoInSpace, (el) => el.type === tintedSpace.SystemGlass)[0]!.props.tint, INCOGNITO_GLASS_TINT, "Incognito overrides Space tint");
  const incognitoNullInSpace = tintedSpace.ChromeGlass({ testID: "duoAddress", shape: "capsule", cornerRadius: 20, incognito: true, dark: false, tint: null });
  assert.equal(findNodes(incognitoNullInSpace, (el) => el.type === tintedSpace.SystemGlass)[0]!.props.tint, INCOGNITO_GLASS_TINT, "Incognito overrides explicit null tint");
  const neutralOmittedTree = nativeLightSystem.ChromeGlass({ testID: "duoAddress", shape: "capsule", cornerRadius: 20, dark: false });
  assert.equal(findNodes(neutralOmittedTree, (el) => el.type === nativeLightSystem.SystemGlass)[0]!.props.tint, undefined, "neutral Space stays untinted when tint is omitted");

  const deckNone = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true, barTint: "none" }, { native: true, themeDark: false, profileTint: "#B059EE", tintScope: "bar" });
  assert.equal(findNodes(deckNone.ChromeGlass({ testID: "deckSearchTabs", shape: "capsule", cornerRadius: 20, dark: false }), (el) => el.type === deckNone.SystemGlass)[0]!.props.tint, undefined, "DeckBottomBar inside TintedBar stays untinted when Bar Tint is None");
  const deckPlusOnly = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true, barTint: "plus" }, { native: true, themeDark: false, profileTint: "#B059EE", tintScope: "bar" });
  assert.equal(findNodes(deckPlusOnly.ChromeGlass({ testID: "deckSearchTabs", shape: "capsule", cornerRadius: 20, dark: false }), (el) => el.type === deckPlusOnly.SystemGlass)[0]!.props.tint, undefined, "DeckBottomBar side controls stay untinted when Bar Tint is New Tab Button");
  const deckWholeBar = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true, barTint: "bar" }, { native: true, themeDark: false, profileTint: "#B059EE", tintScope: "bar" });
  assert.equal(findNodes(deckWholeBar.ChromeGlass({ testID: "deckSearchTabs", shape: "capsule", cornerRadius: 20, dark: false }), (el) => el.type === deckWholeBar.SystemGlass)[0]!.props.tint, barTintFor("bar", "side", false, "#B059EE", false).glass, "DeckBottomBar side controls take Space tint when Bar Tint is Whole Bar");
  const deckDrawnNone = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.2, barMatchesPage: true, barTint: "none" }, { native: true, themeDark: false, profileTint: "#B059EE", tintScope: "bar" });
  assert.equal(findNodes(deckDrawnNone.ChromeGlass({ testID: "deckSearchTabs", shape: "capsule", cornerRadius: 20, dark: false }), (el) => el.type === deckDrawnNone.ChromeSurface)[0]!.props.glassTint, null, "drawn DeckBottomBar stays untinted when Bar Tint is None");
  const startUntinted = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true, barTint: "bar" }, { native: true, themeDark: false, profileTint: "#B059EE", tintScope: "untinted" });
  assert.equal(findNodes(startUntinted.ChromeGlass({ testID: "startCircle", shape: "circle", cornerRadius: 20, dark: false }), (el) => el.type === startUntinted.SystemGlass)[0]!.props.tint, undefined, "UntintedBar keeps ChromeGlass untinted even under Whole Bar");

  const readerDarkOnLightSystem = nativeLightSystem.ChromeGlass({ testID: "readerDone", shape: "capsule", cornerRadius: 20, dark: true });
  const readerGlass = findNodes(readerDarkOnLightSystem, (el) => el.type === nativeLightSystem.SystemGlass)[0]!;
  const readerInk = findNodes(readerDarkOnLightSystem, (el) => el.type === nativeLightSystem.SurfaceInkProvider)[0]!;
  assert.equal(readerGlass.props.dark, true, "dark Reader button locks dark glass even on a light phone");
  assert.equal(readerInk.props.dark, true, "dark Reader button gets light ink even on a light phone");

  const roundedTile = nativeLightSystem.ChromeGlass({ testID: "duoSidebarTile", shape: "rounded", cornerRadius: 14, dark: false });
  const roundedGlass = findNodes(roundedTile, (el) => el.type === nativeLightSystem.SystemGlass)[0]!;
  assert.equal(roundedGlass.props.radius, 14);
  assert.equal(roundedGlass.props.dark, false);

  const nativeDarkSystem = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: true });
  const previewLightOnDark = nativeDarkSystem.ChromeGlass({ testID: "previewAddress", shape: "capsule", cornerRadius: 20, dark: false });
  const previewGlass = findNodes(previewLightOnDark, (el) => el.type === nativeDarkSystem.SystemGlass)[0]!;
  const previewInk = findNodes(previewLightOnDark, (el) => el.type === nativeDarkSystem.SurfaceInkProvider)[0]!;
  assert.equal(previewGlass.props.dark, false, "light Appearance preview locks light glass over a dark phone");
  assert.equal(previewInk.props.dark, false);

  const customClarity = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.2, barMatchesPage: true }, { native: true, themeDark: false, profileTint: spaceTint });
  const clarityFallback = customClarity.ChromeGlass({ testID: "deckSearchTabs", shape: "capsule", cornerRadius: 24, dark: false, tint: "rgba(176,89,238,0.15)" });
  const claritySurface = findNodes(clarityFallback, (el) => el.type === customClarity.ChromeSurface)[0]!;
  assert.equal(claritySurface.props.glassTint, "rgba(176,89,238,0.15)", "custom clarity falls back to ChromeSurface and preserves string tint");
  const clarityOmitted = customClarity.ChromeGlass({ testID: "duoAddress", shape: "capsule", cornerRadius: 20, dark: false });
  assert.equal(findNodes(clarityOmitted, (el) => el.type === customClarity.ChromeSurface)[0]!.props.glassTint, undefined, "custom clarity leaves omitted tint to ChromeSurface Space fallback");

  const classicMode = loadChromeGlass({ interfaceStyle: "classic", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false });
  const classicFallback = classicMode.ChromeGlass({ testID: "deckSwitcherGlass", shape: "capsule", cornerRadius: 20, dark: false, tint: null });
  const classicSurface = findNodes(classicFallback, (el) => el.type === classicMode.ChromeSurface)[0]!;
  assert.equal(classicSurface.props.glassTint, null);

  const androidMode = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: false, themeDark: true });
  const androidFallback = androidMode.ChromeGlass({ testID: "miniPlayerPlate", shape: "capsule", cornerRadius: 28, dark: true, tint: "rgba(176,89,238,0.15)" });
  const androidSurface = findNodes(androidFallback, (el) => el.type === androidMode.ChromeSurface)[0]!;
  assert.equal(androidSurface.props.glassTint, "rgba(176,89,238,0.15)", "Android falls back cleanly to ChromeSurface with tint intact");

  const materialMode = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: false, design: "material", themeDark: false });
  const materialFallback = materialMode.ChromeGlass({ testID: "deckBarIncognito", shape: "circle", cornerRadius: 24, dark: false });
  assert.equal(findNodes(materialFallback, (el) => el.type === materialMode.ChromeSurface).length, 1);

  const settledEvents: boolean[] = [];
  const reducedMotion = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false, reducedMotion: true });
  const shownCard = reducedMotion.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: true,
    shownMs: 180,
    shownTravel: 8,
    fadesWithReduceMotion: false,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => settledEvents.push(event.nativeEvent.shown),
  });
  const travels = findNodes(shownCard, (el) => el.type === reducedMotion.AnimatedView)[0]!;
  const travelStyles = Array.isArray(travels.props.style) ? travels.props.style : [travels.props.style];
  const transform = travelStyles.find((entry) => entry && typeof entry === "object" && "transform" in (entry as Record<string, unknown>)) as { transform: { translateY: number }[] } | undefined;
  assert.equal(transform?.transform[0]?.translateY, 0, "Reduce Motion removes carried vertical travel");
  assert.equal(settledEvents.length, 0, "initial mount does not fire spurious onShownEnd");

  reducedMotion.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: false,
    shownMs: 150,
    shownTravel: 8,
    fadesWithReduceMotion: false,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => settledEvents.push(event.nativeEvent.shown),
  });
  assert.deepEqual(settledEvents, [false], "zero-duration Reduce Motion hide settles immediately so MiniPlayer can unmount");

  const entranceEvents: boolean[] = [];
  const entering = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false, reducedMotion: false });
  const initialTree = entering.renderOnly({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: true,
    shownMs: 180,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => entranceEvents.push(event.nativeEvent.shown),
  });
  const initialAnimated = findNodes(initialTree, (el) => el.type === entering.AnimatedView);
  const readStyleProp = (el: RenderedNode, key: string) => {
    const list = Array.isArray(el.props.style) ? el.props.style : [el.props.style];
    const found = list.find((entry) => entry && typeof entry === "object" && key in (entry as Record<string, unknown>)) as Record<string, unknown> | undefined;
    return found?.[key];
  };
  assert.equal((readStyleProp(initialAnimated[0]!, "transform") as { translateY: number }[])[0]?.translateY, 8, "initial visible mount starts displaced by shownTravel");
  assert.equal(readStyleProp(initialAnimated[1]!, "opacity"), 0, "initial visible mount starts carried content at opacity 0");
  const normalSystemGlass = findNodes(initialTree, (el) => el.type === entering.SystemGlass)[0]!;
  assert.equal(normalSystemGlass.props.shown, true, "non-Reduce-Motion preserves native SystemGlass shown prop");
  assert.equal(normalSystemGlass.props.shownMs, 180, "non-Reduce-Motion preserves native SystemGlass shownMs prop");
  assert.equal(findNodes(normalSystemGlass, (el) => el.type === entering.AnimatedView).length, 1, "non-Reduce-Motion keeps CarriedContent inside SystemGlass");

  entering.flushEffects();
  assert.equal(entering.timingCalls.length, 2, "initial visible mount runs both travel and carried opacity animations");
  for (const call of entering.timingCalls) {
    assert.equal(call.to, 1);
    assert.equal(call.config.duration, 180);
    assert.equal(call.config.reduceMotion, entering.ReduceMotion.Never);
  }
  assert.equal(entranceEvents.length, 0, "initial visible mount entrance does not emit spurious onShownEnd");

  const settledTree = entering.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: true,
    shownMs: 180,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => entranceEvents.push(event.nativeEvent.shown),
  });
  const settledAnimated = findNodes(settledTree, (el) => el.type === entering.AnimatedView);
  assert.equal((readStyleProp(settledAnimated[0]!, "transform") as { translateY: number }[])[0]?.translateY, 0);
  assert.equal(readStyleProp(settledAnimated[1]!, "opacity"), 1);
  assert.equal(entering.timingCalls.length, 2, "steady re-render with unchanged shown does not restart entrance");
  assert.equal(entranceEvents.length, 0);

  entering.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: false,
    shownMs: 150,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => entranceEvents.push(event.nativeEvent.shown),
  });
  assert.equal(entering.timingCalls.length, 4);
  assert.equal(entering.timingCalls[2]?.to, 0);
  assert.equal(entering.timingCalls[2]?.config.duration, 150);
  assert.equal(entering.timingCalls[2]?.config.reduceMotion, entering.ReduceMotion.Never);
  assert.equal(entering.timingCalls[3]?.to, 0);
  assert.equal(entering.timingCalls[3]?.config.duration, 150);
  assert.equal(entering.timingCalls[3]?.config.reduceMotion, entering.ReduceMotion.Never);
  assert.deepEqual(entranceEvents, [false], "subsequent hide transition emits onShownEnd");

  const reducedFadeEvents: boolean[] = [];
  const reducedFade = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false, reducedMotion: true, deferTiming: true });
  const reducedEnterInitial = reducedFade.renderOnly({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: true,
    shownMs: 180,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => reducedFadeEvents.push(event.nativeEvent.shown),
  });
  const reducedEnterAnimated = findNodes(reducedEnterInitial, (el) => el.type === reducedFade.AnimatedView);
  assert.equal((readStyleProp(reducedEnterAnimated[0]!, "transform") as { translateY: number }[])[0]?.translateY, 0, "Reduce Motion suppresses vertical travel");
  assert.equal(readStyleProp(reducedEnterAnimated[1]!, "opacity"), 0, "Reduce Motion plate + content start at opacity 0 together");
  const reducedEnterGlass = findNodes(reducedEnterAnimated[1]!, (el) => el.type === reducedFade.SystemGlass)[0]!;
  assert.ok(reducedEnterGlass, "SystemGlass sits inside the shared opacity wrapper under Reduce Motion");
  assert.equal(findNodes(reducedEnterGlass, (el) => el.type === reducedFade.AnimatedView).length, 0, "no inner duplicate fade wrapper inside SystemGlass");
  assert.equal(reducedEnterGlass.props.shown, true, "plate stays installed while the shared opacity wrapper fades in");
  assert.equal(reducedEnterGlass.props.shownMs, 0);
  reducedFade.flushEffects();
  assert.equal(reducedFade.timingCalls.length, 1, "under Reduce Motion only fadesWithReduceMotion shared wrapper calls withTiming while travel settles synchronously");
  assert.equal(reducedFade.timingCalls[0]?.to, 1);
  assert.equal(reducedFade.timingCalls[0]?.config.duration, 180);
  assert.equal(reducedFade.timingCalls[0]?.config.reduceMotion, reducedFade.ReduceMotion.Never, "passes ReduceMotion.Never so Reanimated animates requested Reduce Motion fades");
  reducedFade.flushTimings();
  assert.equal(reducedFadeEvents.length, 0, "initial mount under Reduce Motion suppresses spurious onShownEnd");

  const reducedExitMid = reducedFade.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: false,
    shownMs: 150,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => reducedFadeEvents.push(event.nativeEvent.shown),
  });
  const reducedExitMidGlass = findNodes(reducedExitMid, (el) => el.type === reducedFade.SystemGlass)[0]!;
  assert.equal(reducedExitMidGlass.props.shown, true, "plate stays latched on during the 150 ms Reduce Motion exit fade");
  assert.equal(reducedExitMidGlass.props.shownMs, 0);
  assert.equal(reducedFade.timingCalls.length, 2);
  assert.equal(reducedFade.timingCalls[1]?.to, 0);
  assert.equal(reducedFade.timingCalls[1]?.config.duration, 150);
  assert.equal(reducedFade.timingCalls[1]?.config.reduceMotion, reducedFade.ReduceMotion.Never);
  assert.equal(reducedFadeEvents.length, 0, "onShownEnd waits until the exit fade finishes");

  reducedFade.flushTimings();
  assert.deepEqual(reducedFadeEvents, [false], "onShownEnd fires once when Reduce Motion exit fade finishes so MiniPlayer unmounts");

  const reducedAfterExit = reducedFade.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: false,
    shownMs: 150,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => reducedFadeEvents.push(event.nativeEvent.shown),
  });
  const reducedAfterExitGlass = findNodes(reducedAfterExit, (el) => el.type === reducedFade.SystemGlass)[0]!;
  assert.equal(reducedAfterExitGlass.props.shown, false, "plate releases its glass effect once the exit fade finishes");
  assert.deepEqual(reducedFadeEvents, [false], "staying hidden does not re-emit onShownEnd");

  const reducedReenter = reducedFade.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: true,
    shownMs: 180,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => reducedFadeEvents.push(event.nativeEvent.shown),
  });
  assert.equal(findNodes(reducedReenter, (el) => el.type === reducedFade.SystemGlass)[0]!.props.shown, true, "re-entering under Reduce Motion re-latches plate immediately");
  assert.equal(reducedFade.timingCalls.length, 3);
  assert.equal(reducedFade.timingCalls[2]?.to, 1);
  assert.equal(reducedFade.timingCalls[2]?.config.duration, 180);
  reducedFade.flushTimings();
  assert.deepEqual(reducedFadeEvents, [false, true], "re-entering emits onShownEnd(true) on completion");

  const reducedBeside = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false, reducedMotion: true });
  const besideTree = reducedBeside.renderOnly({
    testID: "miniPlayerBeside",
    shape: "capsule",
    cornerRadius: 20,
    dark: false,
    carriesContent: true,
    shown: true,
    shownMs: 180,
    fadesWithReduceMotion: true,
  });
  const besideAnimated = findNodes(besideTree, (el) => el.type === reducedBeside.AnimatedView);
  assert.equal(besideAnimated.length, 1, "MiniPlayerBeside without shownTravel renders one shared opacity wrapper around SystemGlass");
  assert.equal(findNodes(besideAnimated[0]!, (el) => el.type === reducedBeside.SystemGlass).length, 1);

  const hiddenMountEvents: boolean[] = [];
  const hiddenMount = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false, reducedMotion: false });
  hiddenMount.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: false,
    shownMs: 180,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => hiddenMountEvents.push(event.nativeEvent.shown),
  });
  assert.equal(hiddenMount.timingCalls.length, 0, "mounting hidden does not trigger entrance animation");
  assert.equal(hiddenMountEvents.length, 0);
  hiddenMount.ChromeGlass({
    testID: "miniPlayerPlate",
    shape: "capsule",
    cornerRadius: 28,
    dark: false,
    carriesContent: true,
    shown: true,
    shownMs: 180,
    shownTravel: 8,
    fadesWithReduceMotion: true,
    onShownEnd: (event: { nativeEvent: { shown: boolean } }) => hiddenMountEvents.push(event.nativeEvent.shown),
  });
  assert.equal(hiddenMount.timingCalls.length, 2);
  assert.deepEqual(hiddenMountEvents, [true], "transitioning from hidden to shown emits onShownEnd(true)");

  const staticBar = loadChromeGlass({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: true }, { native: true, themeDark: false, reducedMotion: false });
  const staticTree = staticBar.ChromeGlass({ testID: "deckBarIncognito", shape: "circle", cornerRadius: 24, dark: false, shown: true, shownMs: 180 });
  assert.equal(findNodes(staticTree, (el) => el.type === staticBar.AnimatedView).length, 0, "static bars without carriesContent render no carried fade wrapper");
  assert.equal(staticBar.timingCalls.length, 0);
});

test("OverlayCancelButton uses dark-tinted clear SystemGlass at standard clarity, falls back on custom clarity/Classic/Android, and disables scale squish", () => {
  const lookViewsPath = resolve(BROWSING_DIR, "../ui/LookViews.tsx");
  const code = transpileCjs(lookViewsPath);
  const baseRequire = createRequire(lookViewsPath);

  const renderCancel = (prefs: { interfaceStyle: "glass" | "classic"; glassClarity: number }, native: boolean) => {
    const SystemGlass = Symbol("SystemGlass");
    const ChromeFrost = Symbol("ChromeFrost");
    const Press = Symbol("Press");
    const View = Symbol("View");
    const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): RenderedNode => ({
      type,
      props: { ...(props ?? {}), ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }) },
    });
    const react = {
      Fragment: Symbol("Fragment"),
      createContext: <T,>(v: T) => ({ Provider: Symbol("Provider"), _default: v }),
      createElement,
      useContext: () => null,
      useEffect: () => undefined,
      useState: <T,>(initial: T) => [initial, () => undefined] as const,
    };
    const mocks: Record<string, unknown> = {
      react,
      "react-native": { Platform: { OS: native ? "ios" : "android" }, StyleSheet: { absoluteFill: {}, create: <T,>(s: T) => s }, View },
      "@ardia/phone-native": { DeckBackdrop: Symbol("DeckBackdrop"), Frost: Symbol("Frost"), FrostSource: Symbol("FrostSource"), Glass: Symbol("Glass"), GlassBackdrop: Symbol("GlassBackdrop"), glassIsNative: () => false, INCOGNITO_LOOK: "incognito", lookIsNative: () => false, ProfileBackdrop: Symbol("ProfileBackdrop") },
      "react-native-reanimated": { __esModule: true, default: { View: Symbol("Animated.View") }, Easing: { out: () => () => 0, in: () => () => 0, quad: () => 0 }, runOnJS: (fn: unknown) => fn, useAnimatedStyle: () => ({}), useReducedMotion: () => false, useSharedValue: (v: unknown) => ({ value: v }), withTiming: (v: unknown) => v },
      "react-native-safe-area-context": { useSafeAreaInsets: () => ({ top: 47, right: 0, bottom: 34, left: 0 }) },
      "../../lib/profileLook": { backdropStops: () => [], lookGlassTint: () => undefined, nativeLookColors: () => ({}), windowTintStops: () => ["#fff"] },
      "./Backdrop": { Backdrop: Symbol("Backdrop") },
      "./fadePlate": { nativePlateShown: (s: boolean) => s, plateLatchAfter: (l: boolean) => l, plateLatchAfterFade: (s: boolean) => s },
      "../../state/settings/appearance": { useChromeStyle: () => prefs.interfaceStyle, useGlassClarity: () => prefs.glassClarity },
      "../../state/tabs/hooks": { useBrowsingPrivately: () => false },
      "./contrast": { useReduceMotion: () => false, useReduceTransparency: () => false },
      "./design": { useDesign: () => "redesigned" },
      "./surfaceInk": { SurfaceInkProvider: Symbol("SurfaceInkProvider"), surfaceInkFor: () => ({}) },
      "../../lib/readableInk": { backdropIsDark: () => true, plateFace: () => ({ dark: true, fill: "#000" }), plateIsDark: () => true, readableVeil: (v: string) => v },
      "../../platform/systemGlass": { SystemGlass, systemGlassIsNative: () => native },
      "../../state/settings/store": { usePreferences: (selector: (p: typeof prefs) => unknown) => selector(prefs) },
      "../browsing/barGlassRules": { barUsesSystemGlass, INCOGNITO_GLASS_TINT },
      "./PlateGlyphs": { PlateSymbol: Symbol("PlateSymbol") },
      "./Press": { Press },
      "./theme": { useIncognitoLook: () => false, useProfileLook: () => ({ isNeutral: true, tint: "#000", theme: [] }), useTheme: () => ({ dark: false, canvas: "#fff", backdrop: ["#fff"], start: { colors: ["#fff"], diagonal: false } }) },
      "./tokens": { capsule: (n: number) => n / 2, chromeInk: { light: { surface: "#fff", edge: "#ccc" }, dark: { surface: "#222", edge: "#444" } }, chromeLayout: { edge: 1 }, nativeClassicChrome: false, overlayInk: { glass: "rgba(0,0,0,0.4)", solidGlass: "#1c1c1e" }, shadowCss: () => "", smoothCorners: {}, space: { s: 8, l: 16 }, startInk: { veil: "rgba(0,0,0,0.1)" }, tabsInk: { incognitoBackdrop: ["#111"] }, voiceLayout: { cancel: 44, icon: 16 } },
    };
    const module = { exports: {} as Record<string, unknown> };
    const localRequire = (specifier: string) => (specifier in mocks ? mocks[specifier] : baseRequire(specifier));
    new Function("require", "module", "exports", "React", code)(localRequire, module, module.exports, react);
    const OverlayCancelButton = module.exports.OverlayCancelButton as (p: Record<string, unknown>) => RenderedNode;
    const tree = expandTree(OverlayCancelButton({ label: "Cancel", onPress: () => undefined }));
    return { tree, SystemGlass, ChromeFrost, Press };
  };

  const standard = renderCancel({ interfaceStyle: "glass", glassClarity: 0.5 }, true);
  const overlayGlass = findNodes(standard.tree, (el) => el.type === standard.SystemGlass)[0]!;
  assert.equal(overlayGlass.props.clear, true);
  assert.equal(overlayGlass.props.incognito, true);
  assert.equal(overlayGlass.props.dark, true);
  assert.equal(overlayGlass.props.tint, INCOGNITO_GLASS_TINT);
  assert.ok(findNodes(standard.tree, (el) => el.type === standard.Press && el.props.kind === "icon")[0]);

  const customClarity = renderCancel({ interfaceStyle: "glass", glassClarity: 0.25 }, true);
  assert.equal(findNodes(customClarity.tree, (el) => el.type === customClarity.SystemGlass).length, 0, "custom clarity falls back off SystemGlass");
  assert.equal(findNodes(customClarity.tree, (el) => el.props?.testID === "overlayPlate").length, 1);

  const classic = renderCancel({ interfaceStyle: "classic", glassClarity: 0.5 }, true);
  assert.equal(findNodes(classic.tree, (el) => el.type === classic.SystemGlass).length, 0);

  const android = renderCancel({ interfaceStyle: "glass", glassClarity: 0.5 }, false);
  assert.equal(findNodes(android.tree, (el) => el.type === android.SystemGlass).length, 0);
});

const findJsxElements = (filePath: string, tagName: string): ts.JsxOpeningLikeElement[] => {
  const source = ts.createSourceFile(filePath, readFileSync(filePath, "utf8"), ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
  const found: ts.JsxOpeningLikeElement[] = [];
  const visit = (node: ts.Node) => {
    if ((ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) && node.tagName.getText(source) === tagName) found.push(node);
    ts.forEachChild(node, visit);
  };
  visit(source);
  return found;
};

const jsxAttr = (el: ts.JsxOpeningLikeElement, name: string): ts.JsxAttribute | undefined =>
  el.attributes.properties.find((prop): prop is ts.JsxAttribute => ts.isJsxAttribute(prop) && ts.isIdentifier(prop.name) && prop.name.text === name);

const jsxBoolProp = (el: ts.JsxOpeningLikeElement, name: string): boolean | undefined => {
  const attr = jsxAttr(el, name);
  if (!attr) return undefined;
  if (!attr.initializer) return true;
  if (ts.isJsxExpression(attr.initializer) && attr.initializer.expression) {
    if (attr.initializer.expression.kind === ts.SyntaxKind.FalseKeyword) return false;
    if (attr.initializer.expression.kind === ts.SyntaxKind.TrueKeyword) return true;
  }
  return undefined;
};

const jsxStringProp = (el: ts.JsxOpeningLikeElement, name: string): string | undefined => {
  const attr = jsxAttr(el, name);
  if (!attr?.initializer) return undefined;
  if (ts.isStringLiteral(attr.initializer)) return attr.initializer.text;
  if (ts.isJsxExpression(attr.initializer) && attr.initializer.expression && ts.isStringLiteral(attr.initializer.expression)) return attr.initializer.expression.text;
  return undefined;
};

test("high-frequency deck, start, Reader, mini player and Duo chrome controls disable scale squish per named control", () => {
  const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): RenderedNode => ({
    type,
    props: { ...(props ?? {}), ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }) },
  });
  const Stub = (name: string) => Symbol(name);
  const AnimatedView = Stub("Animated.View");
  const View = Stub("View");
  const Text = Stub("Text");
  const Pressable = Stub("Pressable");
  const ScrollView = Stub("ScrollView");
  const FlatList = Stub("FlatList");
  const Image = Stub("Image");
  const PressInPlace = Stub("PressInPlace");
  const ToggleIconButton = Stub("ToggleIconButton");
  const Tappable = Stub("Tappable");
  const MenuTrigger = (p: { children: (arg: Record<string, unknown>) => unknown }) => p.children({ onPress: () => undefined, onLongPress: () => undefined });
  const PlateInk = (p: { children: (plate: Record<string, unknown>) => unknown }) => p.children({ dark: false, roles: { label: "#111111", formAccent: "#007AFF" }, chrome: { foreground: "#111111", secondary: "#666666" } });
  const ChromeGlass = Stub("ChromeGlass");
  const PlusSurface = Stub("PlusSurface");
  const BarGlass = Stub("BarGlass");
  const PressedGlyph = Stub("PressedGlyph");

  const makeReact = (stateOverride?: <T>(initial: T) => readonly [T, (next: T) => void]) => ({
    Fragment: Symbol("Fragment"),
    createElement,
    useCallback: <T,>(fn: T) => fn,
    useEffect: () => undefined,
    useLayoutEffect: () => undefined,
    useMemo: <T,>(fn: () => T) => fn(),
    useRef: <T,>(current: T) => ({ current }),
    useState: stateOverride ?? (<T,>(initial: T) => [initial, () => undefined] as const),
  });
  const react = makeReact();
  const loadModule = (rel: string, mocks: Record<string, unknown>, reactImpl = react) => {
    const filePath = resolve(BROWSING_DIR, rel);
    const req = createRequire(filePath);
    const mod = { exports: {} as Record<string, unknown> };
    new Function("require", "module", "exports", "React", transpileCjs(filePath))(
      (spec: string) => (spec in mocks ? mocks[spec] : req(spec)),
      mod,
      mod.exports,
      reactImpl,
    );
    return mod.exports;
  };

  const chromeButtons = loadModule("../tabs/ChromeButtons.tsx", {
    react,
    "react-native": { StyleSheet: { create: <T,>(s: T) => s }, View },
    "../../state/app/haptics": { haptics: { barPress: () => undefined } },
    "react-native-reanimated": { __esModule: true, default: { View: AnimatedView }, useAnimatedStyle: (fn: () => unknown) => fn() },
    "../../state/browse/store": { newIncognitoTab: () => undefined, newRegularTab: () => undefined, newTab: () => undefined, reopenLastClosed: () => undefined },
    "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
    "../../state/tabs/hooks": { useCanReopen: () => false, useIncognito: () => false },
    "../../lib/sharedWords": { actionWords: { newTab: "New Tab", newIncognitoTab: "New Incognito Tab" }, incognitoWords: { closeIncognitoTabs: "Close" } },
    "../ui": { BarPlusGlyph: Stub("BarPlusGlyph"), capsule: (n: number) => n / 2, controlSize: { bar: 48 }, iconRoles: { newTab: "plus" }, PlateInk, PlateSymbol: Stub("PlateSymbol"), PlateSystemGlyph: Stub("PlateSystemGlyph"), PressInPlace, startLayout: { circleGlyph: 16 } },
    "../ui/MenuTrigger": { MenuTrigger },
    "../ui/PressInPlace": { PressedGlyph },
    "../browsing/ChromeGlass": { ChromeGlass },
    "../browsing/PlusSurface": { PlusSurface },
    "../browsing/BarGlass": { usePlusTint: () => ({ glass: null }) },
    "../browsing/barTint": { usePlusMenuSpace: () => null },
  });
  const glassCircleTree = expandTree((chromeButtons.GlassCircleButton as (p: Record<string, unknown>) => RenderedNode)({ icon: "ellipsis", label: "More", testID: "deckMore", dark: false, onPress: () => undefined }));
  const glassCirclePress = findNodes(glassCircleTree, (el) => el.type === PressInPlace)[0]!;
  assert.equal(glassCirclePress.props.scales, false, "GlassCircleButton disables press scale squish");

  const plusMenuTree = expandTree((chromeButtons.PlusMenuButton as (p: Record<string, unknown>) => RenderedNode)({ width: 48, label: "New Tab", testID: "deckBarPlus", dark: false, place: {} }));
  const plusMenuPress = findNodes(plusMenuTree, (el) => el.type === PressInPlace)[0]!;
  assert.equal(plusMenuPress.props.scales, false, "PlusMenuButton disables press scale squish");

  const startBarButtons = loadModule("../search/StartBarButtons.tsx", {
    react,
    "react-native": { StyleSheet: { create: <T,>(s: T) => s } },
    "../../state/app/haptics": { haptics: { barPress: () => undefined } },
    "../ui": { barGlyphLayout: { circle: { pointSize: 16, weight: "medium", side: 18 } }, capsule: (n: number) => n / 2, controlSize: { bar: 48 }, PlateSystemGlyph: Stub("PlateSystemGlyph"), PressInPlace },
    "../ui/PressInPlace": { PressedGlyph },
    "../ui/sfSymbolNames": { SF_SYMBOL_NAMES: { gearshape: "gearshape" } },
    "../browsing/BarGlass": { BarGlass },
    "../tabs/ChromeButtons": { FadingGlyphs: chromeButtons.FadingGlyphs },
    "../settings/UpdateDot": { NoticeDot: Stub("NoticeDot"), dotBesideGlyph: () => ({}), withUpdateWords: (l: string) => l },
  });
  const startCircleTree = expandTree((startBarButtons.StartCircleButton as (p: Record<string, unknown>) => RenderedNode)({ icon: "gearshape", label: "Settings", testID: "startBarSettings", dark: false, incognito: false, onPress: () => undefined }));
  assert.equal(findNodes(startCircleTree, (el) => el.type === PressInPlace)[0]!.props.scales, false, "StartCircleButton disables press scale squish");

  const deckBottomBar = loadModule("../tabs/DeckBottomBar.tsx", {
    "react-native-gesture-handler": { GestureDetector: Stub("GestureDetector") },
    react,
    "../ui/IncognitoEyes": { IncognitoEyes: Stub("IncognitoEyes") },
    "../../lib/sharedWords": { actionWords: { newTab: "New Tab" }, destinationWords: { spaces: "Spaces" }, incognitoWords: { closeIncognitoTabs: "Close" } },
    "react-native": { Platform: { OS: "ios" }, Pressable, StyleSheet: { create: <T,>(s: T) => s }, TextInput: Stub("TextInput"), View },
    "react-native-reanimated": { __esModule: true, default: { View: AnimatedView, createAnimatedComponent: (c: unknown) => c }, dispatchCommand: () => undefined, runOnJS: (fn: unknown) => fn, useAnimatedKeyboard: () => ({ height: { value: 0 } }), useAnimatedReaction: () => undefined, useAnimatedRef: () => ({ current: null }), useAnimatedStyle: () => ({}), useEvent: () => undefined, useSharedValue: (v: unknown) => ({ value: v }), withSpring: (v: unknown) => v, withTiming: (v: unknown) => v },
    "react-native-safe-area-context": { useSafeAreaInsets: () => ({ top: 59, right: 0, bottom: 34, left: 0 }) },
    "../../lib/deckGeometry": { floatingBarCenter: () => 0 },
    "../../state/app/haptics": { haptics: { barPress: () => undefined } },
    "../../state/browse/store": { deckHitAccepted: () => undefined, newTabFromDeckPlus: () => undefined, openSpacesFromDeck: () => undefined, switchDeckIncognito: () => undefined },
    "../../state/search/stageBar": { DECK_PLUS_MORPH_IDS: { anchor: "searchStageDeckPlus", face: "searchStageDeckPlusFace" }, reportBarPill: () => () => undefined },
    "../../state/sync/hooks": { useSyncEnabled: () => false },
    "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
    "../../state/telemetry/telemetry": { countUsage: () => undefined },
    "../../state/toasts/store": { noteDeckBarTop: () => undefined, watchDeckBar: () => () => undefined },
    "../ui": { capsule: (n: number) => n / 2, chromeLayout: {}, controlSize: { bar: 48 }, deckChromeLayout: { incognitoEyes: 20, searchTrail: 12 }, deckChromeMotion: {}, FieldAccessory: Stub("FieldAccessory"), font: { body: {} }, iconRoles: {}, iPhoneOr: <T,>(a: T) => a, PlateInk, ToggleIconButton, tabsCurve: {}, tabsLayout: {}, tabsMotion: {}, useBackdropDark: () => false, useReduceMotion: () => false, SystemGlyph: Stub("SystemGlyph") },
    "../ui/MenuTrigger": { MenuTrigger },
    "../ui/PressInPlace": { PressedGlyph },
    "../ui/FabricCatchUp": { FabricCatchUp: Stub("FabricCatchUp") },
    "../browsing/ChromeGlass": { ChromeGlass },
    "../browsing/BarGlass": { BarGlassGroup: Stub("BarGlassGroup"), useBarGlassGroup: () => true },
    "../browsing/barTint": { TintedBar: ({ children }: { children: unknown }) => children },
    "./deckLook": { deckLook: { fieldCorner: 24, clearTrail: 32 } },
    "../search/useKeyboardHeight": { useKeyboardTopFromBottom: () => ({ value: 0 }) },
    "./ChromeButtons": { FadingGlyphs: chromeButtons.FadingGlyphs, GlassCircleButton: Stub("GlassCircleButton"), PlusMenuButton: Stub("PlusMenuButton") },
    "../../lib/bottomBarSpan": { besideStrip: () => ({}), DECK_STRIP_SLOTS: 3, deckBarSpan: () => ({ left: 0, right: 0 }), deckSpacesMenu: () => ({}), deckSpacesSlot: () => ({}), incognitoInHeader: () => false },
    "./DeckHitTarget": { DeckHitTarget: Stub("DeckHitTarget"), useGroupHitOrigin: () => ({ onGroupLayout: () => undefined, originX: () => 0 }) },
    "./DeckHeader": { DeckMoreButton: Stub("DeckMoreButton"), DeckSpacesSwitcher: Stub("DeckSpacesSwitcher"), useDeckSpaces: () => ({ spaces: [], current: null }) },
    "../../state/browse/deckTurn": { claimDeckSearchFocus: () => undefined },
  });
  const incognitoSwitchTree = expandTree((deckBottomBar.IncognitoSwitch as (p: Record<string, unknown>) => RenderedNode)({ incognito: false, dark: false }));
  assert.equal(findNodes(incognitoSwitchTree, (el) => el.type === ToggleIconButton)[0]!.props.scales, false, "IncognitoSwitch disables press scale squish");

  const deckHeader = loadModule("../tabs/DeckHeader.tsx", {
    react,
    "react-native": { StyleSheet: { create: <T,>(s: T) => s }, View },
    "react-native-reanimated": { __esModule: true, default: { View: AnimatedView } },
    "../../lib/sharedWords": { actionWords: { more: "More" }, destinationWords: { archive: "Archive", bookmarks: "Bookmarks", downloads: "Downloads", history: "History", settings: "Settings", spaces: "Spaces" } },
    "../../state/app/haptics": { haptics: { barPress: () => undefined } },
    "../../state/browse/store": { openArchive: () => undefined, openSpaces: () => undefined },
    "../../state/library/store": { openLibraryFromDeck: () => undefined },
    "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
    "../../state/settings/hooks": { openSettings: () => undefined },
    "../../state/sync/actions": { selectProfile: () => undefined },
    "../../state/sync/hooks": { useSelectedProfile: () => ({ syncId: "s1", name: "Work" }), useSyncStatus: () => ({ isEnabled: true }), useSyncView: () => ({ profiles: [{ syncId: "s1", name: "Work" }] }) },
    "../../state/tabs/hooks": { useIncognito: () => false },
    "../../state/telemetry/telemetry": { countUsage: () => undefined },
    "../ui": { browseLayout: {}, capsule: (n: number) => n / 2, deckChromeLayout: { headerCenter: 22, headerCircle: 40 }, font: { body: {} }, iconRoles: { more: "ellipsis" }, PlateText: Stub("PlateText"), PressInPlace, SurfaceInkProvider: Stub("SurfaceInkProvider"), tabsLayout: {}, useBackdropDark: () => false },
    "./deckLook": { deckLook: {} },
    "../ui/MenuTrigger": { MenuTrigger, spaceSystemImage: () => undefined },
    "../ui/PressInPlace": { PressedGlyph },
    "../search/StartSpaces": { SpaceTitle: Stub("SpaceTitle"), spaceMenuSymbol: () => "circle" },
    "./ChromeButtons": { FadingGlyphs: chromeButtons.FadingGlyphs, GlassCircleButton: Stub("GlassCircleButton") },
    "./DeckHitTarget": { DeckHitTarget: Stub("DeckHitTarget"), useGroupHitOrigin: () => ({ onGroupLayout: () => undefined, originX: () => 0 }) },
    "./DeckBottomBar": { IncognitoSwitchMenu: Stub("IncognitoSwitchMenu"), SPACES_HINT: "Spaces" },
    "../../state/appUpdate/store": { useUpdateDot: () => false },
    "../browsing/ChromeGlass": { ChromeGlass },
    "../browsing/BarGlass": { BarGlassGroup: Stub("BarGlassGroup"), useBarGlassGroup: () => true },
    "../browsing/barTint": { TintedBar: ({ children }: { children: unknown }) => children },
  });
  const spacesSwitcherTree = expandTree((deckHeader.DeckSpacesSwitcher as (p: Record<string, unknown>) => RenderedNode)({ height: 40, place: {}, live: true, originY: 0, menusShown: true }));
  assert.equal(findNodes(spacesSwitcherTree, (el) => el.type === PressInPlace)[0]!.props.scales, false, "DeckSpacesSwitcher disables press scale squish");

  const Press = Stub("Press");
  const duoToolbar = loadModule("../duo/DuoToolbar.tsx", {
    react,
    "react-native": { StyleSheet: { create: <T,>(s: T) => s }, Text, View },
    "react-native-reanimated": { __esModule: true, default: { View: AnimatedView }, useAnimatedStyle: () => ({}) },
    "../../lib/sharedWords": { actionWords: { newTab: "New Tab", reload: "Reload", share: "Share", stopLoading: "Stop" } },
    "../../state/browse/store": { newTab: () => undefined },
    "../../state/browse/hooks": { useNavigation: () => false, usePageInsecure: () => false, usePageTone: () => null },
    "../../state/page/actions": { editPageQuery: () => undefined, menuBack: () => undefined, menuForward: () => undefined, menuReload: () => undefined, menuStop: () => undefined, openPageMenu: () => undefined, shareCurrentPage: () => undefined },
    "../../state/tabs/hooks": { useIncognito: () => false, useSelectedTab: () => null },
    "../../state/tabs/tabModels": { isSyncableUrl: () => true },
    "../../lib/pageTone": { shownTone: () => ({ top: null }), toolbarIsDark: () => false },
    "../../state/settings/hooks": { usePreferences: () => true },
    "../ui": { capsule: (n: number) => n / 2, controlRadius: (n: number) => n / 2, floatingBarLayout: { siteIcon: 16, maxTextScale: 1.35, addressSpacing: 6, hostText: 15 }, iconRoles: { more: "ellipsis", newTab: "plus", reload: "arrowClockwise", share: "squareAndArrowUp", sidebar: "sidebarLeft", stopLoading: "xmark" }, isDarkColor: () => false, PlateSymbol: Stub("PlateSymbol"), PressInPlace, smoothCorners: {}, Symbol: Stub("Symbol"), Press, useDesign: () => "redesigned", useSurfaceInk: () => ({ chrome: { secondary: "#666" } }), useTheme: () => ({ dark: false }) },
    "../ui/PressInPlace": { PressedGlyph },
    "../browsing/ChromeGlass": { ChromeGlass },
    "../browsing/AddressFace": { AddressFace: Stub("AddressFace") },
    "../browsing/FloatingBar": { barAddress: () => ({}) },
    "../browsing/pageMenuOpener": { openPageMenuFrom: () => undefined },
    "./duoLayout": { DUO: { toolbarButton: 36, toolbarGlyph: 16, toolbarGap: 8, toolbarInset: 12, addressHeight: 36, addressGap: 6, addressLead: 12, addressSidebarInset: 6, addressTrail: 12, addressSidebarButton: 32, sidebarGlyph: 16, sidebarFieldHeight: 36, sidebarFieldPadding: 10 } },
  });
  const duoToolbarTree = expandTree((duoToolbar.DuoToolbar as (p: Record<string, unknown>) => RenderedNode)({ showsAddress: true, sidebarShown: false, onToggleSidebar: () => undefined }));
  const duoRoundButtons = findNodes(duoToolbarTree, (el) => el.type === PressInPlace);
  assert.equal(duoRoundButtons.length, 5, "DuoToolbar renders all five RoundButton controls");
  for (const btn of duoRoundButtons) assert.equal(btn.props.scales, false, `DuoToolbar RoundButton ${String(btn.props.label)} disables press scale squish`);
  const duoPresses = findNodes(duoToolbarTree, (el) => el.type === Press);
  const sidebarToggle = duoPresses.find((el) => el.props.label === "Show Sidebar");
  const duoNewTab = duoPresses.find((el) => el.props.testID === "duoNewTab");
  assert.ok(sidebarToggle, "DuoToolbar renders AddressCapsule sidebar toggle");
  assert.equal(sidebarToggle.props.kind, "icon");
  assert.ok(duoNewTab, "DuoToolbar renders NewTabFace");
  assert.equal(duoNewTab.props.kind, "text");

  const duoSidebar = loadModule("../duo/DuoSidebar.tsx", {
    react,
    "react-native": { FlatList, Platform: { OS: "ios" }, Pressable, ScrollView, StyleSheet: { absoluteFill: {}, create: <T,>(s: T) => s }, Text, View },
    "zustand/react/shallow": { useShallow: <T,>(fn: T) => fn },
    "../../state/app/haptics": { haptic: () => undefined },
    "../../state/browse/archiveCard": { hideArchiveCard: () => undefined },
    "../../state/browse/store": { closeAllFromDeck: () => undefined, closeTabFromDeck: () => undefined, leaveIncognito: () => undefined, newTab: () => undefined, openTab: () => undefined },
    "../tabs/DeckHeader": { deckMoreMenuItems: () => [] },
    "../tabs/ChromeButtons": { PLUS_HINT: "Plus", plusMenuItems: () => [] },
    "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined, tabTitle: () => "Tab" },
    "../../state/page/actions": { editPageQuery: () => undefined },
    "../../state/sync/actions": { openRemote: () => undefined, selectProfile: () => undefined },
    "../../state/sync/hooks": { useSelectedProfile: () => ({ syncId: "s1", name: "Work", pinned: { tiles: [{ key: "t1", title: "Docs", url: "https://example.com" }] } }), useSyncStatus: () => ({ isEnabled: true }), useSyncView: () => ({ profiles: [{ syncId: "s1", name: "Work", pinned: { tiles: [{ key: "t1", title: "Docs", url: "https://example.com" }] } }] }) },
    "../../state/sync/spaces": { remoteTitle: (t: string) => t },
    "../../state/tabs/hooks": { useCanReopen: () => false, useDeckOrder: () => [], useIncognito: () => false, usePrivateCount: () => 0, useSelectedTab: () => null },
    "../../state/tabs/spaces": { tabsInSpace: () => [] },
    "../../state/tabs/store": { useTabs: (selector: (s: { open: unknown[]; spaces: { current: string } }) => unknown) => selector({ open: [], spaces: { current: "s1" } }) },
    "../../state/tabs/tabModels": { plusMenuCloses: () => false, recencyOrder: () => [] },
    "../../state/telemetry/telemetry": { countUsage: () => undefined },
    "../../lib/sharedWords": { actionWords: { more: "More", newTab: "New Tab" }, incognitoWords: { closeIncognitoTabs: "Close" } },
    "../ui": { backdropShade: () => false, capsule: (n: number) => n / 2, ConfirmSheet: Stub("ConfirmSheet"), Favicon: Stub("Favicon"), font: { body: {}, subheadline: {}, caption1: {} }, iconRoles: { more: "ellipsis", newTab: "plus", sidebar: "sidebarLeft" }, IncognitoSpecs: Stub("IncognitoSpecs"), PlateInk, rolesFor: () => ({ label: "#111", secondaryLabel: "#666", formAccent: "#00f", foregroundPrimary: "#111" }), shadowCss: () => "", smoothCorners: {}, startInk: { dark: { badgeInk: "#fff", pageDot: "#666" }, light: { badgeInk: "#000", pageDot: "#ccc" } }, startLayout: { tileRadius: 14, tileIcon: 20, folderIconShare: 0.8 }, SurfaceInkProvider: Stub("SurfaceInkProvider"), surfaceInkFor: () => ({}), Symbol: Stub("Symbol"), Press, tabsInk: { incognitoBadge: "#000", incognitoBadgeInk: "#fff", incognitoSheet: "#111" }, tabsLayout: { menuWidth: 220 }, useTheme: () => ({ dark: false, canvas: "#fff" }), usePressStyle: () => ({}) },
    "../browsing/ChromeGlass": { ChromeGlass },
    "../../lib/color": { legibleInk: (c: string) => c },
    "../../lib/readableInk": { plateIsDark: () => false },
    "../ui/MenuTrigger": { confirmInSheet: () => undefined, MenuTrigger, spaceSystemImage: () => undefined },
    "../browsing/FloatingBar": { barAddress: () => ({}) },
    "../search/StartSpaces": { spaceMenuSymbol: () => "circle", SpaceTitle: Stub("SpaceTitle") },
    "./duoLayout": { DUO: { sidebarTilesPerRow: 3, sidebarRowRadius: 12, sidebarPadding: 12, sidebarHeaderHeight: 40, sidebarHeaderTop: 12, sidebarGap: 8, sidebarGlyph: 16, sidebarMoreGlyph: 16, hitTarget: 40 } },
    "./DuoToolbar": { DuoAddressField: Stub("DuoAddressField"), useTabPrivate: () => false },
    "../tabs/tabCard": { CLOSE_TAB: "Close Tab" },
    "../settings/UpdateDot": { dotBesideGlyph: () => ({}), NoticeDot: Stub("NoticeDot"), withUpdateWords: (l: string) => l },
    "../../state/appUpdate/store": { useUpdateDot: () => false },
  });
  const duoSidebarTree = expandTree((duoSidebar.DuoSidebar as (p: Record<string, unknown>) => RenderedNode)({ variant: "overlay", onClose: () => undefined }));
  const sidebarTilePress = findNodes(duoSidebarTree, (el) => el.type === Press && findNodes(el, (child) => child.props?.testID === "duoSidebarTile").length > 0)[0];
  assert.ok(sidebarTilePress, "DuoSidebar renders SidebarTile Press");
  assert.equal(sidebarTilePress.props.kind, "icon");

  const chainAnim = { springify: () => chainAnim, stiffness: () => chainAnim, damping: () => chainAnim, duration: () => chainAnim };
  const readerPressStyles: { kind: string; opts: Record<string, unknown> }[] = [];
  const readerReact = makeReact(<T,>(initial: T) => {
    if (initial && typeof initial === "object" && "kind" in initial && (initial as { kind?: unknown }).kind === "loading") {
      return [{ kind: "loaded", content: { title: "Title", byline: null, siteName: null, url: "https://example.com", paragraphs: ["Body"], leadImage: null, wordCount: 1 } } as T, () => undefined] as const;
    }
    return [initial, () => undefined] as const;
  });
  const readerView = loadModule("../browsing/ReaderView.tsx", {
    react: readerReact,
    "react-native": { FlatList, Image, Platform: { OS: "ios" }, Pressable, StyleSheet: { absoluteFill: {}, create: <T,>(s: T) => s }, Text, useWindowDimensions: () => ({ width: 390, height: 844 }), View },
    "react-native-reanimated": { __esModule: true, default: { View: AnimatedView, createAnimatedComponent: (c: unknown) => c }, FadeIn: chainAnim, FadeOut: chainAnim, runOnJS: (fn: unknown) => fn, SlideInDown: chainAnim, SlideOutDown: chainAnim, useAnimatedStyle: () => ({}), useSharedValue: (v: unknown) => ({ value: v }), withSpring: (v: unknown) => v, withTiming: (v: unknown) => v },
    "react-native-safe-area-context": { useSafeAreaInsets: () => ({ top: 59, right: 0, bottom: 34, left: 0 }) },
    "../../state/app/systemBars": { SystemBarsFor: Stub("SystemBarsFor") },
    "../../state/page/actions": { closeReader: () => undefined, readableContent: async () => null, setReaderSerif: () => undefined, setReaderStep: () => undefined, setReaderTheme: () => undefined },
    "../../state/page/hooks": { useReaderSettings: () => ({ theme: "light", step: 2, serif: false }) },
    "../../state/tabs/hooks": { useTab: () => ({ id: "t1", isPrivate: false }) },
    "../../state/settings/appearance": { useDarkScheme: () => false },
    "../../state/page/pagePrompts": { clampReaderStep: (n: number) => n, READER_STEPS: [0, 1, 2, 3, 4], leadImageAspect: () => 1.5, readerBodySize: () => 18, readerSource: () => "example.com", readerTheme: () => "light", readingMinutes: () => 1 },
    "../../lib/platformCopy": { copy: () => ({ readerSerif: { label: "Serif", family: "Georgia" }, readerSans: { label: "Sans", family: "System" } }) },
    "../../lib/sheetPresence": { initialPresence: () => ({}), presenceSettled: () => ({}), presenceShown: () => false, presenceTarget: () => 0 },
    "../../lib/sharedWords": { dismissWords: { done: "Done" }, ELLIPSIS: "…" },
    "../ui": {
      PlateInk,
      PlateText: Stub("PlateText"),
      EmptyState: Stub("EmptyState"),
      FrostSource: Stub("FrostSource"),
      GlassSource: Stub("GlassSource"),
      font: { body: {}, title1: {}, subheadline: {}, footnote: {} },
      LoadingState: Stub("LoadingState"),
      motionAliases: { readerTextSize: {} },
      readerInk: { light: { background: "#fff", ink: "#111", secondary: "#666" } },
      readerLayout: { chromeButton: 40, chromeBand: 52, chromeSide: 16, maxWidth: 640, padding: 20, gap: 16 },
      smoothCorners: {},
      space: { xs: 4, s: 8, m: 12, l: 16 },
      tabsMotion: { sheetIn: { stiffness: 300, damping: 30 }, sheetOut: { stiffness: 300, damping: 30 }, sheetReduced: 120 },
      TextSizeGlyph: Stub("TextSizeGlyph"),
      useDesign: () => "redesigned",
      useModalOverlay: () => ({ ref: { current: null } }),
      usePressStyle: (kind: string, opts: Record<string, unknown> = {}) => {
        const token = { kind, opts };
        readerPressStyles.push(token);
        return token;
      },
      useReduceMotion: () => false,
    },
    "./ChromeGlass": { ChromeGlass },
    "../ui/MaterialTopBar": { MaterialIconAction: Stub("MaterialIconAction"), MaterialTopBar: Stub("MaterialTopBar") },
    "../ui/MenuTrigger": { MenuTrigger },
    "./pageMenuOpener": { pageMenuOpener: { current: null } },
    "./readerTokens": { readerGlyphs: { textSize: 16 } },
  }, readerReact);
  const readerTree = expandTree((readerView.ReaderView as (p: Record<string, unknown>) => RenderedNode)({ tabId: "t1" }));
  const readerDoneBtn = findNodes(readerTree, (el) => el.type === Pressable && el.props.testID === "readerDone")[0];
  const readerAppearanceBtn = findNodes(readerTree, (el) => el.type === Pressable && el.props.accessibilityLabel === "Text Appearance")[0];
  assert.ok(readerDoneBtn, "ReaderView renders Done button");
  assert.equal((readerDoneBtn!.props.style as { opts?: { scales?: boolean } })?.opts?.scales, false, "ReaderView Done button disables press scale squish");
  assert.ok(readerAppearanceBtn, "ReaderView renders Text Appearance button");
  assert.equal((readerAppearanceBtn!.props.style as { opts?: { scales?: boolean } })?.opts?.scales, false, "ReaderView Text Appearance button disables press scale squish");

  const miniPlayer = loadModule("../media/MiniPlayer.tsx", {
    react,
    "../../state/tabs/tabIndex": { liveTab: () => ({ id: "t1", title: "Song", url: "https://music.example.com", faviconUrl: null }) },
    "react-native": { Image, Platform: { OS: "ios" }, StyleSheet: { create: <T,>(s: T) => s }, Text, useWindowDimensions: () => ({ width: 390, fontScale: 1 }), View },
    "react-native-reanimated": { __esModule: true, default: { View: AnimatedView }, useAnimatedStyle: () => ({}), useSharedValue: (v: unknown) => ({ value: v }) },
    "react-native-safe-area-context": { useSafeAreaInsets: () => ({ top: 59, right: 0, bottom: 34, left: 0 }) },
    "../../lib/deckGeometry": { collapsedPillCenter: () => 40, floatingBarCenter: () => 40 },
    "../../state/search/omnibox": { display: () => ({ host: "music.example.com" }) },
    "../../state/media/copy": { MINI_PLAYER_WORDS: { open: (t: string) => `Open ${t}`, openHint: "Opens tab", pause: "Pause", play: "Play", close: "Close", previous: "Previous", next: "Next", back: (s: number) => `Back ${s}`, forward: (s: number) => `Forward ${s}`, pictureInPicture: "PiP", leavePictureInPicture: "Leave PiP" } },
    "../../state/media/nowPlaying": {
      controlsThatFit: () => ({ back: true, forward: true, pictureInPicture: true }),
      MINI_PLAYER_TARGET: 36,
      miniPlayerLines: () => ({ title: "Song", detail: "Artist" }),
      skipControls: () => ({ back: { kind: "seconds", seconds: -15 }, forward: { kind: "seconds", seconds: 15 } }),
    },
    "../../state/media/store": {
      closeMiniPlayer: () => undefined,
      floatMedia: () => undefined,
      noteMiniPlayerBeside: () => undefined,
      noteMiniPlayerShown: () => undefined,
      openMiniPlayerTab: () => undefined,
      setMiniPlayerRoom: () => undefined,
      skipMedia: () => undefined,
      toggleMediaPlayback: () => undefined,
      useMiniPlayer: () => ({ media: { pageId: "t1", isPrivate: false, state: "playing", hasVideo: true, canPictureInPicture: true, inPictureInPicture: false, startedAt: 1, artworkUrl: null }, shows: true, skipSeconds: 15 }),
      useMiniPlayerBeside: (selector: (s: { fold: { value: number }; pillWidth: number }) => unknown) => selector({ fold: { value: 0 }, pillWidth: 160 }),
    },
    "../../state/toasts/hooks": { usePageBarDark: () => false, usePageBarShown: () => "bar" },
    "./miniPlayerLook": { concentricArtCorners: () => ({}), MINI_PLAYER_GLYPH: { size: 16, box: 24, weight: "medium" }, materialMiniPlayerGlyph: () => "play", miniPlayerDark: () => false, miniPlayerGlyph: () => ({ pointSize: 16, weight: "medium" }), miniPlayerInk: () => ({ foreground: "#111", secondary: "#666", edge: "#ccc" }) },
    "./miniPlayerTokens": { MINI_PLAYER_BESIDE: { width: 88, height: 48, gap: 8, art: 32, artRadius: 8, glyph: 14, button: 36 } },
    "../../state/tabs/store": { useTabs: (selector: (s: { incognito: boolean }) => unknown) => selector({ incognito: false }) },
    "../ui": { chromeLayout: { barCastsShadow: true, barSideInset: 24 }, Favicon: Stub("Favicon"), floatingBarLayout: { control: 48 }, font: { subheadline: {}, footnote: {} }, PlateInk, PressInPlace, useDesign: () => "redesigned", useTheme: () => ({ dark: false }) },
    "../browsing/ChromeGlass": { ChromeGlass },
    "../ui/Symbol": { NativeGlyph: Stub("NativeGlyph") },
    "../ui/MaterialSymbol": { MaterialArtwork: Stub("MaterialArtwork") },
    "../ui/SystemGlyph": { systemGlyphsAvailable: () => true },
    "../ui/LookViews": { GlassSource: Stub("GlassSource"), PAGE_FROST: "page", START_FROST: "start", SURFACES_FROST: "surfaces" },
    "../../state/browse/store": { useBrowse: (selector: (s: { surface: string }) => unknown) => selector({ surface: "browsing" }) },
    "../../platform/lab": { labTrace: () => undefined },
    "../ui/useBottomBarLayout": { useBottomBarLayout: () => ({ span: { left: 24, right: 24 }, strip: null }) },
  });
  const miniPlayerTree = expandTree((miniPlayer.MiniPlayer as () => RenderedNode)());
  const miniPresses = findNodes(miniPlayerTree, (el) => el.type === PressInPlace);
  assert.equal(miniPresses.length, 8, "MiniPlayer renders card lead, 5 card controls, beside lead, and beside play/pause");
  for (const press of miniPresses) assert.equal(press.props.scales, false, `MiniPlayer control ${String(press.props.label)} disables press scale squish`);

  const tabGridCloseNodes = findJsxElements(resolve(BROWSING_DIR, "../tabs/TabGrid.tsx"), "Tappable").filter((el) => jsxStringProp(el, "testID") === "tabGridClose");
  assert.equal(tabGridCloseNodes.length, 1);
  assert.equal(jsxBoolProp(tabGridCloseNodes[0]!, "scales"), false, "TabGrid close button disables press scale squish");

  for (const rel of ["../search/StartPage.tsx", "../tabs/DeckBottomBar.tsx", "../tabs/DeckHeader.tsx"]) {
    const groups = findJsxElements(resolve(BROWSING_DIR, rel), "BarGlassGroup");
    assert.ok(groups.length > 0, `${rel} renders BarGlassGroup`);
    for (const group of groups) assert.equal(jsxBoolProp(group, "followsPage"), false, `${rel} locks BarGlassGroup appearance to its backdrop`);
  }
});

test("StartCircleButton fades NoticeDot with glyphFade in native glass mode while preserving dot position and fallback bar fade", () => {
  const startBarButtonsPath = resolve(BROWSING_DIR, "../search/StartBarButtons.tsx");
  const startPagePath = resolve(BROWSING_DIR, "../search/StartPage.tsx");
  const chromeButtonsPath = resolve(BROWSING_DIR, "../tabs/ChromeButtons.tsx");
  const buttonsCode = transpileCjs(startBarButtonsPath);
  const startPageCode = transpileCjs(startPagePath);
  const chromeButtonsCode = transpileCjs(chromeButtonsPath);
  const baseRequire = createRequire(startBarButtonsPath);
  const AnimatedView = Symbol("Animated.View");
  const NoticeDot = Symbol("NoticeDot");
  const PressInPlace = Symbol("PressInPlace");
  const BarGlass = Symbol("BarGlass");
  const BarGlassGroup = Symbol("BarGlassGroup");
  const PressedGlyph = Symbol("PressedGlyph");
  const PlateSystemGlyph = Symbol("PlateSystemGlyph");
  const View = Symbol("View");
  const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): RenderedNode => ({
    type,
    props: { ...(props ?? {}), ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }) },
  });
  const react = { Fragment: Symbol("Fragment"), createElement, useEffect: () => undefined, useState: <T,>(v: T) => [v, () => undefined] as const };
  const dotBesideGlyph = (side: number) => ({ position: "absolute", top: side / 2 - 14, right: side / 2 - 14 });
  const loadChromeButtons = () => {
    const mod = { exports: {} as Record<string, unknown> };
    const mocks: Record<string, unknown> = {
      react,
      "react-native": { StyleSheet: { create: <T,>(s: T) => s }, View },
      "../../state/app/haptics": { haptics: { barPress: () => undefined } },
      "react-native-reanimated": { __esModule: true, default: { View: AnimatedView }, useAnimatedStyle: (fn: () => unknown) => fn() },
      "../../state/browse/store": { newIncognitoTab: () => undefined, newRegularTab: () => undefined, newTab: () => undefined, reopenLastClosed: () => undefined },
      "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
      "../../state/tabs/hooks": { useCanReopen: () => false, useIncognito: () => false },
      "../../lib/sharedWords": { actionWords: { newTab: "New Tab", newIncognitoTab: "New Incognito Tab" }, incognitoWords: { closeIncognitoTabs: "Close" } },
      "../ui": { BarPlusGlyph: Symbol("BarPlusGlyph"), capsule: (n: number) => n / 2, controlSize: { bar: 48 }, iconRoles: { newTab: "plus" }, PlateInk: Symbol("PlateInk"), PlateSymbol: Symbol("PlateSymbol"), PlateSystemGlyph, PressInPlace, startLayout: { circleGlyph: 16 } },
      "../ui/MenuTrigger": { MenuTrigger: Symbol("MenuTrigger") },
      "../ui/PressInPlace": { PressedGlyph },
      "../browsing/ChromeGlass": { ChromeGlass: Symbol("ChromeGlass") },
      "../browsing/PlusSurface": { PlusSurface: Symbol("PlusSurface") },
      "../browsing/BarGlass": { usePlusTint: () => ({ glass: null }) },
      "../browsing/barTint": { usePlusMenuSpace: () => null },
    };
    const req = (spec: string) => (spec in mocks ? mocks[spec] : baseRequire(spec));
    new Function("require", "module", "exports", "React", chromeButtonsCode)(req, mod, mod.exports, react);
    return mod.exports as { FadingGlyphs: (p: Record<string, unknown>) => RenderedNode };
  };
  const { FadingGlyphs } = loadChromeButtons();
  const buttonMod = { exports: {} as Record<string, unknown> };
  const buttonMocks: Record<string, unknown> = {
    react,
    "react-native": { StyleSheet: { create: <T,>(s: T) => s } },
    "../../state/app/haptics": { haptics: { barPress: () => undefined } },
    "../ui": { barGlyphLayout: { circle: { pointSize: 16, weight: "medium", side: 18 } }, capsule: (n: number) => n / 2, controlSize: { bar: 48 }, PlateSystemGlyph, PressInPlace },
    "../ui/PressInPlace": { PressedGlyph },
    "../ui/sfSymbolNames": { SF_SYMBOL_NAMES: { gearshape: "gearshape" } },
    "../browsing/BarGlass": { BarGlass },
    "../tabs/ChromeButtons": { FadingGlyphs },
    "../settings/UpdateDot": { NoticeDot, dotBesideGlyph, withUpdateWords: (l: string, d: boolean) => (d ? `${l}, update` : l) },
  };
  new Function("require", "module", "exports", "React", buttonsCode)((s: string) => (s in buttonMocks ? buttonMocks[s] : baseRequire(s)), buttonMod, buttonMod.exports, react);
  const StartCircleButton = buttonMod.exports.StartCircleButton as (p: Record<string, unknown>) => RenderedNode;

  const glyphFade = { value: 0 };
  const nativeTree = expandTree(StartCircleButton({ icon: "gearshape", label: "Settings", testID: "startBarSettings", dark: false, incognito: false, dot: true, glyphFade, onPress: () => undefined }));
  const dotWrapper = findNodes(nativeTree, (el) => el.props?.testID === "startBarSettingsDotFade")[0]!;
  assert.ok(dotWrapper, "NoticeDot is wrapped in FadingGlyphs");
  const wrapperStyles = Array.isArray(dotWrapper.props.style) ? dotWrapper.props.style : [dotWrapper.props.style];
  const opacityEntry = wrapperStyles.find((s) => s && typeof s === "object" && "opacity" in (s as Record<string, unknown>)) as { opacity: number } | undefined;
  assert.equal(opacityEntry?.opacity, 0, "NoticeDot fades to opacity 0 when glyphFade reaches 0");
  const dotNode = findNodes(dotWrapper, (el) => el.type === NoticeDot)[0]!;
  assert.deepEqual(dotNode.props.style, dotBesideGlyph(48), "NoticeDot keeps its exact dotBesideGlyph placement");

  glyphFade.value = 1;
  const visibleTree = expandTree(StartCircleButton({ icon: "gearshape", label: "Settings", testID: "startBarSettings", dark: false, incognito: false, dot: true, glyphFade, onPress: () => undefined }));
  const visibleDotWrapper = findNodes(visibleTree, (el) => el.props?.testID === "startBarSettingsDotFade")[0]!;
  const visibleStyles = Array.isArray(visibleDotWrapper.props.style) ? visibleDotWrapper.props.style : [visibleDotWrapper.props.style];
  const visibleOpacity = visibleStyles.find((s) => s && typeof s === "object" && "opacity" in (s as Record<string, unknown>)) as { opacity: number } | undefined;
  assert.equal(visibleOpacity?.opacity, 1);

  const fallbackTree = expandTree(StartCircleButton({ icon: "gearshape", label: "Settings", testID: "startBarSettings", dark: false, incognito: false, dot: true, onPress: () => undefined }));
  const fallbackWrapper = findNodes(fallbackTree, (el) => el.props?.testID === "startBarSettingsDotFade")[0]!;
  const fallbackStyles = Array.isArray(fallbackWrapper.props.style) ? fallbackWrapper.props.style : [fallbackWrapper.props.style];
  assert.equal(fallbackStyles.find((s) => s && typeof s === "object" && "opacity" in (s as Record<string, unknown>)), undefined, "fallback mode leaves opacity to StartPage whole-bar fade");

  const renderStartPage = (systemGlass: boolean, trayUp: boolean) => {
    const mod = { exports: {} as Record<string, unknown> };
    const startPageMocks: Record<string, unknown> = {
      react,
      "react-native": { StyleSheet: { absoluteFill: {}, create: <T,>(s: T) => s }, useWindowDimensions: () => ({ width: 402, height: 874 }), View },
      "react-native-reanimated": { __esModule: true, default: { View: AnimatedView }, useAnimatedStyle: (fn: () => unknown) => fn(), useSharedValue: <T,>(v: T) => ({ value: v }), withTiming: (v: unknown) => v },
      "react-native-safe-area-context": { useSafeAreaInsets: () => ({ top: 59, right: 0, bottom: 34, left: 0 }) },
      "../../state/app/rootSize": { measuredOr: (_m: unknown, w: unknown) => w, useRootSize: () => null },
      "../../state/browse/store": { newTabFromStartPlus: () => undefined, openArchive: () => undefined, openSpaces: () => undefined, showDeck: () => undefined },
      "../../state/search/stageBar": { reportBarPill: () => () => undefined, START_PLUS_MORPH_IDS: { anchor: "searchStageStartPlus", face: "searchStageStartPlusFace" } },
      "../../state/search/hooks": { useSearchOpen: () => trayUp },
      "../../state/settings/hooks": { openSettings: () => undefined },
      "../../state/sync/hooks": { useSyncEnabled: () => false },
      "../../state/telemetry/telemetry": { countUsage: () => undefined },
      "../../state/tabs/hooks": { useHasTabs: () => true, useIncognito: () => false },
      "../../lib/sharedWords": { actionWords: { newTab: "New Tab", newIncognitoTab: "New Incognito Tab" }, destinationWords: { settings: "Settings", spaces: "Spaces", archive: "Archive" } },
      "../ui": { chromeLayout: { barSideInset: 24 }, controlSize: { bar: 48 }, floatingBarLayout: { gap: 12 }, FrostSource: Symbol("FrostSource"), GlassSource: Symbol("GlassSource"), iPhoneOr: <T,>(a: T) => a, space: { s: 8, l: 16 }, START_FROST: "start", startLayout: { barGap: 12, barPlus: { width: 120 } }, startMotion: { reduced: 100, rise: 200, trayScale: 0.96 }, tabsCurve: { easeOut: () => 0, depart: () => 0 }, tabsLayout: { menuWidth: 220 }, useBackdropDark: () => false, useReduceMotion: () => false },
      "../browsing/BarGlass": { BarGlassGroup, useBarSystemGlass: () => systemGlass },
      "../browsing/barTint": { UntintedBar: ({ children }: { children: unknown }) => children },
      "./StartBarButtons": { StartCircleButton },
      "../../state/appUpdate/store": { useUpdateDot: () => true },
      "../tabs/ChromeButtons": { PlusMenuButton: Symbol("PlusMenuButton") },
      "./StartSpaces": { StartMark: Symbol("StartMark"), StartSpaces: Symbol("StartSpaces"), startBarCenterY: () => 780 },
      "../ui/useBottomBarLayout": { useBottomBarLayout: () => ({ span: { left: 24, right: 24 }, strip: null }) },
      "../../state/tabs/store": { prepareArchive: () => undefined },
      "../../lib/bottomBarSpan": { barSpanCenter: () => 201, besideStrip: () => ({}), DUO_BAR: { button: 48 } },
    };
    const startReq = createRequire(startPagePath);
    new Function("require", "module", "exports", "React", startPageCode)((s: string) => (s in startPageMocks ? startPageMocks[s] : startReq(s)), mod, mod.exports, react);
    return expandTree((mod.exports.StartPage as () => RenderedNode)());
  };

  const nativeStartOpen = renderStartPage(true, true);
  const nativeStartBar = findNodes(nativeStartOpen, (el) => el.props?.testID === "startBar")[0]!;
  const nativeBarStyles = Array.isArray(nativeStartBar.props.style) ? nativeStartBar.props.style : [nativeStartBar.props.style];
  assert.equal(nativeBarStyles.find((s) => s && typeof s === "object" && "opacity" in (s as Record<string, unknown>)), undefined, "native glass StartPage omits whole-bar opacity");
  const nativeDotFade = findNodes(nativeStartOpen, (el) => el.props?.testID === "startBarSettingsDotFade")[0]!;
  const nativeDotStyles = Array.isArray(nativeDotFade.props.style) ? nativeDotFade.props.style : [nativeDotFade.props.style];
  assert.equal((nativeDotStyles.find((s) => s && typeof s === "object" && "opacity" in (s as Record<string, unknown>)) as { opacity: number } | undefined)?.opacity, 0, "native glass StartPage fades NoticeDot to 0 when tray opens");

  const fallbackStartOpen = renderStartPage(false, true);
  const fallbackStartBar = findNodes(fallbackStartOpen, (el) => el.props?.testID === "startBar")[0]!;
  const fallbackBarStyles = Array.isArray(fallbackStartBar.props.style) ? fallbackStartBar.props.style : [fallbackStartBar.props.style];
  assert.equal((fallbackBarStyles.find((s) => s && typeof s === "object" && "opacity" in (s as Record<string, unknown>)) as { opacity: number } | undefined)?.opacity, 0, "fallback StartPage keeps whole-bar opacity fade");
});
