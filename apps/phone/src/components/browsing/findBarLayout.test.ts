import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const BROWSING_DIR = dirname(fileURLToPath(import.meta.url));
const FIND_BAR_PATH = resolve(BROWSING_DIR, "FindBar.tsx");

type ElementNode = { type: unknown; props: Record<string, unknown> };

function createReactStub() {
  const Fragment = Symbol("Fragment");
  const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): ElementNode => ({
    type,
    props: {
      ...(props ?? {}),
      ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }),
    },
  });
  return {
    Fragment,
    createElement,
    useRef: <T,>(current: T) => ({ current }),
    useEffect: () => undefined,
  };
}

function loadTsx(filePath: string, mocks: Record<string, unknown>): Record<string, unknown> {
  const source = readFileSync(filePath, "utf8");
  const transpiled = ts.transpileModule(source, {
    fileName: filePath,
    compilerOptions: { jsx: ts.JsxEmit.React, module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true },
  }).outputText;
  const fallbackRequire = createRequire(filePath);
  const exportsObj: Record<string, unknown> = {};
  const moduleObj = { exports: exportsObj };
  const customRequire = (specifier: string): unknown => (specifier in mocks ? mocks[specifier] : fallbackRequire(specifier));
  const fn = new Function("exports", "require", "module", "__filename", "__dirname", "React", transpiled);
  fn(exportsObj, customRequire, moduleObj, filePath, dirname(filePath), mocks.react);
  return moduleObj.exports as Record<string, unknown>;
}

function renderFindBar({
  os = "ios",
  reduced = false,
  keyboardHeight = 0,
  bottomInset = 34,
  fallbackKeyboard = 0,
}: {
  os?: "ios" | "android";
  reduced?: boolean;
  keyboardHeight?: number;
  bottomInset?: number;
  fallbackKeyboard?: number;
} = {}) {
  const react = createReactStub();
  const AnimatedView = Symbol("Animated.View");
  const View = Symbol("View");
  const Text = Symbol("Text");
  const TextInput = Symbol("TextInput");
  const fadeToken = Symbol("FadeInDuration");
  const keyboardHeightValue = { value: keyboardHeight };
  const reactions: Array<() => void> = [];
  let animatedStyleEvaluator: (() => Record<string, unknown>) | undefined;
  let keyboardConfig: unknown;
  let keyboardHookListening: boolean | undefined;
  const FieldAccessory = Symbol("FieldAccessory");

  const mod = loadTsx(FIND_BAR_PATH, {
    react,
    "react-native": {
      Platform: { OS: os },
      StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
      Text,
      TextInput,
      View,
    },
    "react-native-reanimated": {
      __esModule: true,
      default: { View: AnimatedView },
      Easing: { bezier: (...curve: number[]) => ({ curve }) },
      FadeIn: { duration: (ms: number) => ({ token: fadeToken, ms }) },
      useAnimatedKeyboard: (config?: unknown) => {
        keyboardConfig = config;
        return { height: keyboardHeightValue };
      },
      useSharedValue: <T,>(initial: T) => ({ value: initial }),
      useAnimatedReaction: <T,>(prepare: () => T, reactFn: (result: T, previous: T | null) => void) => {
        let previous: T | null = null;
        const step = () => {
          const next = prepare();
          if (next !== previous) {
            reactFn(next, previous);
            previous = next;
          }
        };
        step();
        reactions.push(step);
      },
      useAnimatedStyle: (fn: () => Record<string, unknown>) => {
        animatedStyleEvaluator = fn;
        return fn();
      },
      withTiming: (toValue: number, config: unknown) => ({ toValue, config }),
    },
    "react-native-safe-area-context": {
      useSafeAreaInsets: () => ({ top: 0, right: 0, bottom: bottomInset, left: 0 }),
    },
    "../../state/page/actions": {
      closeFind: () => undefined,
      findNext: () => undefined,
      findPrevious: () => undefined,
      typeFind: () => undefined,
    },
    "../../state/page/hooks": {
      useFindQuery: () => "test",
      useFindResult: () => ({ query: "test", active: 1, total: 3 }),
    },
    "../../state/page/pagePrompts": {
      findCount: () => ({ kind: "match", label: "1 of 3" }),
      findHasMatches: () => true,
    },
    "../search/useKeyboardHeight": {
      useKeyboardHeight: (listening?: boolean) => {
        keyboardHookListening = listening;
        return fallbackKeyboard;
      },
    },
    "../ui": {
      browseLayout: { findButton: 32, findGlyph: 16, hitTarget: 44 },
      controlRadius: (h: number) => h / 2,
      FieldAccessory,
      font: { body: {}, subheadline: {} },
      iconRoles: { clearText: "xmarkCircleFill" },
      pageInk: { findError: "#ff0000" },
      slopToReach: () => ({ top: 0, bottom: 0, left: 0, right: 0 }),
      smoothCorners: {},
      space: { xs: 4, s: 8, m: 12 },
      Symbol: Symbol("Symbol"),
      Tappable: Symbol("Tappable"),
      useReduceMotion: () => reduced,
      useTheme: () => ({
        canvas: "#ffffff",
        separator: "#cccccc",
        fieldFill: "#f2f2f2",
        fieldStroke: "#dddddd",
        foregroundSecondary: "#666666",
        foregroundTertiary: "#999999",
        spaceAccentInk: "#007aff",
        label: "#000000",
        tertiaryLabel: "#bbbbbb",
      }),
    },
    "../../lib/sharedWords": { actionWords: { clearText: "Clear Text" }, dismissWords: { done: "Done" } },
  });

  const FindBar = mod.FindBar as (props: { tabId: string }) => ElementNode;
  const tree = FindBar({ tabId: "tab-1" });
  const setAnimatedKeyboardHeight = (next: number) => {
    keyboardHeightValue.value = next;
    for (const run of reactions) run();
    return animatedStyleEvaluator?.() ?? {};
  };
  return { tree, mod, AnimatedView, fadeToken, keyboardConfig, keyboardHookListening, setAnimatedKeyboardHeight };
}

function flattenStyle(style: unknown): Record<string, unknown> {
  if (!style) return {};
  if (Array.isArray(style)) return Object.assign({}, ...style.map(flattenStyle));
  if (typeof style === "object") return { ...(style as Record<string, unknown>) };
  return {};
}

test("FindBar keeps keyboard ride and entrance animation on separate Animated.Views so transforms never collide", () => {
  const { tree, mod, AnimatedView, keyboardConfig, keyboardHookListening } = renderFindBar({
    os: "ios",
    reduced: false,
    keyboardHeight: 336,
    bottomInset: 34,
    fallbackKeyboard: 336,
  });

  assert.equal(tree.type, AnimatedView);
  assert.equal(tree.props.entering, undefined);
  assert.deepEqual(flattenStyle(tree.props.style).transform, [{ translateY: -302 }]);
  assert.deepEqual(keyboardConfig, { isStatusBarTranslucentAndroid: true, isNavigationBarTranslucentAndroid: true });
  assert.equal(keyboardHookListening, false);

  const inner = tree.props.children as ElementNode;
  assert.equal(inner.type, AnimatedView);
  assert.equal(inner.props.entering, mod.riseIn);
  assert.equal(flattenStyle(inner.props.style).transform, undefined);
  assert.equal(flattenStyle(inner.props.style).paddingBottom, 34);

  const riseIn = mod.riseIn as () => { initialValues: Record<string, unknown>; animations: Record<string, unknown> };
  const motion = riseIn();
  assert.deepEqual(motion.initialValues, { opacity: 0, transform: [{ translateY: 8 }] });
  assert.deepEqual(motion.animations, {
    opacity: { toValue: 1, config: { duration: 220, easing: { curve: [0.23, 1, 0.32, 1] } } },
    transform: [{ translateY: { toValue: 0, config: { duration: 220, easing: { curve: [0.23, 1, 0.32, 1] } } } }],
  });
});

test("FindBar keeps fade-only entrance under Reduce Motion and honors Android fallback when animated keyboard stays at 0", () => {
  const reduced = renderFindBar({ os: "ios", reduced: true, keyboardHeight: 0, bottomInset: 34 });
  assert.deepEqual(flattenStyle(reduced.tree.props.style).transform, [{ translateY: 0 }]);
  const reducedInner = reduced.tree.props.children as ElementNode;
  assert.deepEqual(reducedInner.props.entering, { token: reduced.fadeToken, ms: 220 });

  const android = renderFindBar({ os: "android", reduced: false, keyboardHeight: 0, bottomInset: 24, fallbackKeyboard: 280 });
  assert.equal(android.keyboardHookListening, true);
  assert.deepEqual(flattenStyle(android.tree.props.style).transform, [{ translateY: -280 }]);

  const lift = android.mod.findBarKeyboardLift as (
    keyboardHeight: number,
    bottomInset: number,
    fallback?: number,
    animatedTrackingActive?: boolean,
  ) => number;
  assert.equal(lift(0, 34), 0);
  assert.equal(lift(20, 34), 0);
  assert.equal(lift(336, 34), -302);
  assert.equal(lift(0, 24, 280), -280);
  assert.equal(lift(0, 24, 280, true), 0);
});

test("FindBar follows a shrinking animated keyboard down on Android even while JS fallback lags", () => {
  const android = renderFindBar({ os: "android", reduced: false, keyboardHeight: 0, bottomInset: 24, fallbackKeyboard: 280 });
  assert.deepEqual(flattenStyle(android.tree.props.style).transform, [{ translateY: -280 }]);

  const shrinkingHeights = [304, 240, 180, 100, 24, 0];
  const lifts = shrinkingHeights.map((height) => {
    const style = android.setAnimatedKeyboardHeight(height);
    const transform = style.transform as Array<{ translateY: number }>;
    return transform[0]?.translateY;
  });
  assert.deepEqual(lifts, [-280, -216, -156, -76, 0, 0]);
});
