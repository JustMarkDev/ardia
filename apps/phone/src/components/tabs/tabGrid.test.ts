import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import type { BrowserTab } from "../../state/tabs/tabModels.ts";

const TABS_DIR = dirname(fileURLToPath(import.meta.url));
const TAB_GRID_PATH = resolve(TABS_DIR, "TabGrid.tsx");
const TAB_GRID_LAYOUT_PATH = resolve(TABS_DIR, "tabGridLayout.ts");
const TAB_GRID_PLACE_PATH = resolve(TABS_DIR, "tabGridPlace.ts");
const TAB_GRID_SLOT_PATH = resolve(TABS_DIR, "tabGridSlot.ts");
const TAB_CARD_PATH = resolve(TABS_DIR, "tabCard.ts");
const DECK_CARD_PATH = resolve(TABS_DIR, "DeckCard.tsx");
const DECK_PULL_PATH = resolve(TABS_DIR, "../../lib/deckPull.ts");
const MOTION_PATH = resolve(TABS_DIR, "../ui/motion.ts");

type ElementNode = { type: unknown; key?: unknown; props: Record<string, unknown> };

type EffectEntry = { deps: unknown[] | undefined; cleanup?: (() => void) | void; fn: () => (() => void) | void };

function createStatefulReact() {
  const Fragment = Symbol("Fragment");
  let states: unknown[] = [];
  let refs: { current: unknown }[] = [];
  let memos: { value: unknown; deps: unknown[] | undefined }[] = [];
  let effects: EffectEntry[] = [];
  let layoutEffects: EffectEntry[] = [];
  let stateIndex = 0;
  let refIndex = 0;
  let memoIndex = 0;
  let effectIndex = 0;
  let layoutIndex = 0;
  const pendingEffects: { list: EffectEntry[]; idx: number; entry: EffectEntry }[] = [];

  const depsChanged = (prev: unknown[] | undefined, next: unknown[] | undefined) => {
    if (!prev || !next || prev.length !== next.length) return true;
    return prev.some((v, i) => !Object.is(v, next[i]));
  };

  const resetCursor = () => {
    stateIndex = 0;
    refIndex = 0;
    memoIndex = 0;
    effectIndex = 0;
    layoutIndex = 0;
  };

  const flushEffects = () => {
    while (pendingEffects.length > 0) {
      const next = pendingEffects.shift()!;
      const prev = next.list[next.idx];
      if (prev?.cleanup) prev.cleanup();
      next.entry.cleanup = next.entry.fn();
      next.list[next.idx] = next.entry;
    }
  };

  const unmount = () => {
    for (const e of [...layoutEffects, ...effects]) {
      if (e?.cleanup) e.cleanup();
    }
    states = [];
    refs = [];
    memos = [];
    effects = [];
    layoutEffects = [];
    pendingEffects.length = 0;
  };

  const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): ElementNode => {
    const cleanProps = { ...(props ?? {}) };
    const key = cleanProps.key;
    delete cleanProps.key;
    return {
      type,
      key,
      props: {
        ...cleanProps,
        ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }),
      },
    };
  };

  const react = {
    Fragment,
    createElement,
    memo: <T,>(component: T) => component,
    createContext: <T,>(value: T) => ({ current: value, Provider: Symbol("Provider") }),
    useContext: <T,>(ctx: { current: T }) => ctx.current,
    useState: <T,>(initial: T | (() => T)): [T, (next: T | ((prev: T) => T)) => void] => {
      const idx = stateIndex++;
      if (!(idx in states)) states[idx] = typeof initial === "function" ? (initial as () => T)() : initial;
      const setState = (next: T | ((prev: T) => T)) => {
        states[idx] = typeof next === "function" ? (next as (prev: T) => T)(states[idx] as T) : next;
      };
      return [states[idx] as T, setState];
    },
    useRef: <T,>(initial: T) => {
      const idx = refIndex++;
      if (!(idx in refs)) refs[idx] = { current: initial };
      return refs[idx] as { current: T };
    },
    useMemo: <T,>(factory: () => T, deps?: unknown[]) => {
      const idx = memoIndex++;
      const prev = memos[idx];
      if (!prev || depsChanged(prev.deps, deps)) {
        const value = factory();
        memos[idx] = { value, deps };
        return value;
      }
      return prev.value as T;
    },
    useCallback: <T,>(fn: T, deps?: unknown[]) => react.useMemo(() => fn, deps),
    useEffect: (fn: () => (() => void) | void, deps?: unknown[]) => {
      const idx = effectIndex++;
      const prev = effects[idx];
      if (!prev || depsChanged(prev.deps, deps)) pendingEffects.push({ list: effects, idx, entry: { deps, fn } });
    },
    useLayoutEffect: (fn: () => (() => void) | void, deps?: unknown[]) => {
      const idx = layoutIndex++;
      const prev = layoutEffects[idx];
      if (!prev || depsChanged(prev.deps, deps)) pendingEffects.push({ list: layoutEffects, idx, entry: { deps, fn } });
    },
  };

  return { react, resetCursor, flushEffects, unmount };
}

function loadTsModule(filePath: string, mocks: Record<string, unknown>): Record<string, unknown> {
  const source = readFileSync(filePath, "utf8");
  const { outputText } = ts.transpileModule(source, {
    fileName: filePath,
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.React, esModuleInterop: true },
  });
  const localRequire = createRequire(filePath);
  const mod: { exports: Record<string, unknown> } = { exports: {} };
  const requireFn = (specifier: string) => {
    if (Object.prototype.hasOwnProperty.call(mocks, specifier)) return mocks[specifier];
    return localRequire(specifier);
  };
  new Function("require", "module", "exports", "__filename", "__dirname", "React", outputText)(requireFn, mod, mod.exports, filePath, dirname(filePath), mocks.react);
  return mod.exports;
}

function findElements(node: unknown, predicate: (el: ElementNode) => boolean, out: ElementNode[] = []): ElementNode[] {
  if (!node || typeof node !== "object") return out;
  if (Array.isArray(node)) {
    for (const child of node) findElements(child, predicate, out);
    return out;
  }
  const el = node as ElementNode;
  if (el.props && predicate(el)) out.push(el);
  if (el.props && "children" in el.props) findElements(el.props.children, predicate, out);
  return out;
}

function makeTab(id: string, position: number, overrides: Partial<BrowserTab> = {}): BrowserTab {
  return {
    id,
    url: `https://${id}.example/`,
    title: `Title ${id}`,
    created: 1,
    lastActive: position + 1,
    archivedAt: null,
    position,
    profileSyncId: null,
    faviconUrl: null,
    themeColorHex: null,
    snapshotFileName: null,
    origin: "typed",
    receivedKey: null,
    receivedFromDevice: null,
    pinnedKey: null,
    isPrivate: false,
    ...overrides,
  };
}

type CapturedPan = {
  enabled: boolean;
  onStart?: () => void;
  onUpdate?: (event: { translationX: number }) => void;
  onEnd?: (event: { velocityX: number }, success: boolean) => void;
  onFinalize?: (event: unknown, success: boolean) => void;
};

function setupTabGrid(options: { platform?: "ios" | "android"; dragAvailable?: boolean } = {}) {
  const host = createStatefulReact();
  const platform = options.platform ?? "ios";
  const dragAvailable = options.dragAvailable ?? platform === "ios";
  const hapticsLog: string[] = [];
  const springs: { to: unknown; config: Record<string, unknown> }[] = [];
  const timings: { to: unknown; config: Record<string, unknown> }[] = [];
  const scrolledTo: number[] = [];
  const pans: CapturedPan[] = [];
  const animatedStyles: (() => Record<string, unknown>)[] = [];
  const sharedValues: { value: unknown }[] = [];
  const deckPullState = {
    stage: { value: 0 },
    id: { value: "" },
    target: { value: null as unknown },
    shrink: { value: 0 },
    pageLive: { value: false },
    steady: { value: false },
  };
  const slotMod = loadTsModule(TAB_GRID_SLOT_PATH, {});
  const motionMod = loadTsModule(MOTION_PATH, {
    "react-native": { Easing: { bezier: () => () => 0 }, Platform: { OS: platform } },
    "react-native-reanimated": { Easing: { bezier: () => () => 0, out: () => () => 0, cubic: () => 0 }, ReduceMotion: { Never: "never" }, withSpring: (v: unknown) => v, withTiming: (v: unknown) => v },
    "../../lib/sharedMotion": { CARD_MOVE_RESPONSE: 0.25, GLASS_FADE_MS: 150, SETTLE_RESPONSE: 0.22 },
    "../../lib/trayMotion": { TRAY_ARRIVAL: { response: 0.3, dampingFraction: 1 }, TRAY_LIFT: { landingDelayMs: 60 } },
  });
  const layoutMod = loadTsModule(TAB_GRID_LAYOUT_PATH, {
    "../ui/motion": motionMod,
    "../ui/tokens": { controlSize: { hitTarget: platform === "ios" ? 44 : 48 } },
    "./tabGridSlot": slotMod,
  });
  const placeMod = loadTsModule(TAB_GRID_PLACE_PATH, {});
  const deckPullLib = loadTsModule(DECK_PULL_PATH, {
    "./deckGeometry.ts": { deckLeading: () => 0, deckPileScale: () => 1, lerp: (a: number, b: number, t: number) => a + (b - a) * t },
    "./sharedMotion.ts": { CARD_MOVE_RESPONSE: 0.25, GLASS_FADE_MS: 150 },
  });
  const tabCardMod = loadTsModule(TAB_CARD_PATH, {
    "../../lib/deckGeometry": { DECK_HEADER: { maxFontScale: 1.3 } },
    "../../state/browse/deckHold": { useHeldWhileDeckHidden: () => false },
    "../../state/tabs/store": { useTabs: () => ({}) },
    "../ui": {
      screenReaderActions: (actions: { name: string; label?: string; run: () => void }[]) => ({
        accessibilityActions: actions.map(({ name, label }) => ({ name, label })),
        onAccessibilityAction: (event: { nativeEvent: { actionName: string } }) => actions.find((a) => a.name === event.nativeEvent.actionName)?.run(),
      }),
    },
    "../../lib/sharedWords": { pageWords: { untitledTab: "New Tab" } },
  });
  const View = Symbol("View");
  const Pressable = Symbol("Pressable");
  const Text = Symbol("Text");
  const AnimatedView = Symbol("AnimatedView");
  const AnimatedScrollView = Symbol("AnimatedScrollView");
  const TabDropView = Symbol("TabDropView");
  const GestureDetector = Symbol("GestureDetector");
  const Tappable = Symbol("Tappable");
  const CardMenu = Symbol("CardMenu");
  const mod = loadTsModule(TAB_GRID_PATH, {
    react: host.react,
    "../../state/app/haptics": {
      haptics: {
        barPress: () => hapticsLog.push("barPress"),
        tap: () => hapticsLog.push("tap"),
        tick: () => hapticsLog.push("tick"),
      },
    },
    "react-native": { Platform: { OS: platform }, Pressable, StyleSheet: { create: <T,>(s: T) => s }, Text, View },
    "react-native-gesture-handler": {
      Gesture: {
        Pan: () => {
          const pan: CapturedPan = { enabled: true };
          pans.push(pan);
          const chain = {
            withTestId: () => chain,
            enabled: (value: boolean) => {
              pan.enabled = value;
              return chain;
            },
            activeOffsetX: () => chain,
            failOffsetY: () => chain,
            onStart: (fn: () => void) => {
              pan.onStart = fn;
              return chain;
            },
            onUpdate: (fn: (event: { translationX: number }) => void) => {
              pan.onUpdate = fn;
              return chain;
            },
            onEnd: (fn: (event: { velocityX: number }, success: boolean) => void) => {
              pan.onEnd = fn;
              return chain;
            },
            onFinalize: (fn: (event: unknown, success: boolean) => void) => {
              pan.onFinalize = fn;
              return chain;
            },
          };
          return chain;
        },
      },
      GestureDetector,
    },
    "react-native-reanimated": {
      __esModule: true,
      default: { View: AnimatedView, ScrollView: AnimatedScrollView },
      cancelAnimation: () => undefined,
      runOnJS: (fn: unknown) => fn,
      runOnUI: (fn: unknown) => fn,
      scrollTo: (_ref: unknown, _x: number, y: number) => scrolledTo.push(y),
      useAnimatedReaction: () => undefined,
      useAnimatedRef: () => ({ current: null }),
      useAnimatedScrollHandler: (handlers: unknown) => handlers,
      useAnimatedStyle: (factory: () => Record<string, unknown>) => {
        animatedStyles.push(factory);
        return factory();
      },
      useSharedValue: (v: unknown) => {
        const ref = host.react.useRef({ value: v });
        if (!sharedValues.includes(ref.current)) sharedValues.push(ref.current);
        return ref.current;
      },
      withSpring: (to: unknown, config: Record<string, unknown>, cb?: (finished: boolean) => void) => {
        springs.push({ to, config });
        cb?.(true);
        return to;
      },
      withTiming: (to: unknown, config: Record<string, unknown>, cb?: (finished: boolean) => void) => {
        timings.push({ to, config });
        cb?.(true);
        return to;
      },
    },
    "@ardia/phone-native": { TabDropView, tabDragAvailable: () => dragAvailable },
    "../../lib/deckPull": deckPullLib,
    "../../lib/pageTone": { shownTone: () => ({ top: "#fff", bottom: "#fff" }) },
    "../../state/browse/deckHold": { useHeldDeckPicture: () => null, useHeldPageTone: () => null },
    "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
    "../../lib/sharedWords": { actionWords: { newTab: "New Tab", newIncognitoTab: "New Incognito Tab" } },
    "../../state/search/omnibox": { display: (url: string) => ({ host: url.replace(/^https?:\/\//, "").replace(/\/.*$/, "") }) },
    "../../lib/tabFace": { isUnseenReceived: () => false },
    "../ui": {
      capsule: (n: number) => n / 2,
      ChromeSurface: Symbol("ChromeSurface"),
      controlSize: { bar: 44 },
      FadeView: Symbol("FadeView"),
      font: { footnote: {} },
      shadowCss: () => "",
      smoothCorners: {},
      stroke: { chrome: 1 },
      PlateSymbol: Symbol("PlateSymbol"),
      TabFace: Symbol("TabFace"),
      Tappable,
      tabsMotion: { fade: 150 },
      usePressStyle: () => ({}),
      useBackdropDark: () => false,
      useTheme: () => ({ canvas: "#fff", dark: false, headerText: "#000", spaceAccentGlyph: "#00f", cardEdge: "#ccc" }),
    },
    "../browsing/ChromeGlass": { ChromeGlass: Symbol("ChromeGlass") },
    "../ui/motion": motionMod,
    "./DeckCard": { CardIcon: Symbol("CardIcon"), CardMenu, deckHeaderTitle: (_t: unknown, title: string) => title, ReceivedBadge: Symbol("ReceivedBadge") },
    "./tabCard": tabCardMod,
    "../ui/MenuTrigger": { nativeMenus: () => platform === "ios" },
    "./DeckHeader": { deckHeaderBottom: () => 56 },
    "./tabGridLayout": layoutMod,
    "./tabGridPlace": placeMod,
    "../../state/browse/deckPull": {
      deckPull: deckPullState,
      PULL_STAGE: { idle: 0, growing: 8 },
      releaseLiveDeckPreview: () => undefined,
    },
    "../../state/browse/deckTurn": { deckTurn: { live: { value: 0 } } },
  });

  const renderGrid = (props: Record<string, unknown>) => {
    host.resetCursor();
    const tree = (mod.TabGrid as (p: Record<string, unknown>) => unknown)(props);
    host.flushEffects();
    return tree;
  };

  const renderTile = (tileEl: ElementNode) => {
    const tileHost = createStatefulReact();
    const tilePans: CapturedPan[] = [];
    const tileSprings: { to: unknown; config: Record<string, unknown> }[] = [];
    const tileTimings: { to: unknown; config: Record<string, unknown> }[] = [];
    const tileStyles: (() => Record<string, unknown>)[] = [];
    const tileHaptics: string[] = [];
    const tileShared: { value: unknown }[] = [];
    const tileMod = loadTsModule(TAB_GRID_PATH, {
      react: tileHost.react,
      "../../state/app/haptics": {
        haptic: (event: string) => tileHaptics.push(event),
        haptics: {
          tap: () => tileHaptics.push("tap"),
          tick: () => tileHaptics.push("tick"),
        },
      },
      "react-native": { Platform: { OS: platform }, Pressable, StyleSheet: { create: <T,>(s: T) => s }, Text, View },
      "react-native-gesture-handler": {
        Gesture: {
          Pan: () => {
            const pan: CapturedPan = { enabled: true };
            tilePans.push(pan);
            const chain = {
              withTestId: () => chain,
              enabled: (value: boolean) => {
                pan.enabled = value;
                return chain;
              },
              activeOffsetX: () => chain,
              failOffsetY: () => chain,
              onStart: (fn: () => void) => {
                pan.onStart = fn;
                return chain;
              },
              onUpdate: (fn: (event: { translationX: number }) => void) => {
                pan.onUpdate = fn;
                return chain;
              },
              onEnd: (fn: (event: { velocityX: number }, success: boolean) => void) => {
                pan.onEnd = fn;
                return chain;
              },
              onFinalize: (fn: (event: unknown, success: boolean) => void) => {
                pan.onFinalize = fn;
                return chain;
              },
            };
            return chain;
          },
        },
        GestureDetector,
      },
      "react-native-reanimated": {
        __esModule: true,
        default: { View: AnimatedView, ScrollView: AnimatedScrollView },
        cancelAnimation: () => undefined,
        runOnJS: (fn: unknown) => fn,
        runOnUI: (fn: unknown) => fn,
        scrollTo: () => undefined,
        useAnimatedReaction: () => undefined,
        useAnimatedRef: () => ({ current: null }),
        useAnimatedScrollHandler: () => () => undefined,
        useAnimatedStyle: (factory: () => Record<string, unknown>) => {
          tileStyles.push(factory);
          return factory();
        },
        useSharedValue: (v: unknown) => {
          const ref = tileHost.react.useRef({ value: v });
          if (!tileShared.includes(ref.current)) tileShared.push(ref.current);
          return ref.current;
        },
        withSpring: (to: unknown, config: Record<string, unknown>, cb?: (finished: boolean) => void) => {
          tileSprings.push({ to, config });
          cb?.(true);
          return to;
        },
        withTiming: (to: unknown, config: Record<string, unknown>, cb?: (finished: boolean) => void) => {
          tileTimings.push({ to, config });
          cb?.(true);
          return to;
        },
      },
      "@ardia/phone-native": { TabDropView, tabDragAvailable: () => dragAvailable },
      "../../lib/deckPull": deckPullLib,
      "../../lib/pageTone": { shownTone: () => ({ top: "#fff", bottom: "#fff" }) },
      "../../state/browse/deckHold": { useHeldDeckPicture: () => null, useHeldPageTone: () => null },
      "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
      "../../lib/sharedWords": { actionWords: { newTab: "New Tab", newIncognitoTab: "New Incognito Tab" } },
      "../../state/search/omnibox": { display: (url: string) => ({ host: url.replace(/^https?:\/\//, "").replace(/\/.*$/, "") }) },
      "../../lib/tabFace": { isUnseenReceived: () => false },
      "../ui": {
        capsule: (n: number) => n / 2,
        ChromeSurface: Symbol("ChromeSurface"),
        controlSize: { bar: 44 },
        FadeView: Symbol("FadeView"),
        font: { footnote: {} },
        shadowCss: () => "",
        smoothCorners: {},
        stroke: { chrome: 1 },
        PlateSymbol: Symbol("PlateSymbol"),
        TabFace: Symbol("TabFace"),
        Tappable,
        tabsMotion: { fade: 150 },
        usePressStyle: () => ({}),
        useBackdropDark: () => false,
        useTheme: () => ({ canvas: "#fff", dark: false, headerText: "#000", spaceAccentGlyph: "#00f", cardEdge: "#ccc" }),
      },
      "../browsing/ChromeGlass": { ChromeGlass: Symbol("ChromeGlass") },
      "../ui/motion": motionMod,
      "./DeckCard": { CardIcon: Symbol("CardIcon"), CardMenu, deckHeaderTitle: (_t: unknown, title: string) => title, ReceivedBadge: Symbol("ReceivedBadge") },
      "./tabCard": tabCardMod,
      "../ui/MenuTrigger": { nativeMenus: () => platform === "ios" },
      "./DeckHeader": { deckHeaderBottom: () => 56 },
      "./tabGridLayout": layoutMod,
      "./tabGridPlace": placeMod,
      "../../state/browse/deckPull": {
        deckPull: deckPullState,
        PULL_STAGE: { idle: 0, growing: 8 },
        releaseLiveDeckPreview: () => undefined,
      },
      "../../state/browse/deckTurn": { deckTurn: { live: { value: 0 } } },
    });
    const dummyGrid = (tileMod.TabGrid as (p: Record<string, unknown>) => unknown)({
      tabs: [tileEl.props.tab],
      selectedId: (tileEl.props.tab as BrowserTab).id,
      geometry: portraitGeometry,
      reduceMotion: tileEl.props.reduceMotion,
      shown: true,
      onOpen: () => undefined,
      onClose: () => undefined,
    });
    const TileComponent = findElements(dummyGrid, (el) => typeof el.type === "function")[0]!.type as (p: Record<string, unknown>) => unknown;
    tileHost.unmount();
    tilePans.length = 0;
    tileSprings.length = 0;
    tileTimings.length = 0;
    tileStyles.length = 0;
    tileHaptics.length = 0;
    tileShared.length = 0;
    const render = (props: Record<string, unknown>) => {
      tileHost.resetCursor();
      tileStyles.length = 0;
      const tree = TileComponent(props);
      tileHost.flushEffects();
      return tree;
    };
    const initial = render(tileEl.props);
    return { initial, render, tilePans, tileSprings, tileTimings, tileStyles, tileHaptics, tileShared, CardMenu, Pressable, Tappable };
  };

  return { mod, host, layoutMod, placeMod, deckPullLib, deckPullState, hapticsLog, springs, timings, scrolledTo, pans, animatedStyles, sharedValues, renderGrid, renderTile, TabDropView, CardMenu, Pressable, Tappable };
}

const portraitGeometry = { safeTop: 59, height: 874, width: 402, barCenterY: 810, safeSide: 0, screenCorner: 55, cardCorner: 20 };
const landscapeGeometry = { safeTop: 0, height: 402, width: 874, barCenterY: 360, safeSide: 62, screenCorner: 55, cardCorner: 20 };
const duoGeometry = { safeTop: 24, height: 720, width: 540, barCenterY: 660, safeSide: 0, screenCorner: 20, cardCorner: 20 };

test("high-frequency grid reflow and crossfade springs are critically damped with overshoot clamping", () => {
  const { layoutMod } = setupTabGrid();
  const motion = layoutMod.tabGridMotion as { reflow: { stiffness: number; damping: number; mass: number; overshootClamping: boolean }; crossfade: { dampingFraction: number } };
  assert.equal(motion.reflow.overshootClamping, true);
  assert.ok(Math.abs(motion.reflow.damping - 2 * Math.sqrt(motion.reflow.stiffness * motion.reflow.mass)) < 1e-6);
  assert.equal(motion.crossfade.dampingFraction, 1);
});

test("TabGrid drag reorder ticks once per crossed slot, drops at the final drop coordinates, and never commits on cancel", () => {
  const ctx = setupTabGrid({ platform: "ios", dragAvailable: true });
  const tabs = [makeTab("a", 0), makeTab("b", 1024), makeTab("c", 2048), makeTab("d", 3072)];
  const moves: [string, string | null][] = [];
  const props = { tabs, selectedId: "a", geometry: portraitGeometry, reduceMotion: false, shown: true, onOpen: () => undefined, onClose: () => true, onMove: (id: string, before: string | null) => moves.push([id, before]) };

  let tree = ctx.renderGrid(props);
  const drop = findElements(tree, (el) => el.props.testID === "tabGridDrop")[0]!;
  const tiles = findElements(tree, (el) => typeof el.type === "function");
  const drag = tiles[0]!.props.drag as { onStart: (id: string) => void; onEnd: (id: string, moved: boolean) => void };
  const onMovePoint = drop.props.onTabDragMove as (p: { id: string; x: number; y: number }) => void;
  const onDropPoint = drop.props.onTabDrop as (p: { id: string; x: number; y: number }) => void;

  drag.onStart("a");
  tree = ctx.renderGrid(props);
  assert.equal(findElements(tree, (el) => typeof el.type === "function" && el.props.lifted === true).length, 1);

  onMovePoint({ id: "a", x: 300, y: 20 });
  onMovePoint({ id: "a", x: 300, y: 25 });
  assert.deepEqual(ctx.hapticsLog, ["tick"]);

  onDropPoint({ id: "a", x: 300, y: 500 });
  assert.deepEqual(moves, [["a", null]]);
  assert.deepEqual(ctx.hapticsLog, ["tick", "tap"]);
  drag.onEnd("a", true);
  tree = ctx.renderGrid(props);
  assert.equal(findElements(tree, (el) => typeof el.type === "function" && el.props.lifted === true).length, 0);

  moves.length = 0;
  ctx.hapticsLog.length = 0;
  drag.onStart("b");
  onMovePoint({ id: "b", x: 30, y: 20 });
  drag.onEnd("b", false);
  assert.deepEqual(moves, []);
  ctx.host.unmount();
});

test("TabGrid survives mid-drag tab deletion and clamps landing when another tab closes", () => {
  const ctx = setupTabGrid({ platform: "ios", dragAvailable: true });
  const tabs = [makeTab("a", 0), makeTab("b", 1024), makeTab("c", 2048)];
  const moves: [string, string | null][] = [];
  const baseProps = { selectedId: "a", geometry: portraitGeometry, reduceMotion: false, shown: true, onOpen: () => undefined, onClose: () => true, onMove: (id: string, before: string | null) => moves.push([id, before]) };

  let tree = ctx.renderGrid({ ...baseProps, tabs });
  const drop = findElements(tree, (el) => el.props.testID === "tabGridDrop")[0]!;
  const drag = findElements(tree, (el) => typeof el.type === "function")[0]!.props.drag as { onStart: (id: string) => void; onEnd: (id: string, moved: boolean) => void };
  const onMovePoint = drop.props.onTabDragMove as (p: { id: string; x: number; y: number }) => void;
  const onDropPoint = drop.props.onTabDrop as (p: { id: string; x: number; y: number }) => void;

  drag.onStart("a");
  onMovePoint({ id: "a", x: 30, y: 500 });
  tree = ctx.renderGrid({ ...baseProps, tabs: [tabs[0]!, tabs[1]!] });
  const landingAfterShrink = findElements(tree, (el) => el.props.testID === "tabGridDrop")[0]!.props.landing as { x: number; y: number; width: number } | null;
  assert.ok(landingAfterShrink !== null && landingAfterShrink.width > 0);

  tree = ctx.renderGrid({ ...baseProps, tabs: [tabs[1]!] });
  assert.equal(findElements(tree, (el) => el.props.testID === "tabGridDrop")[0]!.props.landing, null);
  onDropPoint({ id: "a", x: 30, y: 20 });
  assert.deepEqual(moves, []);
  ctx.host.unmount();
});

test("TabGrid blocks taps and swipes while dragging, and handles single-tab and empty grids", () => {
  const ctx = setupTabGrid({ platform: "ios", dragAvailable: true });
  const opened: string[] = [];
  const closed: string[] = [];
  const tab = makeTab("solo", 0);

  const emptyTree = ctx.renderGrid({ tabs: [], selectedId: null, geometry: portraitGeometry, reduceMotion: false, shown: true, onOpen: (id: string) => opened.push(id), onClose: (id: string) => { closed.push(id); return true; } });
  assert.equal(findElements(emptyTree, (el) => typeof el.type === "function").length, 0);
  assert.equal(findElements(emptyTree, (el) => el.props.testID === "tabGridScroll")[0]!.props.scrollsToTop, true);

  const soloTree = ctx.renderGrid({ tabs: [tab], selectedId: "solo", geometry: portraitGeometry, reduceMotion: false, shown: false, onOpen: (id: string) => opened.push(id), onClose: (id: string) => { closed.push(id); return true; } });
  assert.equal(findElements(soloTree, (el) => el.props.testID === "tabGridScroll")[0]!.props.scrollsToTop, false);
  const soloTileEl = findElements(soloTree, (el) => typeof el.type === "function")[0]!;
  const tile = ctx.renderTile({ ...soloTileEl, props: { ...soloTileEl.props, dragging: true } });
  assert.equal(tile.tilePans[0]!.enabled, false);
  const menuEl = findElements(tile.initial, (el) => el.type === tile.CardMenu)[0]!;
  const cardEl = (menuEl.props.children as (h: Record<string, unknown>) => ElementNode)({});
  (cardEl.props.onPress as () => void)();
  const closeEl = findElements(tile.initial, (el) => el.props.testID === "tabGridClose")[0]!;
  (closeEl.props.onPress as () => void)();
  assert.deepEqual(opened, []);
  assert.deepEqual(closed, []);
  assert.deepEqual(tile.tileHaptics, []);

  const ready = ctx.renderTile(soloTileEl);
  const readyClose = findElements(ready.initial, (el) => el.props.testID === "tabGridClose")[0]!;
  assert.equal(readyClose.props.scales, false);
  (readyClose.props.onPress as () => void)();
  assert.deepEqual(closed, ["solo"]);
  assert.deepEqual(ready.tileHaptics, ["land"]);
  ctx.host.unmount();
});

test("TabGridTile flick-to-close and swipe-cancel obey high-frequency motion and Reduce Motion, and Undo resets leaving state", () => {
  const ctx = setupTabGrid({ platform: "ios", dragAvailable: false });
  const tabs = [makeTab("a", 0), makeTab("b", 1024)];
  const closed: [string, boolean][] = [];
  const tree = ctx.renderGrid({
    tabs,
    selectedId: "a",
    geometry: portraitGeometry,
    reduceMotion: false,
    shown: true,
    onOpen: () => undefined,
    onClose: (id: string, swiped?: boolean) => {
      closed.push([id, Boolean(swiped)]);
      return true;
    },
  });
  const tileEl = findElements(tree, (el) => typeof el.type === "function")[0]!;

  const normal = ctx.renderTile(tileEl);
  normal.tilePans[0]!.onUpdate!({ translationX: -40 });
  normal.tilePans[0]!.onEnd!({ velocityX: 300 }, true);
  assert.equal(normal.tileSprings.at(-1)!.to, 0);
  assert.equal(normal.tileSprings.at(-1)!.config.overshootClamping, true);

  normal.tileSprings.length = 0;
  normal.tilePans[0]!.onUpdate!({ translationX: -120 });
  normal.tilePans[0]!.onEnd!({ velocityX: -900 }, true);
  assert.deepEqual(closed, [["a", true]]);
  assert.equal(normal.tileSprings.at(-1)!.config.overshootClamping, true);

  closed.length = 0;
  const reduced = ctx.renderTile({ ...tileEl, props: { ...tileEl.props, reduceMotion: true } });
  reduced.tilePans[0]!.onUpdate!({ translationX: -40 });
  reduced.tilePans[0]!.onEnd!({ velocityX: 100 }, true);
  assert.equal(reduced.tileSprings.length, 0);
  assert.equal(reduced.tileTimings.at(-1)!.to, 0);

  reduced.tileTimings.length = 0;
  reduced.tilePans[0]!.onUpdate!({ translationX: -120 });
  reduced.tilePans[0]!.onEnd!({ velocityX: -900 }, true);
  assert.deepEqual(closed, [["a", true]]);
  assert.equal(reduced.tileSprings.length, 0);
  assert.equal(reduced.tileTimings.at(-1)!.to, 0);

  reduced.render({ ...tileEl.props, reduceMotion: true, leaving: { tab: tabs[0]!, index: 0, swiped: true } });
  reduced.render({ ...tileEl.props, reduceMotion: true, leaving: null });
  assert.equal(reduced.tileShared[2]!.value, 0);
  assert.equal(reduced.tileShared[3]!.value, 1);

  const refused = ctx.renderTile({ ...tileEl, props: { ...tileEl.props, onLeave: () => false } });
  refused.tilePans[0]!.onUpdate!({ translationX: -120 });
  refused.tilePans[0]!.onEnd!({ velocityX: -900 }, true);
  assert.equal(refused.tileShared[2]!.value, 0);
  assert.equal(refused.tileShared[3]!.value, 1);
  ctx.host.unmount();
});

test("TabGrid zoom geometry works across portrait, landscape, Duo, hides off-screen tiles, and avoids Reduce Motion blanking", () => {
  for (const geometry of [portraitGeometry, landscapeGeometry, duoGeometry]) {
    const ctx = setupTabGrid({ platform: "ios", dragAvailable: false });
    const tabs = Array.from({ length: 40 }, (_, i) => makeTab(`t${i}`, i * 1024));
    const places: { current: { frameOf: (id: string) => { centerX: number; centerY: number; width: number; height: number; corner: number } | null } | null } = { current: null };
    const tree = ctx.renderGrid({ tabs, selectedId: "t0", geometry, reduceMotion: false, shown: true, places, onOpen: () => undefined, onClose: () => true });
    const first = places.current!.frameOf("t0")!;
    assert.ok(first !== null);
    assert.ok(first.width > 0 && first.height > 0);
    assert.ok(first.corner >= 0 && first.corner <= Math.min(first.width, first.height) / 2);
    assert.equal(places.current!.frameOf("t39"), null);

    ctx.deckPullState.stage.value = 8;
    ctx.deckPullState.id.value = "t0";
    ctx.deckPullState.steady.value = true;
    const tileEl = findElements(tree, (el) => typeof el.type === "function")[0]!;
    const tile = ctx.renderTile(tileEl);
    assert.equal(tile.tileStyles[1]!().opacity, 1);

    ctx.deckPullState.steady.value = false;
    assert.equal(tile.tileStyles[1]!().opacity, 0);
    ctx.host.unmount();
  }
});

test("VoiceOver accessibility actions expose activate, close, Move Earlier and Move Later with boundary guards", () => {
  const ctx = setupTabGrid({ platform: "ios", dragAvailable: false });
  const tabs = [makeTab("a", 0), makeTab("b", 1024), makeTab("c", 2048)];
  const moves: [string, string | null][] = [];
  const tree = ctx.renderGrid({ tabs, selectedId: "b", geometry: portraitGeometry, reduceMotion: false, shown: true, onOpen: () => undefined, onClose: () => true, onMove: (id: string, before: string | null) => moves.push([id, before]) });
  const tileEls = findElements(tree, (el) => typeof el.type === "function");

  const actionNames = (tileEl: ElementNode) => {
    const rendered = ctx.renderTile(tileEl);
    const menuEl = findElements(rendered.initial, (el) => el.type === rendered.CardMenu)[0]!;
    const cardEl = (menuEl.props.children as (h: Record<string, unknown>) => ElementNode)({});
    return {
      names: (cardEl.props.accessibilityActions as { name: string }[]).map((a) => a.name),
      run: (name: string) => (cardEl.props.onAccessibilityAction as (e: { nativeEvent: { actionName: string } }) => void)({ nativeEvent: { actionName: name } }),
    };
  };

  assert.deepEqual(actionNames(tileEls[0]!).names, ["activate", "close", "moveLater"]);
  const middle = actionNames(tileEls[1]!);
  assert.deepEqual(middle.names, ["activate", "close", "moveEarlier", "moveLater"]);
  assert.deepEqual(actionNames(tileEls[2]!).names, ["activate", "close", "moveEarlier"]);

  middle.run("moveEarlier");
  middle.run("moveLater");
  assert.deepEqual(moves, [["b", "a"], ["b", null]]);

  const searchingTree = ctx.renderGrid({ tabs, selectedId: "b", geometry: portraitGeometry, reduceMotion: false, shown: true, onOpen: () => undefined, onClose: () => true, onMove: undefined });
  const searchingMiddle = findElements(searchingTree, (el) => typeof el.type === "function")[1]!;
  assert.deepEqual(actionNames(searchingMiddle).names, ["activate", "close"]);
  ctx.host.unmount();
});

test("TabGrid virtualizes 100 tabs to a small mounted window and recovers row 0 when search shrinks the list", () => {
  const ctx = setupTabGrid({ platform: "ios", dragAvailable: true });
  const hundred = Array.from({ length: 100 }, (_, i) => makeTab(`t${i}`, i * 1024));
  let tree = ctx.renderGrid({ tabs: hundred, selectedId: "t50", geometry: portraitGeometry, reduceMotion: false, shown: true, onOpen: () => undefined, onClose: () => true, onMove: () => undefined });
  const mountedAt100 = findElements(tree, (el) => typeof el.type === "function");
  assert.ok(mountedAt100.length > 0 && mountedAt100.length <= 20, `expected bounded mount window, got ${mountedAt100.length}`);

  const narrowed = hundred.slice(0, 3);
  tree = ctx.renderGrid({ tabs: narrowed, selectedId: "t0", geometry: portraitGeometry, reduceMotion: false, shown: true, onOpen: () => undefined, onClose: () => true, onMove: undefined });
  const mountedAfterSearch = findElements(tree, (el) => typeof el.type === "function").map((el) => (el.props.tab as BrowserTab).id);
  assert.deepEqual(mountedAfterSearch, ["t0", "t1", "t2"]);
  ctx.host.unmount();
});

test("cardDragItem restricts Incognito and non-http tabs to local in-app reordering with no leaked URL or title", () => {
  const stub = () => undefined;
  const deckCard = loadTsModule(DECK_CARD_PATH, {
    react: { memo: <T,>(c: T) => c, useRef: (v: unknown) => ({ current: v }) },
    "react-native": { PixelRatio: { get: () => 3 }, Platform: { OS: "ios", select: (s: { default?: unknown }) => s.default }, Pressable: Symbol("Pressable"), StyleSheet: { create: <T,>(s: T) => s }, Text: Symbol("Text"), View: Symbol("View") },
    "react-native-reanimated": { __esModule: true, default: { View: Symbol("AnimatedView") }, useAnimatedStyle: () => ({}), useAnimatedProps: () => ({}), useDerivedValue: stub, useSharedValue: stub },
    "../../lib/deckGeometry": { DECK: {}, deckCardTransform: stub, deckHeaderPlacement: stub, deckHeaderTitle: stub, deckLeavePose: stub, DECK_HEADER: { maxFontScale: 1.3 }, deckSlot: stub },
    "../../lib/deckPull": { pullPagePose: stub, pullTuck: stub },
    "../../lib/sharedMotion": { CARD_MOVE_RESPONSE: 0.25 },
    "../../lib/pageTone": { shownTone: stub },
    "../../lib/shownSnapshots": { snapshotPageTop: stub },
    "../../lib/tabFace": { isUnseenReceived: () => false },
    "../../platform/lab": { isLabBuild: () => false },
    "../../state/app/haptics": { haptics: {} },
    "../../state/app/interactionPerf": { countRender: stub },
    "../../state/app/launchFlags": { launchArguments: () => ({}) },
    "../../state/browse/archiveCard": { hideArchiveCard: stub },
    "../../state/browse/deckHold": { useHeldDeckPicture: stub, useHeldPageTone: stub },
    "../../state/browse/destination": { holdDestinationFace: stub },
    "../../state/browse/menuCounts": { countNativeMenu: stub },
    "../../state/browse/store": { OPENING_COVER_ID: "", useBrowse: stub },
    "../../state/browse/tabMenus": { canShareTab: (tab: BrowserTab) => /^https?:\/\//i.test(tab.url), copyTabLink: stub, shareTab: stub },
    "../../state/browse/tabSwitch": { tabSwitchCuts: () => false },
    "../../state/search/omnibox": { display: () => ({ host: "example.com" }) },
    "../../state/settings/nav": { openSettings: stub },
    "../../state/sync/actions": { pinToMac: stub, sendTab: stub },
    "../../state/sync/hooks": { useIsPinned: () => false, useMoveSpaces: () => [], useSendTargets: () => [], useSyncEnabled: () => false },
    "../../state/tabs/hooks": { useTabSpaces: () => [] },
    "../../state/tabs/spaces": { moveTargets: () => [] },
    "../../state/tabs/store": { moveTabToSpace: stub },
    "../../lib/sharedWords": { actionWords: {}, destinationWords: {}, pageWords: {} },
    "../ui": { accentGlowCss: stub, barHeight: stub, concentricRadius: stub, elevation: { stack: { android: 0, light: "#000" } }, FadeView: Symbol("FadeView"), Favicon: Symbol("Favicon"), font: {}, iPhoneOr: stub, iconRoles: {}, motionReportsNearEnd: stub, MotionView: Symbol("MotionView"), shadowCss: stub, smoothCorners: {}, space: {}, Symbol: Symbol("Symbol"), IncognitoSpecs: Symbol("IncognitoSpecs"), TabFace: Symbol("TabFace"), tabsInk: {}, tabsLayout: {}, useDesign: stub, usePageUnderBars: stub, useTheme: stub, isDarkColor: stub },
    "../ui/MenuTrigger": { MenuTrigger: Symbol("MenuTrigger"), nativeMenu: stub, nativeMenus: () => true, spaceSystemImage: stub },
    "@ardia/phone-native": { ContextMenuView: Symbol("ContextMenuView") },
    "./tabCard": { CARD_MENU_ACTION: "Tab Options", CLOSE_TAB: "Close Tab", tabCardAccess: stub, tabCardTitle: stub, tabCardTitleText: {} },
  });
  const cardDragItem = deckCard.cardDragItem as (tab: BrowserTab) => { id: string; url: string; title: string; localOnly?: boolean };

  assert.deepEqual(cardDragItem(makeTab("pub", 0, { url: "https://ardia.dev/", title: "Ardia" })), { id: "pub", url: "https://ardia.dev/", title: "Ardia", localOnly: false });
  assert.deepEqual(cardDragItem(makeTab("priv", 0, { url: "https://secret.example/", title: "Secret", isPrivate: true })), { id: "priv", url: "", title: "", localOnly: true });
  assert.deepEqual(cardDragItem(makeTab("blank", 0, { url: "about:blank", title: "New Tab" })), { id: "blank", url: "", title: "", localOnly: true });
});

test("TabGrid places a trailing + button after the last tab, expands scroll height when starting a new row, and opens a new tab on press", () => {
  const ctx = setupTabGrid({ platform: "ios", dragAvailable: false });
  const tabs = [makeTab("a", 0), makeTab("b", 1)];
  let opened = 0;
  const onNewTab = () => {
    opened += 1;
  };
  const withoutNewTab = ctx.renderGrid({
    tabs,
    selectedId: "b",
    geometry: portraitGeometry,
    reduceMotion: false,
    shown: true,
    onOpen: () => undefined,
    onClose: () => undefined,
  });
  const heightWithout = (findElements(withoutNewTab, (el) => el.props.testID === "tabGridScroll")[0]!.props.contentContainerStyle as { height: number }).height;
  assert.equal(findElements(withoutNewTab, (el) => el.key === "tab-grid-new-tab").length, 0);

  const ctxWith = setupTabGrid({ platform: "ios", dragAvailable: false });
  const withNewTab = ctxWith.renderGrid({
    tabs,
    selectedId: "b",
    geometry: portraitGeometry,
    reduceMotion: false,
    shown: true,
    onOpen: () => undefined,
    onClose: () => undefined,
    onNewTab,
  });
  const heightWith = (findElements(withNewTab, (el) => el.props.testID === "tabGridScroll")[0]!.props.contentContainerStyle as { height: number }).height;
  assert.ok(heightWith > heightWithout, "2 tabs in 2 columns push the trailing + tile onto row 2");
  const newTabEl = findElements(withNewTab, (el) => el.key === "tab-grid-new-tab")[0]!;
  assert.equal(newTabEl.props.index, 2);

  const NewTabTile = newTabEl.type as (p: Record<string, unknown>) => unknown;
  ctxWith.host.resetCursor();
  const rendered = NewTabTile(newTabEl.props);
  const button = findElements(rendered, (el) => el.props.testID === "tabGridNewTab")[0]!;
  assert.equal(button.props.accessibilityLabel, "New Tab");
  (button.props.onPress as () => void)();
  assert.equal(opened, 1);

  ctxWith.host.resetCursor();
  const incognitoRendered = NewTabTile({ ...newTabEl.props, incognito: true, opensIncognito: true });
  const incognitoButton = findElements(incognitoRendered, (el) => el.props.testID === "tabGridNewTab")[0]!;
  assert.equal(incognitoButton.props.accessibilityLabel, "New Incognito Tab");

  ctxWith.host.resetCursor();
  const leavingIncognitoRendered = NewTabTile({ ...newTabEl.props, incognito: true, opensIncognito: false });
  const leavingIncognitoButton = findElements(leavingIncognitoRendered, (el) => el.props.testID === "tabGridNewTab")[0]!;
  assert.equal(leavingIncognitoButton.props.accessibilityLabel, "New Tab");

  ctxWith.host.resetCursor();
  const draggingRendered = NewTabTile({ ...newTabEl.props, dragging: true });
  const draggingButton = findElements(draggingRendered, (el) => el.props.testID === "tabGridNewTab")[0]!;
  assert.equal(draggingButton.props.disabled, true);
  (draggingButton.props.onPress as () => void)();
  assert.equal(opened, 1);

  const ctxEmpty = setupTabGrid({ platform: "ios", dragAvailable: false });
  const empty = ctxEmpty.renderGrid({
    tabs: [],
    selectedId: null,
    geometry: portraitGeometry,
    reduceMotion: false,
    shown: true,
    onOpen: () => undefined,
    onClose: () => undefined,
    onNewTab,
  });
  assert.equal(findElements(empty, (el) => el.key === "tab-grid-new-tab").length, 0);
});
