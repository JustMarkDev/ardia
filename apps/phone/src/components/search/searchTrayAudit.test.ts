import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import * as barNavLayout from "../../lib/barNavLayout.ts";
import { centeredSheetFrame } from "../../lib/sheetFrame.ts";

const SEARCH_DIR = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(SEARCH_DIR, "../../../../..");
const TRAY_INPUT_PATH = resolve(SEARCH_DIR, "TrayInput.tsx");
const NEW_TAB_PINS_PATH = resolve(SEARCH_DIR, "NewTabPins.tsx");
const SEARCH_TRAY_PATH = resolve(SEARCH_DIR, "SearchTray.tsx");
const FLOATING_BAR_PATH = resolve(SEARCH_DIR, "../browsing/FloatingBar.tsx");
const BROWSING_DIR = resolve(SEARCH_DIR, "../browsing");
const SEARCH_STATE_DIR = resolve(SEARCH_DIR, "../../state/search");
const SEARCH_STAGE_SWIFT_PATH = resolve(REPO_ROOT, "packages/phone/ios/SearchStageModule.swift");

type ElementNode = {
  type: unknown;
  props: Record<string, unknown>;
};

type ContextBox<T = unknown> = {
  current: T;
  Provider: { __providerFor: ContextBox<T> };
};

type MemoSlot = { kind: "memo"; deps: readonly unknown[] | undefined; value: unknown };
type EffectSlot = { kind: "effect"; deps: readonly unknown[] | undefined; cleanup?: () => void };

type HookSlot =
  | { kind: "state"; value: unknown }
  | MemoSlot
  | { kind: "ref"; current: unknown }
  | EffectSlot;

function createHookRuntime() {
  const slots: HookSlot[] = [];
  const effects: (() => void)[] = [];
  let cursor = 0;

  const nextSlot = <T extends HookSlot>(init: () => T): T => {
    const index = cursor++;
    if (index >= slots.length) slots.push(init());
    return slots[index] as T;
  };

  const depsChanged = (prev: readonly unknown[] | undefined, next: readonly unknown[] | undefined): boolean => {
    if (!prev || !next || prev.length !== next.length) return true;
    return prev.some((value, index) => !Object.is(value, next[index]));
  };

  const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): ElementNode => ({
    type,
    props: {
      ...(props ?? {}),
      ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }),
    },
  });

  const Fragment = Symbol("Fragment");

  const createContext = <T,>(defaultValue: T): ContextBox<T> => {
    const context: ContextBox<T> = { current: defaultValue, Provider: null as unknown as { __providerFor: ContextBox<T> } };
    context.Provider = { __providerFor: context };
    return context;
  };

  const react = {
    Fragment,
    createElement,
    createContext,
    memo: <T,>(component: T) => component,
    forwardRef: <T,>(render: T) => render,
    startTransition: (fn: () => void) => fn(),
    useContext: <T,>(context: ContextBox<T>) => context.current,
    useState: <T,>(initial: T | (() => T)): [T, (next: T | ((prev: T) => T)) => void] => {
      const slot = nextSlot(() => ({ kind: "state" as const, value: typeof initial === "function" ? (initial as () => T)() : initial }));
      const setState = (next: T | ((prev: T) => T)) => {
        slot.value = typeof next === "function" ? (next as (prev: T) => T)(slot.value as T) : next;
      };
      return [slot.value as T, setState];
    },
    useMemo: <T,>(factory: () => T, deps?: readonly unknown[]): T => {
      const slot = nextSlot<MemoSlot>(() => ({ kind: "memo", deps: undefined, value: undefined }));
      if (depsChanged(slot.deps, deps)) {
        slot.value = factory();
        slot.deps = deps;
      }
      return slot.value as T;
    },
    useCallback: <T,>(fn: T, deps?: readonly unknown[]): T => {
      const slot = nextSlot<MemoSlot>(() => ({ kind: "memo", deps: undefined, value: undefined }));
      if (depsChanged(slot.deps, deps)) {
        slot.value = fn;
        slot.deps = deps;
      }
      return slot.value as T;
    },
    useRef: <T,>(initial: T) => nextSlot(() => ({ kind: "ref" as const, current: initial })),
    useImperativeHandle: (ref: { current: unknown } | ((v: unknown) => void) | null | undefined, init: () => unknown) => {
      const value = init();
      if (typeof ref === "function") ref(value);
      else if (ref) ref.current = value;
    },
    useEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
      const slot = nextSlot<EffectSlot>(() => ({ kind: "effect", deps: undefined }));
      if (depsChanged(slot.deps, deps)) {
        slot.deps = deps;
        effects.push(() => {
          slot.cleanup?.();
          const cleanup = effect();
          slot.cleanup = typeof cleanup === "function" ? cleanup : undefined;
        });
      }
    },
    useLayoutEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
      const slot = nextSlot<EffectSlot>(() => ({ kind: "effect", deps: undefined }));
      if (depsChanged(slot.deps, deps)) {
        slot.deps = deps;
        effects.push(() => {
          slot.cleanup?.();
          const cleanup = effect();
          slot.cleanup = typeof cleanup === "function" ? cleanup : undefined;
        });
      }
    },
    useSyncExternalStore: <T,>(_sub: () => () => void, snap: () => T) => snap(),
  };

  const render = <P,>(component: (props: P, ref?: unknown) => unknown, props: P, ref?: unknown): unknown => {
    cursor = 0;
    return component(props, ref);
  };

  const flushEffects = () => {
    while (effects.length > 0) {
      const run = effects.shift()!;
      run();
    }
  };

  const reset = () => {
    slots.length = 0;
    effects.length = 0;
    cursor = 0;
  };

  return { react, render, flushEffects, reset };
}

function loadTsxModule(filePath: string, mocks: Record<string, unknown>, react: Record<string, unknown>): Record<string, unknown> {
  const source = readFileSync(filePath, "utf8");
  const { outputText } = ts.transpileModule(source, {
    fileName: filePath,
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      jsx: ts.JsxEmit.React,
      esModuleInterop: true,
    },
  });
  const baseRequire = createRequire(filePath);
  const exportsObj: Record<string, unknown> = {};
  const moduleObj = { exports: exportsObj };
  const customRequire = (specifier: string): unknown => {
    if (specifier === "react") return react;
    if (specifier in mocks) return mocks[specifier];
    return baseRequire(specifier);
  };
  const fn = new Function("require", "module", "exports", "React", outputText) as (
    req: (s: string) => unknown,
    mod: { exports: Record<string, unknown> },
    exp: Record<string, unknown>,
    r: Record<string, unknown>,
  ) => void;
  fn(customRequire, moduleObj, exportsObj, react);
  return moduleObj.exports;
}

function walkElements(node: unknown, visit: (el: ElementNode) => void): void {
  if (node === null || node === undefined || typeof node !== "object") return;
  if (Array.isArray(node)) {
    for (const item of node) walkElements(item, visit);
    return;
  }
  const el = node as ElementNode;
  if ("type" in el && "props" in el) {
    visit(el);
    walkElements(el.props.children, visit);
  }
}

function findByTestID(root: unknown, testID: string): ElementNode[] {
  const found: ElementNode[] = [];
  walkElements(root, (el) => {
    if (el.props.testID === testID) found.push(el);
  });
  return found;
}

function Stub(name: string) {
  const fn = (props: Record<string, unknown>) => ({ type: name, props });
  Object.defineProperty(fn, "name", { value: name });
  return fn;
}

function isProvider(type: unknown): type is { __providerFor: ContextBox } {
  return typeof type === "object" && type !== null && "__providerFor" in type;
}

function createGestureMock() {
  const chain = (): Record<string, unknown> => {
    const api: Record<string, unknown> = {};
    const self = () => api;
    for (const key of ["withTestId", "enabled", "maxDistance", "maxDuration", "minDuration", "shouldCancelWhenOutside", "activeOffsetY", "failOffsetX", "simultaneousWithExternalGesture", "onBegin", "onStart", "onUpdate", "onChange", "onEnd", "onFinalize", "onTouchesDown", "onTouchesUp", "onTouchesCancelled"]) {
      api[key] = self;
    }
    return api;
  };
  return {
    Gesture: { Tap: chain, Pan: chain, LongPress: chain, Manual: chain, Native: chain, Race: chain, Simultaneous: chain },
    GestureDetector: Stub("GestureDetector"),
  };
}

function createReanimatedMock() {
  const fade = { duration: () => fade, easing: () => fade, reduceMotion: () => fade };
  return {
    __esModule: true,
    default: {
      View: Stub("AnimatedView"),
      Text: Stub("AnimatedText"),
      ScrollView: Stub("AnimatedScrollView"),
      createAnimatedComponent: (c: unknown) => c,
    },
    cancelAnimation: () => undefined,
    FadeIn: fade,
    FadeInLeft: fade,
    FadeOut: fade,
    FadeOutLeft: fade,
    ReduceMotion: { System: "system" },
    runOnJS: (fn: (...args: unknown[]) => unknown) => fn,
    runOnUI: (fn: (...args: unknown[]) => unknown) => fn,
    useAnimatedProps: (fn: () => Record<string, unknown>) => fn(),
    useAnimatedReaction: () => undefined,
    useAnimatedStyle: (fn: () => Record<string, unknown>) => fn(),
    useDerivedValue: (fn: () => unknown) => ({ value: fn() }),
    useSharedValue: <T,>(value: T) => ({ value, get: () => value, set: (v: T) => v }),
    withSpring: <T,>(v: T) => v,
    withTiming: <T,>(v: T) => v,
  };
}

test("SearchStageModule keeps modal trapping on SearchStageView alone so VoiceOver reaches Close Search, pins, and suggestions", () => {
  const swift = readFileSync(SEARCH_STAGE_SWIFT_PATH, "utf8");
  assert.match(swift, /accessibilityViewIsModal = isShown/);
  assert.match(swift, /panel\.accessibilityViewIsModal = false/);
  assert.doesNotMatch(swift, /panel\.accessibilityViewIsModal = isShown/);
});

test("TrayInput skips redundant mount setText on iOS and cancels Android mount setText after an early keystroke", () => {
  const runCase = (os: "ios" | "android", typeBeforeEffect: boolean) => {
    const runtime = createHookRuntime();
    const setTextCalls: { text: string; selectsAll: boolean }[] = [];
    const CompletingField = (props: Record<string, unknown>, ref: unknown) => {
      if (ref && typeof ref === "object" && "current" in ref) {
        (ref as { current: unknown }).current = {
          focus: () => undefined,
          blur: () => undefined,
          setText: (text: string, selectsAll: boolean) => setTextCalls.push({ text, selectsAll }),
        };
      }
      return { type: "CompletingField", props };
    };
    const mod = loadTsxModule(
      TRAY_INPUT_PATH,
      {
        "react-native": { Platform: { OS: os }, TextInput: Stub("TextInput") },
        "react-native-reanimated": createReanimatedMock(),
        "../../lib/color": { withAlpha: (c: string) => c },
        "../../lib/inlineOffer": { inlineOffer: () => null },
        "../../platform/completingField": { CompletingField, completingFieldIsNative: () => true },
        "../../state/search/hooks": { useSearchCompletedFor: () => "", useSearchCompletion: () => null },
        "../../state/tabs/store": { useTabs: { getState: () => ({ incognito: false }) } },
        "../../state/telemetry/telemetry": { countUsage: () => undefined },
        "../ui": { font: { title3: { fontSize: 17 } } },
        "./searchPanelTokens": { searchPanel: { maxTextScale: 1.35 } },
      },
      runtime.react,
    );
    const TrayInput = mod.TrayInput as (props: Record<string, unknown>, ref?: unknown) => ElementNode;
    const typedEvents: string[] = [];
    const tree = runtime.render(TrayInput, {
      start: "https://example.com",
      selectsStart: true,
      color: "#000",
      placeholderColor: "#666",
      accent: "#00f",
      keyboardAppearance: "default",
      onTyped: (value: string) => typedEvents.push(value),
      onSubmit: () => undefined,
      style: {},
    }) as ElementNode;
    const fieldNode = runtime.render(tree.type as (p: Record<string, unknown>, r?: unknown) => ElementNode, tree.props) as ElementNode;
    CompletingField(fieldNode.props, fieldNode.props.ref);
    if (typeBeforeEffect) {
      (fieldNode.props.onTypedChange as (next: string) => void)("a");
    }
    runtime.flushEffects();
    return { setTextCalls, typedEvents, selectsAllOnFocus: fieldNode.props.selectsAllOnFocus };
  };

  const iosUntouched = runCase("ios", false);
  assert.equal(iosUntouched.selectsAllOnFocus, true);
  assert.deepEqual(iosUntouched.setTextCalls, []);

  const iosTypedEarly = runCase("ios", true);
  assert.deepEqual(iosTypedEarly.setTextCalls, []);
  assert.deepEqual(iosTypedEarly.typedEvents, ["a"]);

  const androidUntouched = runCase("android", false);
  assert.deepEqual(androidUntouched.setTextCalls, [{ text: "https://example.com", selectsAll: true }]);

  const androidTypedEarly = runCase("android", true);
  assert.deepEqual(androidTypedEarly.setTextCalls, []);
  assert.deepEqual(androidTypedEarly.typedEvents, ["a"]);
});

test("PlainInput clears its controlled initial selection on the first early keystroke", () => {
  const runtime = createHookRuntime();
  const mod = loadTsxModule(
    TRAY_INPUT_PATH,
    {
      "react-native": { Platform: { OS: "ios" }, TextInput: Stub("TextInput") },
      "react-native-reanimated": createReanimatedMock(),
      "../../lib/color": { withAlpha: (c: string) => c },
      "../../lib/inlineOffer": { inlineOffer: () => null },
      "../../platform/completingField": { CompletingField: Stub("CompletingField"), completingFieldIsNative: () => false },
      "../../state/search/hooks": { useSearchCompletedFor: () => "", useSearchCompletion: () => null },
      "../../state/tabs/store": { useTabs: { getState: () => ({ incognito: false }) } },
      "../../state/telemetry/telemetry": { countUsage: () => undefined },
      "../ui": { font: { title3: { fontSize: 17 } } },
      "./searchPanelTokens": { searchPanel: { maxTextScale: 1.35 } },
    },
    runtime.react,
  );
  const TrayInput = mod.TrayInput as (props: Record<string, unknown>) => ElementNode;
  const baseProps = {
    start: "https://example.com",
    selectsStart: true,
    color: "#000",
    placeholderColor: "#666",
    accent: "#00f",
    keyboardAppearance: "default",
    onTyped: () => undefined,
    onSubmit: () => undefined,
    style: {},
  };
  const wrapper = runtime.render(TrayInput, baseProps) as ElementNode;
  const first = runtime.render(wrapper.type as (p: Record<string, unknown>) => ElementNode, wrapper.props) as ElementNode;
  assert.deepEqual(first.props.selection, { start: 0, end: "https://example.com".length });
  (first.props.onChangeText as (next: string) => void)("a");
  const second = runtime.render(wrapper.type as (p: Record<string, unknown>) => ElementNode, wrapper.props) as ElementNode;
  assert.equal(second.props.selection, undefined);
});

test("NewTabPins preserves Material You spacing while PanelPins and DockedPins pass their own tile looks", () => {
  const pinsSample = { profileId: "p1", tiles: [{ key: "k1", title: "Example", url: "https://example.com" }] };
  const renderPins = (exportName: "NewTabPins" | "DockedPins" | "PanelPins", props: Record<string, unknown>) => {
    const runtime = createHookRuntime();
    let capturedSpacing: unknown = Symbol("unset");
    const Tiles = (p: Record<string, unknown>) => {
      capturedSpacing = p.spacing;
      return { type: "Tiles", props: p };
    };
    const mod = loadTsxModule(
      NEW_TAB_PINS_PATH,
      {
        "react-native": { ScrollView: Stub("ScrollView"), StyleSheet: { create: <T,>(s: T) => s }, useWindowDimensions: () => ({ width: 390, height: 844, fontScale: 1 }), View: Stub("View") },
        "react-native-reanimated": createReanimatedMock(),
        "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
        "../../state/search/hooks": { useSearchEditsPage: () => false, useSearchOpen: () => true, useSearchSession: () => 1 },
        "../../state/search/store": { searchFieldText: () => "", searchState: () => ({ open: true, session: 1, editsPage: false }), settleSearchAsSubmitted: () => undefined, useSearch: (sel: (s: { text: string }) => unknown) => sel({ text: "" }) },
        "../../state/search/trayBack": { coverTray: () => () => undefined },
        "../../state/sync/actions": { openRemote: () => undefined, opensRemotely: () => true },
        "../../state/sync/hooks": { useSelectedProfile: () => ({ syncId: "p1", pinned: { tiles: pinsSample.tiles } }) },
        "../../state/sync/store": { shownSpace: () => null, useSync: { getState: () => ({}) } },
        "../../state/tabs/hooks": { useIncognito: () => false },
        "../../state/tabs/store": { useTabs: { getState: () => ({ incognito: false }) } },
        "../../state/telemetry/telemetry": { countUsage: () => undefined },
        "../../state/app/interactionPerf": { countRender: () => undefined },
        "../ui": { concentricRadius: (o: number, i: number) => o - i, FloatingMenu: Stub("FloatingMenu"), space: { xs: 4, s: 8, l: 16, xl: 20 }, tabsLayout: { menuWidth: 220 }, trayMotion: { resultsIn: 120 }, useTheme: () => ({ dark: false }) },
        "../ui/focusReturn": { useFocusReturn: () => () => () => undefined },
        "../sync/SpacesParts": { pinnedFolderMenu: () => [], pinnedLinkMenu: () => [], Tiles, tilesHeight: () => 80 },
        "./searchPanelTokens": { searchPanel: { fieldInset: 16, fieldHeight: 48 }, searchPanelInk: () => ({ field: "rgba(118,118,128,0.17)" }), searchPanelRadius: () => 40 },
        "./useKeyboardHeight": { useKeyboardTopFromBottom: () => 0 },
      },
      runtime.react,
    );
    const Component = mod[exportName] as (p: Record<string, unknown>) => ElementNode | null;
    const expand = (node: unknown): void => {
      if (!node || typeof node !== "object") return;
      if (Array.isArray(node)) {
        for (const item of node) expand(item);
        return;
      }
      const el = node as ElementNode;
      if (typeof el.type === "function") {
        const innerRuntime = createHookRuntime();
        expand(innerRuntime.render(el.type as (p: Record<string, unknown>) => unknown, el.props));
        return;
      }
      expand(el.props.children);
    };
    expand(runtime.render(Component, props));
    return capturedSpacing;
  };

  assert.equal(renderPins("NewTabPins", {}), undefined);
  assert.deepEqual(renderPins("DockedPins", { closing: false }), { spacing: 16, icon: 52, fill: "rgba(118,118,128,0.17)" });
  assert.deepEqual(renderPins("PanelPins", { block: { pins: pinsSample, height: 80, scrolls: false, onMeasured: () => undefined }, closing: false }), { spacing: 16, faceRadius: 24, fill: "rgba(118,118,128,0.17)" });
});

test("StagedTray exposes Close Search, docked pins/rows, and solid panel face without modal child flags, and passes Incognito/empty backdrop taps through", () => {
  const renderStaged = (options: {
    incognito: boolean;
    rows: unknown[];
    solid: boolean;
    open: boolean;
    nativeGlass?: boolean;
    barSystemGlass?: boolean;
    from?: "address" | "plus" | "startPlus" | "deckPlus";
    pills?: Record<"address" | "plus" | "startPlus" | "deckPlus", number>;
  }) => {
    const runtime = createHookRuntime();
    const usageCalls: string[] = [];
    const presentCalls: unknown[] = [];
    const leadCalls: unknown[] = [];
    let leadHook: ((from: "address" | "plus" | "startPlus" | "deckPlus") => void) | null = null;
    const activeFrom = options.from ?? "plus";
    const pills = options.pills ?? { address: 1, plus: 1, startPlus: 1, deckPlus: 1 };
    const View = Stub("View");
    const SystemGlass = Stub("SystemGlass");
    const anchorMap = {
      address: { anchor: "searchStageAnchor", face: "searchStageFace" },
      plus: { anchor: "searchStagePlus", face: "searchStagePlusFace" },
      startPlus: { anchor: "searchStageStartPlus", face: "searchStageStartPlusFace" },
      deckPlus: { anchor: "searchStageDeckPlus", face: "searchStageDeckPlusFace" },
    };
    const SearchStage = (props: Record<string, unknown>, ref: unknown) => {
      if (ref && typeof ref === "object" && "current" in ref) {
        (ref as { current: unknown }).current = {
          present: async (anchor: unknown) => {
            presentCalls.push(anchor);
          },
          lead: (anchor: unknown) => {
            leadCalls.push(anchor);
          },
          holdLift: () => undefined,
          releaseLift: () => undefined,
          close: () => undefined,
          finish: () => undefined,
        };
      }
      return { type: "SearchStage", props };
    };
    const mod = loadTsxModule(
      SEARCH_TRAY_PATH,
      {
        "react-native": {
          AppState: { addEventListener: () => ({ remove: () => undefined }) },
          Keyboard: { addListener: () => ({ remove: () => undefined }), dismiss: () => undefined },
          Platform: { OS: "ios" },
          Pressable: Stub("Pressable"),
          ScrollView: Stub("ScrollView"),
          StyleSheet: { create: <T,>(s: T) => s, absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 }, hairlineWidth: 0.5 },
          Text: Stub("Text"),
          useWindowDimensions: () => ({ width: 390, height: 844, fontScale: 1 }),
          View,
        },
        "react-native-gesture-handler": createGestureMock(),
        "react-native-reanimated": createReanimatedMock(),
        "react-native-safe-area-context": { useSafeAreaInsets: () => ({ top: 59, bottom: 34, left: 0, right: 0 }) },
        "@ardia/phone-native": { hardwareKeyboardShown: () => false, incognitoEyesAvailable: () => true, NativeIncognitoEyes: Stub("NativeIncognitoEyes"), subscribeHardwareKeyboard: () => () => undefined, system: {} },
        "../../state/app/launchFlags": { launchArguments: {}, probes: {} },
        "../../lib/whenIdle": { whenIdle: () => () => undefined },
        "../../lib/stageClose": { closeStageBeforeKeyboard: () => false },
        "../../lib/sheetPresence": { initialPresence: () => ({}), presenceSettled: () => false, presenceShown: () => false, presenceTarget: () => 0 },
        "../../lib/sheetFrame": { centeredSheetFrame },
        "../../lib/trayScrub": { idleScrub: () => ({}), SCRUB: {}, scrubBegin: () => ({}), scrubEnd: () => ({}), scrubMove: () => ({}) },
        "../../lib/trayRows": { rowFade: () => 1, rowsFadeEdge: () => 0, rowsOverflow: () => false, wholeRowsHeight: () => 0 },
        "../../lib/readableInk": { readableVeil: (c: string) => c },
        "../../platform/lab": { labLog: () => undefined, labTrace: () => undefined, markShownFrame: () => undefined, traceSlice: () => undefined },
        "../../platform/systemGlass": { SystemGlass, systemGlassIsNative: () => options.nativeGlass ?? !options.solid },
        "../../platform/searchStage": { SearchStage, SearchStagePanel: Stub("SearchStagePanel"), searchStageIsNative: () => true },
        "../../platform/completingField": { completingFieldIsNative: () => true },
        "../../state/app/interactionPerf": { countRender: () => undefined },
        "../../state/app/haptics": { haptics: { tabLanded: () => undefined } },
        "../../state/app/screenLayout": { useScreenLayout: () => ({ phoneLayout: true, duo: null }) },
        "../../state/onboarding/store": { useOnboarding: () => false },
        "../../state/browse/store": { activateRow: () => undefined, cancelSearch: () => undefined, pageCovered: () => () => undefined, submitSearch: () => undefined, toggleTrayIncognito: () => undefined, useBrowse: (sel: (s: { surface: string }) => unknown) => sel({ surface: "browsing" }) },
        "../../state/browse/tabMenus": { copyLink: () => undefined, menuOpenedHaptic: () => undefined, trayRowActions: () => [], trayRowHoldAction: () => null },
        "../../state/browse/deckTurn": { deckTurn: { phone: { value: 0 } }, usePhoneTurn: () => 0 },
        "../../state/browse/tabSwitch": { tabSwitchCuts: () => false },
        "../../state/search/hooks": {
          useSearchEditsPage: () => false,
          useSearchFieldVersion: () => 0,
          useSearchFrom: () => activeFrom,
          useSearchInitialText: () => "",
          useSearchOpen: () => options.open,
          useSearchOrigin: () => "page",
          useSearchRows: () => options.rows,
          useSearchSession: () => 1,
          useSearchText: () => "",
          useSearchToneCoverage: () => undefined,
        },
        "../../state/search/stageBar": {
          BACKDROP_TAP_SLOP: 10,
          backdropTapCloses: (d: number) => d <= 10,
          hasStageBarPill: (source: "address" | "plus" | "startPlus" | "deckPlus") => (pills[source] ?? 0) > 0,
          SEARCH_BACKDROP_ID: "searchStageBackdrop",
          SEARCH_FIELD_ID: "searchStageField",
          SEARCH_PANEL_FACE_ID: "searchStagePanelFace",
          SEARCH_REVEAL_ID: "searchStageReveal",
          SEARCH_ROWS_REVEAL_ID: "searchStageRowsReveal",
          setStageMorphs: () => undefined,
          stageAnchorIds: (source: "address" | "plus" | "startPlus" | "deckPlus") => anchorMap[source],
          stageExit: () => "morph",
          stageLeadMaterial: (solid: boolean, panelIsSystemGlass: boolean, plate: string) => (solid ? "solid" : panelIsSystemGlass ? "glass" : plate),
          stageOpened: () => undefined,
          stagePanelSystemGlass: (solid: boolean, nativeGlass: boolean, barSystemGlass: boolean) => !solid && nativeGlass && barSystemGlass,
          stagePresented: () => undefined,
          stageSettled: () => undefined,
          stageSourceHasPill: (counts: Record<"address" | "plus" | "startPlus" | "deckPlus", number>, source: "address" | "plus" | "startPlus" | "deckPlus") => (counts[source] ?? 0) > 0,
          useStageBar: (sel: (s: { pills: Record<"address" | "plus" | "startPlus" | "deckPlus", number> }) => unknown) => sel({ pills }),
        },
        "../browsing/BarGlass": { useBarSystemGlass: () => options.barSystemGlass ?? (options.nativeGlass ?? !options.solid) },
        "../../state/search/standbyReveal": {
          adoptStandby: () => null,
          closeEarlyReveal: () => undefined,
          dropEarlyStandby: () => undefined,
          earlyRevealWithdrawn: () => false,
          nextStandbyGeneration: () => 1,
          NOT_PREPARED: 0,
          PLUS_ORIGIN: "page",
          prepareStandby: () => undefined,
          pressedReveal: () => null,
          refuseEarlyReveal: () => undefined,
          shownForGeneration: () => false,
          standbyAdopted: () => false,
          standbyShownEarly: () => false,
          unprepareStandby: () => undefined,
          useStandbyLayout: () => ({}),
          whenPressRefused: () => () => undefined,
        },
        "../../state/search/store": {
          preparedIdleKey: () => "",
          preparedIdleRows: () => [],
          searchPresented: () => undefined,
          subscribeIdleRows: () => () => undefined,
          searchState: () => ({ open: options.open, session: 1, from: activeFrom, arrival: "rises", text: "", editsPage: false, ending: "cancelled" }),
          setSearchText: () => undefined,
          typeSearch: () => undefined,
          warmSearchWhenIdle: () => () => undefined,
          whenSearchLeads: (hook: ((from: "address" | "plus" | "startPlus" | "deckPlus") => void) | null) => {
            leadHook = hook;
          },
          whenSearchPresents: () => undefined,
        },
        "../../state/search/searchTiming": { endSearchTiming: () => undefined, markSearchClosePhase: () => undefined, markSearchClosing: () => undefined, markSearchPhase: () => undefined, markSearchPresented: () => undefined },
        "../../state/search/omnibox": { refinedText: () => "" },
        "../../state/search/trayBack": { coverTray: () => () => undefined, followTrayBack: () => () => undefined, trayBackTravel: 100, useTrayCovers: (sel: (s: { covers: number }) => unknown) => sel({ covers: 0 }) },
        "../../state/page/store": { pageUi: { getState: () => ({}) } },
        "../../state/settings/appearance": { useGlassClarity: () => 0.5 },
        "../../state/tabs/hooks": { useIncognito: () => options.incognito, useSelectedTab: () => null, useSelectedTabId: () => null },
        "../../state/tabs/store": { useTabs: { getState: () => ({ incognito: options.incognito }) } },
        "../../state/telemetry/telemetry": { countUsage: (name: string) => usageCalls.push(name), reportLaunchTray: () => undefined },
        "../../state/voice/store": { canSearchByVoice: () => false, useVoice: (sel: (s: { presented: boolean }) => unknown) => sel({ presented: false }) },
        "../../lib/bottomBarSpan": { isOpenDuo: () => false },
        "../../lib/trayMotion": { TRAY_LIFT: { keyboardThreshold: 120 }, beginListPull: () => ({ origin: 0, startedScrolled: false }), stepListPull: () => ({ state: { origin: 0, startedScrolled: false }, pulled: 0 }), listPullDismissSpeed: () => 0, createDockedScrollState: () => ({ key: null, atEnd: true, view: 0, content: 0 }), dockedScrollsOver: (v: number, c: number) => c > v + 1, dockedScrollAtEnd: (y: number, v: number, c: number) => Math.max(0, c - v) <= 1 || y >= Math.max(0, c - v) - 1, syncDockedScrollQuery: (s: { key: string | null; atEnd: boolean; view: number; content: number }, active: boolean, key: string) => (!active ? { state: { ...s, key: null, atEnd: true }, shouldScrollToEnd: false } : s.key !== key ? { state: { ...s, key, atEnd: true }, shouldScrollToEnd: true } : { state: s, shouldScrollToEnd: s.atEnd }), dockedScrollContentSized: (s: { key: string | null; atEnd: boolean; view: number; content: number }, content: number) => { const overflows = content > s.view + 1; return { state: { ...s, content, atEnd: overflows ? s.atEnd : true }, overflows, shouldScrollToEnd: overflows && s.atEnd }; }, clampedProgress: () => 0, keyboardIsUp: () => true, keyboardProgress: () => 1, liveLift: () => 300, trayArrivalOrigin: () => "50%", trayArrivalPose: () => ({ opacity: 1, rise: 0, scale: 1 }), trayDragDismisses: () => false, trayDragOffset: () => 0, trayDragReleasesKeyboard: () => false, trayDragTranslation: () => 0, trayOffset: () => 0, trayVelocity: () => 0 },
        "../../lib/sharedWords": { actionWords: { cancel: "Cancel" } },
        "../ui": {
          browseLayout: { searchFieldHeight: 48, suggestionPitch: 52 },
          closingGate: (closing: boolean) => ({ pointerEvents: closing ? "none" : "box-none", accessibilityElementsHidden: closing }),
          concentricRadius: (o: number, i: number) => o - i,
          departBezier: [0.2, 0, 0, 1],
          shadowCss: () => undefined,
          DeckLookBackdrop: Stub("DeckLookBackdrop"),
          Favicon: Stub("Favicon"),
          FieldAccessory: Stub("FieldAccessory"),
          iconRoles: {},
          smoothCorners: () => ({}),
          FloatingMenu: Stub("FloatingMenu"),
          font: { title3: { fontSize: 17 } },
          ink: { clear: "transparent" },
          LookFrost: Stub("LookFrost"),
          MotionView: Stub("MotionView"),
          moveTo: () => ({}),
          radius: { row: 12 },
          screenReaderActions: () => ({}),
          trayLandingDelayMs: 0,
          space: { xs: 4, s: 8, m: 12, l: 16, xl: 20 },
          stageMotion: { dimMs: 200 },
          barReturnMotion: { fadeMs: 120, leaveMs: 120, shift: 12 },
          slotAround: () => ({}),
          Symbol: Stub("Symbol"),
          SURFACES_FROST: "frost",
          tabsCurve: { easeOut: () => 0 },
          stroke: { field: 1 },
          tabsInk: { onDarkSoft: "#ccc" },
          tabsLayout: { menuWidth: 220 },
          Tappable: Stub("Tappable"),
          ToggleIconButton: Stub("ToggleIconButton"),
          trayMotion: { resultsIn: 120, resultsOut: 120, settle: {}, accessory: { duration: 160, easing: {} } },
          trayShadow: { elevation: 4, opacity: 0.2, radius: 12, offsetY: 4 },
          useTheme: () => ({ dark: options.incognito, trayDim: "rgba(0,0,0,0.2)", separator: "#ccc", foregroundPrimary: "#000", foregroundTertiary: "#666", label: "#000", fieldFill: "#eee", fieldStroke: "#ddd", canvas: "#fff", trayShadow: "#000" }),
          FadeView: Stub("FadeView"),
          fadeIsNative: () => false,
          floatingPanelLayout: { inset: 16, aboveKeyboard: 8 },
          useDesign: () => "redesigned",
          useReduceMotion: () => false,
        },
        "../ui/tokens": { chromeInk: { light: { edge: "#ddd" }, dark: { edge: "#333" } }, chromeLayout: { edge: 0.5 }, nativeClassicChrome: () => ({}) },
        "../ui/theme": { incognitoTheme: () => ({ dark: true, trayDim: "rgba(0,0,0,0.5)", separator: "#333", foregroundPrimary: "#fff", foregroundTertiary: "#aaa", label: "#fff", fieldFill: "#222", fieldStroke: "#333", canvas: "#000", trayShadow: "#000" }) },
        "../ui/IncognitoEyes": { IncognitoEyes: Stub("IncognitoEyes") },
        "../ui/Symbol": { NativeGlyph: Stub("NativeGlyph"), nativeSymbolColor: (c: string) => c, nativeSymbolFor: () => "eyes" },
        "../ui/FieldControls": { FIELD_ACCESSORY_GLYPH: 20 },
        "../ui/sfSymbolNames": { sfPointSizePerSide: () => 0.8 },
        "../ui/IncognitoMark": { IncognitoMark: Stub("IncognitoMark") },
        "../ui/FabricCatchUp": { FabricCatchUp: Stub("FabricCatchUp") },
        "../ui/Sheet": { SheetScrollContext: runtime.react.createContext(null), SheetScrollView: Stub("SheetScrollView"), sheetPullTranslation: () => 0 },
        "../ui/UiFrameMark": { UiFrameMark: Stub("UiFrameMark"), uiFrameMarkStyle: {} },
        "../ui/Favicon": { FaviconLoading: runtime.react.createContext(true) },
        "../ui/LookViews": { plateMaterial: (face: string, solid: boolean, glassIsLive: boolean) => (solid ? "solid" : face === "glass" && glassIsLive ? "glass" : "frost"), SEARCH_PANEL_FACE: "frost", useSolidChrome: () => options.solid, usesGlass: () => !options.solid },
        "../duo/CommandBar": { commandBarMotion: () => ({}), commandPanelPlace: () => ({}), useCommandBar: () => null },
        "./rowConfirm": { rowMenuItems: () => [], useRowConfirm: () => ({ choose: () => undefined, guarded: <T,>(x: T) => x, dialog: null }) },
        "./SuggestionRow": { panelRowLayout: {}, panelTitleLines: 1, SuggestionRow: Stub("SuggestionRow") },
        "./MaterialSearchView": { MaterialSearchTray: Stub("MaterialSearchTray") },
        "./NewTabPins": { DockedPins: Stub("DockedPins"), PanelPins: Stub("PanelPins"), usePanelPins: () => ({ pins: null, height: 0, scrolls: false, onMeasured: () => undefined }) },
        "./TrayInput": { TrayInput: Stub("TrayInput"), TRAY_PLACEHOLDER: "Search or enter website" },
        "./VoiceSearchView": { presentVoiceSearchFrom: () => undefined },
        "./searchPanelTokens": {
          searchFieldHeight: () => 48,
          searchFieldInnerHeight: () => 46,
          searchFieldRadius: () => 24,
          searchPanel: { fieldInset: 16, dockGap: 8, rowInset: 16, rowLeading: 10, iconSlot: 24, iconGap: 9, maxTextScale: 1.35, eyes: 26, incognito: { caption: "#888", label: "#888" } },
          searchPanelFieldCenter: () => 40,
          searchPanelInk: () => ({ field: "#eee", fieldEdge: "#ddd", solid: "#fff", tint: "#fff" }),
          searchPanelPlace: () => ({ corners: "all", cardInset: 16, cardGap: 8, fieldInset: 16, fieldTop: 16, gapAbove: 0, gapAboveKeyboard: 8, underKeyboard: 0 }),
          searchPanelPlacement: () => "aboveKeyboard",
          searchPanelRadius: () => 40,
          searchTrayHeight: () => 48,
        },
        "./useKeyboardHeight": { useKeyboardTopFromBottom: () => 300 },
        "./useTrayKeyboard": { rememberedKeyboardHeight: () => 300, usePrepareTabPage: () => undefined, useTrayKeyboard: () => ({ height: { value: 300 }, full: { value: 300 } }) },
      },
      runtime.react,
    );

    const SearchTray = mod.SearchTray as () => ElementNode;
    const firstWrapper = runtime.render(SearchTray, {}) as ElementNode;
    const wrapperChildren = Array.isArray(firstWrapper.props.children) ? firstWrapper.props.children : [firstWrapper.props.children];
    const stageComp = wrapperChildren[0] as ElementNode;
    runtime.reset();
    const renderTree = () => {
      const node = runtime.render(stageComp.type as (p: Record<string, unknown>) => ElementNode, stageComp.props) as ElementNode;
      SearchStage(node.props, node.props.ref);
      return node;
    };
    renderTree();
    runtime.flushEffects();
    const tree = renderTree();

    const expand = (node: unknown, depth = 0): unknown => {
      if (depth > 16 || !node || typeof node !== "object") return node;
      if (Array.isArray(node)) return node.map((item) => expand(item, depth + 1));
      const el = node as ElementNode;
      if (isProvider(el.type)) {
        const box = el.type.__providerFor;
        const previous = box.current;
        box.current = el.props.value;
        try {
          return { type: el.type, props: { ...el.props, children: expand(el.props.children, depth + 1) } };
        } finally {
          box.current = previous;
        }
      }
      if (typeof el.type === "function" && el.type !== SearchStage && el.type.name !== "DockedPins" && el.type.name !== "SuggestionRow" && el.type.name !== "TrayField" && el.type.name !== "TrayInput" && el.type.name !== "AnimatedView" && el.type.name !== "AnimatedText" && el.type.name !== "AnimatedScrollView" && el.type.name !== "GestureDetector" && el.type.name !== "SearchStagePanel" && el.type.name !== "View" && el.type.name !== "Text" && el.type.name !== "ScrollView" && el.type.name !== "Pressable" && el.type.name !== "SystemGlass") {
        runtime.reset();
        const expanded = runtime.render(el.type as (p: Record<string, unknown>) => unknown, el.props);
        return expand(expanded, depth + 1);
      }
      if (el.props && "children" in el.props) {
        return { type: el.type, props: { ...el.props, children: expand(el.props.children, depth + 1) } };
      }
      return el;
    };

    const expanded = expand(tree);
    return { tree, expanded, usageCalls, presentCalls, leadCalls, triggerLead: (source: "address" | "plus" | "startPlus" | "deckPlus") => leadHook?.(source), SystemGlass, View };
  };

  const requireTestID = (root: unknown, testID: string): ElementNode => {
    const found = findByTestID(root, testID)[0];
    assert.ok(found, `Expected element with testID=${testID}`);
    return found;
  };

  const findByTypeName = (root: unknown, name: string): ElementNode[] => {
    const found: ElementNode[] = [];
    walkElements(root, (el) => {
      if (typeof el.type === "function" && el.type.name === name) found.push(el);
    });
    return found;
  };

  const standard = renderStaged({ incognito: false, rows: [{ kind: "query", title: "otters" }], solid: false, open: true });
  const stageNode = requireTestID(standard.tree, "trayStage");
  assert.equal(stageNode.props.panelFaceNativeId, "searchStagePanelFace");
  assert.equal((stageNode.props.morphLook as { usesGlass: boolean }).usesGlass, true);
  assert.equal(findByTypeName(standard.tree, "SearchPanelFace")[0]?.props.systemGlass, true);
  assert.equal(requireTestID(standard.expanded, "searchPanelFace").type, standard.SystemGlass);

  const customClarity = renderStaged({ incognito: false, rows: [], solid: false, open: true, nativeGlass: true, barSystemGlass: false });
  const customStage = requireTestID(customClarity.tree, "trayStage");
  assert.equal((customStage.props.morphLook as { usesGlass: boolean; frosted: boolean }).usesGlass, false);
  assert.equal((customStage.props.morphLook as { usesGlass: boolean; frosted: boolean }).frosted, true);
  assert.equal(findByTypeName(customClarity.tree, "SearchPanelFace")[0]?.props.systemGlass, false);
  assert.notEqual(requireTestID(customClarity.expanded, "searchPanelFace").type, customClarity.SystemGlass);
  assert.equal(requireTestID(customClarity.expanded, "searchPanelFace").type, customClarity.View);

  const deckNewIncognito = renderStaged({ incognito: true, rows: [], solid: false, open: true, from: "address", pills: { address: 0, plus: 0, startPlus: 0, deckPlus: 1 } });
  const deckNewIncognitoStage = requireTestID(deckNewIncognito.tree, "trayStage");
  assert.equal(deckNewIncognitoStage.props.anchorNativeId, null);
  assert.equal(deckNewIncognitoStage.props.faceNativeId, null);
  assert.deepEqual(deckNewIncognito.presentCalls, [null]);

  const deckClosedLead = renderStaged({ incognito: false, rows: [], solid: false, open: false, from: "address", pills: { address: 0, plus: 0, startPlus: 0, deckPlus: 1 } });
  deckClosedLead.triggerLead("address");
  assert.deepEqual(deckClosedLead.leadCalls, []);
  deckClosedLead.triggerLead("deckPlus");
  assert.deepEqual(deckClosedLead.leadCalls, [{ anchor: "searchStageDeckPlus", face: "searchStageDeckPlusFace" }]);

  const deckPlusOpen = renderStaged({ incognito: false, rows: [], solid: false, open: true, from: "deckPlus", pills: { address: 0, plus: 0, startPlus: 0, deckPlus: 1 } });
  const deckPlusStage = requireTestID(deckPlusOpen.tree, "trayStage");
  assert.equal(deckPlusStage.props.anchorNativeId, "searchStageDeckPlus");
  assert.equal(deckPlusStage.props.faceNativeId, "searchStageDeckPlusFace");
  assert.deepEqual(deckPlusOpen.presentCalls, [{ anchor: "searchStageDeckPlus", face: "searchStageDeckPlusFace" }]);
  const dimNode = requireTestID(standard.tree, "trayDim");
  assert.equal(dimNode.props.accessible, true);
  assert.equal(dimNode.props.accessibilityLabel, "Close Search");
  assert.equal(dimNode.props.accessibilityRole, "button");
  assert.equal(dimNode.props.accessibilityElementsHidden, false);
  assert.equal(dimNode.props.accessibilityViewIsModal, undefined);
  const dockedNode = requireTestID(standard.tree, "trayDocked");
  assert.equal(dockedNode.props.accessibilityElementsHidden, false);
  assert.equal(dockedNode.props.accessibilityViewIsModal, undefined);
  assert.equal(typeof dockedNode.props.onAccessibilityEscape, "function");
  const panelNode = requireTestID(standard.tree, "trayPanel");
  assert.equal(panelNode.props.accessibilityViewIsModal, undefined);
  assert.equal(findByTestID(standard.expanded, "searchPanelRows").length, 1);
  assert.deepEqual(standard.usageCalls, ["new_tab_search_opened"]);

  const solid = renderStaged({ incognito: false, rows: [], solid: true, open: true, nativeGlass: true });
  const solidStage = requireTestID(solid.tree, "trayStage");
  assert.equal(solidStage.props.backdropNativeId, null);
  assert.equal(findByTestID(solid.expanded, "trayBackdrop").length, 0);
  const solidDim = requireTestID(solid.tree, "trayDim");
  const solidDimStyles = Array.isArray(solidDim.props.style) ? solidDim.props.style : [solidDim.props.style];
  assert.ok(solidDimStyles.some((s: unknown) => s && typeof s === "object" && (s as { backgroundColor?: string }).backgroundColor === "rgba(0,0,0,0.2)"));
  const solidFace = requireTestID(solid.expanded, "searchPanelFace");
  assert.equal(solidFace.props.nativeID, "searchStagePanelFace");
  assert.equal(findByTestID(solid.expanded, "searchPanelRows").length, 0);

  const incognito = renderStaged({ incognito: true, rows: [], solid: false, open: true });
  assert.deepEqual(incognito.usageCalls, []);
  const captionNode = requireTestID(incognito.expanded, "searchPanelCaption");
  assert.equal(captionNode.props.pointerEvents, "box-none");
  const noteChild = (Array.isArray(captionNode.props.children) ? captionNode.props.children : [captionNode.props.children]).find(
    (child) => child && typeof child === "object" && (child as ElementNode).props?.pointerEvents === "none",
  ) as ElementNode | undefined;
  assert.ok(noteChild, "Incognito docked caption note must pass touches through to Close Search backdrop");
});

test("FloatingBar separates anchor visual from reopen touch target during closing and wires navigation haptics", () => {
  const renderBar = (options: { centreShown: boolean; sidesShown: boolean; systemPress: boolean }) => {
    const runtime = createHookRuntime();
    const hapticsPress = () => undefined;
    const onAddressCalls: number[] = [];
    const PressInPlace = Stub("PressInPlace");
    const mod = loadTsxModule(
      FLOATING_BAR_PATH,
      {
        "react-native": { Platform: { OS: "ios" }, Pressable: Stub("Pressable"), StyleSheet: { create: <T,>(s: T) => s, absoluteFill: { position: "absolute" } }, Text: Stub("Text"), View: Stub("View") },
        "react-native-gesture-handler": createGestureMock(),
        "react-native-reanimated": createReanimatedMock(),
        "../../state/app/haptics": { haptics: { barPress: hapticsPress } },
        "../../state/tabs/store": { currentTabs: () => ({ order: [], selectedId: "t1" }) },
        "../../state/search/standbyReveal": { IDLE_PLUS_TOUCH: {}, isTouchRelease: () => false, NO_EARLY_REVEAL: {}, plusTouchDown: () => ({}), plusTouchUp: () => ({}), pressWithReveal: () => undefined, revealStandbyOnPress: () => ({}), useStandbyLayout: () => ({}) },
        "../../state/search/searchTiming": { useGlassTrace: () => undefined },
        "../../state/search/store": { searchState: () => ({ open: false }) },
        "../../platform/lab": { labLog: () => undefined, labTrace: () => undefined, markShownFrame: () => undefined, traceSlice: () => undefined },
        "../../state/search/omnibox": { display: () => ({ host: "example.com" }) },
        "../../state/browse/store": { canCutDeckFromTap: () => false, cutDeckFromTabsTap: () => undefined, tabsPressedOnPhone: () => undefined, useBrowse: { getState: () => ({ surface: "browsing" }) } },
        "../../state/browse/hooks": { useDeckOwnsBar: () => false, usePageInsecure: () => false },
        "../../state/browse/tabSwitch": { tabSwitchCuts: () => false },
        "../../state/browse/destination": { destination: { id: { value: "" } }, destinationAddresses: { value: {} }, destinationLeafShows: () => false, destinationStandsIn: () => false },
        "../../state/browse/deckPull": { barReturnedToPage: () => undefined, deckPull: { warm: { value: false }, cut: { value: false } }, pageBarPreviewShown: { value: 0 } },
        "../../state/browse/deckTurn": { deckTurn: { phone: { value: 0 } } },
        "../../state/page/hooks": { usePageBusy: () => false },
        "../../lib/addressSecurity": { pageIsInsecure: () => false },
        "../../lib/bottomBarSpan": { DUO_PLUS_ABOVE: 0 },
        "../../lib/barNavLayout": barNavLayout,
        "../../lib/sharedWords": { pageWords: { untitledTab: "Untitled" } },
        "../ui": { BarPlusGlyph: Stub("BarPlusGlyph"), capsule: (n: number) => n / 2, chromeLayout: { barCastsShadow: true, barSideInset: 16 }, ChromeSurface: Stub("ChromeSurface"), floatingBarLayout: { control: 44, gap: 10, glyph: 19, menuSymbol: 18, siteIcon: 14, addressSpacing: 8, addressLead: 14 }, LoadWash: Stub("LoadWash"), PlateInk: Stub("PlateInk"), PressInPlace, Symbol: Stub("Symbol"), tabsMotion: { barCollapse: {}, barCollapseReduced: 150 }, useReduceMotion: () => false, useWashTint: () => "rgba(0,0,0,0.08)" },
        "../ui/PressInPlace": { PressedGlyph: Stub("PressedGlyph"), pressedScale: (_k: string, held: number, reduced = false) => (reduced ? 1 : 1 - 0.06 * held), usePressTouch: () => ({ held: { value: 0 }, touch: {} }) },
        "../ui/motion": { glassFadeMs: 150 },
        "../ui/coverFocus": { focusForScreenReader: () => () => undefined },
        "../ui/IncognitoSpecs": { privateMark: {} },
        "../ui/FabricCatchUp": { FabricCatchUp: Stub("FabricCatchUp") },
        "../ui/UiFrameMark": { UiFrameMark: Stub("UiFrameMark"), uiFrameMarkStyle: {} },
        "../tabs/DeckBarGlyphs": { DeckLeadingGlyph: Stub("DeckLeadingGlyph"), PlusGlyph: Stub("PlusGlyph"), SearchTabsGlyph: Stub("SearchTabsGlyph"), SearchTabsGlyphs: Stub("SearchTabsGlyphs") },
        "./BottomBar": { TabStack: Stub("TabStack") },
        "./PagePull": { PullGhost: Stub("PullGhost"), PullGlyphs: Stub("PullGlyphs") },
        "./NotSecureLock": { NotSecureLock: Stub("NotSecureLock") },
        "./barReturn": {
          useBarReturn: () => ({
            ids: { anchor: "searchStageAnchor", face: "searchStageFace", plusAnchor: "searchStagePlus", plusFace: "searchStagePlusFace" },
            centreShown: options.centreShown,
            sidesShown: options.sidesShown,
            plusShown: options.sidesShown,
            centreGlass: { shown: options.centreShown, shownMs: 0 },
            sidesGlass: { shown: options.sidesShown, shownMs: 0 },
            plusGlass: { shown: options.sidesShown, shownMs: 0 },
            centreGlyphs: { opacity: options.centreShown ? 1 : 0 },
            leadingGlyphs: {},
            trailingGlyphs: {},
            leading: {},
            trailing: {},
          }),
        },
        "./PlusSurface": { PlusSurface: Stub("PlusSurface"), usePlusSystemGlass: () => options.systemPress },
        "./BarGlass": { BarGlass: Stub("BarGlass"), barMergeTravel: () => 0, useBarSystemGlass: () => options.systemPress, usePlusTint: () => ({ glass: null, glyph: null }) },
        "./AddressFace": { AddressFace: Stub("AddressFace"), AddressLeaf: Stub("AddressLeaf"), DestinationFallbackLeaf: Stub("DestinationFallbackLeaf") },
        "./DownloadIndicator": { DownloadIndicator: Stub("DownloadIndicator") },
        "./tabsMenu": { TabsMenuTrigger: Stub("TabsMenuTrigger") },
        "./addressMenu": {
          AddressMenuTrigger: Stub("AddressMenuTrigger"),
          BrowsingPlusMenuTrigger: (p: { children: (arg: { onLongPress: () => void }) => unknown }) => p.children({ onLongPress: () => undefined }),
        },
        "./barWords": { newTabLabel: () => "New Tab" },
        "./pageMenuOpener": { openPageMenuFrom: () => undefined },
        "./HostPill": { useFoldGlyphs: () => ({}) },
      },
      runtime.react,
    );
    const FloatingBar = mod.FloatingBar as (p: Record<string, unknown>) => ElementNode;
    const FloatingNavButton = mod.FloatingNavButton as (p: Record<string, unknown>) => ElementNode;
    const tab = { id: "t1", url: "https://example.com", title: "Example", isPrivate: false, faviconUrl: null };
    const tree = runtime.render(FloatingBar, {
      tab,
      order: [tab],
      roles: {},
      dark: false,
      canGoBack: true,
      canGoForward: false,
      onTabs: () => undefined,
      onTabsMenu: () => undefined,
      onStep: () => undefined,
      onAddress: () => onAddressCalls.push(1),
      onBack: () => undefined,
      onForward: () => undefined,
      onMore: () => undefined,
    });
    const navRuntime = createHookRuntime();
    const navTree = navRuntime.render(FloatingNavButton, {
      tab,
      dark: false,
      testID: "floatingBarNav",
      canGoBack: true,
      canGoForward: false,
      onBack: () => undefined,
      onForward: () => undefined,
    });
    return { tree, navTree, onAddressCalls, hapticsPress, PressInPlace };
  };

  const closing = renderBar({ centreShown: false, sidesShown: true, systemPress: false });
  const centre = findByTestID(closing.tree, "floatingBarCentre")[0]!;
  assert.equal(centre.props.nativeID, undefined);
  assert.equal(centre.props.pointerEvents, "box-none");
  const visual = findByTestID(centre, "floatingBarAddressVisual")[0]!;
  assert.equal(visual.props.nativeID, "searchStageAnchor");
  const reopen = findByTestID(centre, "floatingBarReopen")[0]!;
  assert.equal(findByTestID(visual, "floatingBarReopen").length, 0);
  (reopen.props.onPress as () => void)();
  assert.equal(closing.onAddressCalls.length, 1);

  const atRest = renderBar({ centreShown: true, sidesShown: true, systemPress: true });
  assert.equal(findByTestID(atRest.tree, "floatingBarReopen").length, 0);

  const findPressInPlace = (root: unknown, target: unknown): ElementNode | undefined => {
    if (!root || typeof root !== "object") return undefined;
    if (Array.isArray(root)) {
      for (const item of root) {
        const hit = findPressInPlace(item, target);
        if (hit) return hit;
      }
      return undefined;
    }
    const el = root as ElementNode;
    if (el.type === target) return el;
    if (typeof el.type === "function") return findPressInPlace((el.type as (p: Record<string, unknown>) => unknown)(el.props), target);
    return findPressInPlace(el.props?.children, target);
  };
  const navBack = findPressInPlace(closing.navTree, closing.PressInPlace);
  assert.equal(navBack?.props.onPressIn, closing.hapticsPress);
  const systemNavBack = findPressInPlace(atRest.navTree, atRest.PressInPlace);
  assert.equal(systemNavBack?.props.onPressIn, atRest.hapticsPress);
});

test("PlusSurface native branch respects Match Bar to Page, Glass Clarity, and WCAG-compliant Incognito tint", () => {
  const renderPlus = (options: { themeDark: boolean; dark?: boolean; incognito?: boolean; barMatchesPage?: boolean; clarity?: number }) => {
    const runtime = createHookRuntime();
    const SystemGlass = Stub("SystemGlass");
    const ChromeSurface = Stub("ChromeSurface");
    const SurfaceInkProvider = Stub("SurfaceInkProvider");
    const clarity = options.clarity ?? 0.5;
    const barMatchesPage = options.barMatchesPage ?? false;
    const mod = loadTsxModule(
      resolve(BROWSING_DIR, "PlusSurface.tsx"),
      {
        "../../lib/profileLook": { lookGlassTint: () => undefined },
        "../../platform/systemGlass": { SystemGlass },
        "../../state/settings/store": {
          usePreferences: (selector: (p: { barMatchesPage: boolean; glassClarity: number }) => unknown) => selector({ barMatchesPage, glassClarity: clarity }),
        },
        "../../state/settings/preferences": { GLASS_CLARITY_STANDARD: 0.5 },
        "../ui": { ChromeSurface, SurfaceInkProvider, useProfileLook: () => ({}), useTheme: () => ({ dark: options.themeDark }) },
        "./BarGlass": { useBarSystemGlass: () => Math.abs(clarity - 0.5) < 0.001 },
        "./barGlassRules": {
          barGlassDarkOverride: (incognito: boolean, followsPage: boolean, requestedDark: boolean | undefined, themeDark: boolean) =>
            incognito ? true : followsPage ? undefined : (requestedDark ?? themeDark),
          barGlassTint: (incognito: boolean, tint: string | null | undefined, fallbackTint?: string) =>
            incognito ? "rgba(28,29,34,0.72)" : tint === null ? undefined : (tint ?? fallbackTint),
          inkOnGlass: (incognito: boolean, glassDark: boolean | null, fallbackDark: boolean, lockedDark?: boolean) =>
            incognito ? true : lockedDark !== undefined ? lockedDark : (glassDark ?? fallbackDark),
          isStandardGlassClarity: (value: number) => Math.abs(value - 0.5) < 0.001,
        },
      },
      runtime.react,
    );
    const PlusSurface = mod.PlusSurface as (p: Record<string, unknown>) => ElementNode;
    const tree = runtime.render(PlusSurface, { testID: "floatingBarPlus", dark: options.dark, incognito: options.incognito }) as ElementNode;
    const ink = (Array.isArray(tree.props.children) ? tree.props.children : [tree.props.children]).find((c: unknown) => (c as ElementNode)?.type === SurfaceInkProvider) as ElementNode | undefined;
    return { tree, ink, SystemGlass, ChromeSurface };
  };

  const darkPageOnLightTheme = renderPlus({ themeDark: false, dark: true, incognito: false, barMatchesPage: false });
  assert.equal(darkPageOnLightTheme.tree.type, darkPageOnLightTheme.SystemGlass);
  assert.equal(darkPageOnLightTheme.tree.props.dark, true);
  assert.equal(darkPageOnLightTheme.ink?.props.dark, true);

  const lightPageOnDarkTheme = renderPlus({ themeDark: true, dark: false, incognito: false, barMatchesPage: false });
  assert.equal(lightPageOnDarkTheme.tree.props.dark, false);
  assert.equal(lightPageOnDarkTheme.ink?.props.dark, false);

  const adaptive = renderPlus({ themeDark: false, dark: true, incognito: false, barMatchesPage: true });
  assert.equal(adaptive.tree.props.dark, undefined);
  assert.equal(adaptive.ink?.props.dark, true);

  const incognito = renderPlus({ themeDark: false, dark: false, incognito: true, barMatchesPage: true });
  assert.equal(incognito.tree.props.incognito, true);
  assert.equal(incognito.tree.props.dark, true);
  assert.equal(incognito.tree.props.tint, "rgba(28,29,34,0.72)");
  assert.equal(incognito.ink?.props.dark, true);

  const customClarity = renderPlus({ themeDark: false, dark: false, incognito: false, clarity: 0.2 });
  assert.equal(customClarity.tree.type, customClarity.ChromeSurface);
});

test("barReturn anchorGlassFor fades under Reduce Motion and snaps otherwise", () => {
  const runtime = createHookRuntime();
  const mod = loadTsxModule(
    resolve(BROWSING_DIR, "barReturn.ts"),
    {
      "react-native-reanimated": createReanimatedMock(),
      "../../platform/searchStage": { searchStageIsNative: () => true },
      "../../state/search/hooks": { useSearchEnding: () => "cancelled", useSearchOpen: () => false },
      "../../state/search/stageBar": { barCentreShown: () => true, SEARCH_ANCHOR_ID: "a", SEARCH_FACE_ID: "f", SEARCH_PLUS_ANCHOR_ID: "pa", SEARCH_PLUS_FACE_ID: "pf", useStageBar: () => false },
      "../ui": { barReturnMotion: { fadeMs: 150, leaveMs: 100, shift: 12 }, tabsCurve: { easeOut: () => 0 }, useReduceMotion: () => false },
    },
    runtime.react,
  );
  const anchorGlassFor = mod.anchorGlassFor as (shown: boolean, reduceMotion: boolean) => { shown: boolean; shownMs: number };
  assert.deepEqual(anchorGlassFor(false, true), { shown: false, shownMs: 150 });
  assert.deepEqual(anchorGlassFor(false, false), { shown: false, shownMs: 0 });
});

test("search store retains full URL for address-origin page editing and preserves active presentation origin", () => {
  const runtime = createHookRuntime();
  const mod = loadTsxModule(
    resolve(SEARCH_STATE_DIR, "store.ts"),
    {
      zustand: { create: () => () => ({ getState: () => ({}), setState: () => undefined }) },
      "../app/interactionPerf": { beginInteraction: () => undefined, INTERACTION_WINDOW_MS: { trayOpen: 0 } },
      "../history/store": { history: () => ({ revision: () => 0, summary: () => [] }) },
      "../settings/store": { currentPreferences: () => ({ searchEngineId: "google", searchSuggestions: false }) },
      "../tabs/store": { currentTabs: () => ({}), useTabs: { getState: () => ({ incognito: false, listing: [], spaces: { current: "" } }), subscribe: () => () => undefined } },
      "../sync/spaces": { idleMacTabs: () => [], macTabIndex: () => new Map(), mergeSyncedHistory: () => [], syncedBookmarks: () => [] },
      "../sync/store": { selectedProfile: () => null, syncData: () => ({ revision: 0, status: { isEnabled: false }, view: { devices: [] } }), useSync: { subscribe: () => () => undefined } },
      "./omnibox": { idleRows: () => [], remoteSuggestions: () => Promise.resolve([]), searchEngineRevision: () => 0, setSearchEngine: () => undefined, setSources: () => undefined, setSyncedSearch: () => undefined, suggest: () => ({ rows: [], completion: "" }), whenSearchEngineChanges: () => () => undefined },
      "./idleRowsCache": { createIdleRowsCache: () => ({ isCurrent: () => true, rows: () => [], preparedRows: () => [], preparedKey: () => "", subscribe: () => () => undefined, cachedRows: () => [], hasScope: () => true, searchesRevision: () => 0 }) },
      "./pasteRow": { withPasteRow: (r: unknown[]) => r },
      "./remoteSuggester": { carriedValues: () => [], createRemoteSuggester: () => ({ shown: () => [], reset: () => undefined, prune: () => undefined, ask: () => undefined, forget: () => undefined }) },
      "../../platform/system": { clipboardOffer: () => Promise.resolve(null) },
      "../pages/store": { settled: () => Promise.resolve(null) },
      "./sources": { buildSources: () => ({}), recentSearches: () => [], searchKey: () => null, searchesByQuery: () => new Map(), sourcesKey: () => "" },
      "../tabs/tabsState": { spaceTabs: () => [] },
      "../browseForMe/offer": { browseForMeOffered: () => false },
      "./searchTiming": { markSearchClosing: () => undefined, markSearchLocalRows: () => undefined, markSearchPhase: () => undefined, markSearchPressed: () => undefined, markSearchRemoteRows: () => undefined, markSearchTyped: () => undefined },
      "../telemetry/telemetry": { countUsage: () => undefined },
    },
    runtime.react,
  );
  const initialSearchText = mod.initialSearchText as (text: string, page: { currentUrl: string | null; currentTabId: string | null } | null, from: "address" | "plus") => string;
  const nextSearchFrom = mod.nextSearchFrom as (wasOpen: boolean, current: "address" | "plus", requested: "address" | "plus") => "address" | "plus";

  assert.equal(initialSearchText("cats", { currentUrl: "https://www.google.com/search?q=cats", currentTabId: "t1" }, "address"), "https://www.google.com/search?q=cats");
  assert.equal(initialSearchText("cats", null, "address"), "cats");
  assert.equal(initialSearchText("", { currentUrl: "https://www.google.com/search?q=cats", currentTabId: "t1" }, "plus"), "");
  assert.equal(nextSearchFrom(true, "plus", "address"), "plus");
  assert.equal(nextSearchFrom(false, "plus", "address"), "address");
  assert.equal(nextSearchFrom(false, "address", "plus"), "plus");
});

test("SpacesParts icon row keeps pins beyond the first row reachable via horizontal scroll", () => {
  const runtime = createHookRuntime();
  const opened: string[] = [];
  const Pressable = Stub("Pressable");
  const ScrollView = Stub("ScrollView");
  const mod = loadTsxModule(
    resolve(SEARCH_DIR, "../sync/SpacesParts.tsx"),
    {
      "react-native": {
        Pressable,
        ScrollView,
        StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
        Text: Stub("Text"),
        useWindowDimensions: () => ({ width: 393, height: 852, fontScale: 1 }),
        View: Stub("View"),
      },
      "../../lib/sfSymbols": { sfSymbol: () => null },
      "../../state/settings/nav": { openSettings: () => undefined },
      "../../state/sync/actions": { openRemote: () => undefined, opensRemotely: () => true },
      "../../state/sync/spaces": { remoteTitle: (t: string, u: string) => t || u },
      "../../state/browse/tabMenus": { copyLink: () => undefined, shareUrl: () => undefined },
      "../ui": {
        capsule: (n: number) => n / 2,
        Favicon: Stub("Favicon"),
        ink: { clear: "transparent" },
        font: { caption: { lineHeight: 14 }, title2: {}, subheadline: {} },
        iconRoles: { copyLink: "link", share: "share" },
        isSymbolName: () => false,
        screenReaderActions: () => ({}),
        space: { xs: 4, s: 8, l: 16, xl: 20, xxl: 24 },
        spacesLayout: { tileGap: 4, tileFaceRadius: 12, switchWidth: 40, switchHeight: 40, switchUnselectedOpacity: 0.5, dot: 8, stackGap: 8, buttonTop: 12 },
        Symbol: Stub("Symbol"),
        useTheme: () => ({ groupFill: "#eee", secondaryLabel: "#666", label: "#000", tertiaryFill: "#ddd", separator: "#ccc" }),
        ActionButton: Stub("ActionButton"),
        slopToReach: () => undefined,
        Press: Pressable,
      },
      "../../lib/sharedWords": { actionWords: { copyLink: "Copy", share: "Share", open: "Open" }, destinationWords: { sync: "Sync" } },
    },
    runtime.react,
  );
  const Tiles = mod.Tiles as (p: Record<string, unknown>) => ElementNode;
  const expand = (node: unknown): unknown => {
    if (!node || typeof node !== "object") return node;
    if (Array.isArray(node)) return node.map(expand);
    const el = node as ElementNode;
    if (typeof el.type === "function" && el.type !== Pressable && el.type !== ScrollView && el.type.name !== "View" && el.type.name !== "Text" && el.type.name !== "Favicon" && el.type.name !== "Symbol") {
      runtime.reset();
      return expand(runtime.render(el.type as (p: Record<string, unknown>) => unknown, el.props));
    }
    if (el.props && "children" in el.props) return { type: el.type, props: { ...el.props, children: expand(el.props.children) } };
    return el;
  };
  const makeTiles = (count: number) => Array.from({ length: count }, (_, i) => ({ key: `pin-${i}`, url: `https://pin${i}.example.com`, title: `Pin ${i}` }));

  runtime.reset();
  const compact = expand(
    runtime.render(Tiles, {
      tiles: makeTiles(3),
      profileId: "p1",
      spacing: { spacing: 16, icon: 52, fill: "#eee" },
      open: (url: string) => opened.push(url),
      onFolder: () => undefined,
      onLink: () => undefined,
    }),
  );
  assert.equal(findByTestID(compact, "spaceTilesScroll").length, 0);

  runtime.reset();
  const overflowing = expand(
    runtime.render(Tiles, {
      tiles: makeTiles(7),
      profileId: "p1",
      spacing: { spacing: 16, icon: 52, fill: "#eee" },
      open: (url: string) => opened.push(url),
      onFolder: () => undefined,
      onLink: () => undefined,
    }),
  );
  const scroller = findByTestID(overflowing, "spaceTilesScroll")[0];
  assert.ok(scroller);
  assert.equal(scroller.props.horizontal, true);
  const faces = findByTestID(scroller, "spaceTileFace");
  assert.equal(faces.length, 7);

  const collectPressables = (node: unknown, out: ElementNode[] = []): ElementNode[] => {
    if (!node || typeof node !== "object") return out;
    if (Array.isArray(node)) {
      for (const item of node) collectPressables(item, out);
      return out;
    }
    const el = node as ElementNode;
    if (el.type === Pressable) out.push(el);
    if (el.props && "children" in el.props) collectPressables(el.props.children, out);
    return out;
  };
  const buttons = collectPressables(scroller);
  assert.equal(buttons.length, 7);
  (buttons[6]!.props.onPress as () => void)();
  assert.deepEqual(opened, ["https://pin6.example.com"]);
});
