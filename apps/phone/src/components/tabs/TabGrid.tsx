import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type MutableRefObject } from "react";
import { haptic, haptics } from "../../state/app/haptics";
import { Platform, Pressable, StyleSheet, Text, View, type ViewInstance } from "react-native";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import Animated, { cancelAnimation, runOnJS, runOnUI, scrollTo, useAnimatedReaction, useAnimatedRef, useAnimatedScrollHandler, useAnimatedStyle, useSharedValue, withSpring, withTiming } from "react-native-reanimated";
import { TabDropView, tabDragAvailable, type TabDropPoint } from "@ardia/phone-native";
import { pullPagePose, type PullTarget } from "../../lib/deckPull";
import type { DeckGeometry } from "../../lib/deckGeometry";
import { shownTone } from "../../lib/pageTone";
import { useHeldDeckPicture, useHeldPageTone } from "../../state/browse/deckHold";
import { menuOpenedHaptic } from "../../state/browse/tabMenus";
import { actionWords } from "../../lib/sharedWords";
import { display } from "../../state/search/omnibox";
import type { BrowserTab } from "../../state/tabs/tabModels";
import { isUnseenReceived } from "../../lib/tabFace";
import { capsule, controlSize, FadeView, font, shadowCss, smoothCorners, stroke, PlateSymbol, TabFace, Tappable, tabsMotion, usePressStyle, useBackdropDark, useTheme } from "../ui";
import { ChromeGlass } from "../browsing/ChromeGlass";
import { CardIcon, CardMenu, deckHeaderTitle, ReceivedBadge, type CardDrag, type Reads } from "./DeckCard";
import { CLOSE_TAB, tabCardAccess, tabCardTitle, tabCardTitleText } from "./tabCard";
import { nativeMenus } from "../ui/MenuTrigger";
import { spring } from "../ui/motion";
import { deckHeaderBottom } from "./DeckHeader";
import { centredGridOffset, tabGridCloseCenter, tabGridCloseSlot, tabGridColumns, tabGridCorner, tabGridInsets, tabGridLayout, tabGridMotion, tabGridStartOffset } from "./tabGridLayout";
import { movedOrder, TAB_GRID_SWIPE, tabGridContentHeight, tabGridDragEdgeSpeed, tabGridDropBefore, tabGridFaceCenter, tabGridFrameVisible, tabGridIndexAt, tabGridRowsShown, tabGridSpot, tabGridSwipeCloses, tabGridSwipeFade, type TabGridMetrics, type TabGridRows } from "./tabGridPlace";
import { deckPull, PULL_STAGE, releaseLiveDeckPreview } from "../../state/browse/deckPull";
import { deckTurn } from "../../state/browse/deckTurn";

export type GridFrame = { centerX: number; centerY: number; width: number; height: number; corner: number };

export type GridPlaces = { frameOf: (id: string) => GridFrame | null };

type Props = {
  tabs: readonly BrowserTab[];
  selectedId: string | null;
  geometry: DeckGeometry;
  reduceMotion: boolean;
  shown?: boolean;
  incognito?: boolean;
  opensIncognito?: boolean;
  covering?: Reads<string>;
  places?: MutableRefObject<GridPlaces | null>;
  onFocusFrame?: (id: string, frame: GridFrame) => void;
  onOpen: (id: string) => void;
  onClose: (id: string, swiped?: boolean) => boolean | void;
  onMove?: (id: string, before: string | null) => void;
  onNewTab?: () => void;
};

type Leaving = { tab: BrowserTab; index: number; swiped: boolean };

type Drag = { id: string; to: number };

const NO_LEAVING: Leaving[] = [];

export function TabGrid({ tabs, selectedId, geometry: g, reduceMotion, shown = true, incognito = false, opensIncognito = incognito, covering, places, onFocusFrame, onOpen, onClose, onMove, onNewTab }: Props) {
  const insets = tabGridInsets(g.safeTop, deckHeaderBottom(), g.height, g.barCenterY, controlSize.bar, g.safeSide);
  const columns = tabGridColumns(g.width - insets.side * 2, tabGridLayout.edge);
  const aspect = g.width / Math.max(g.height, 1);
  const faceHeight = columns.width / Math.max(aspect, 0.01);
  const closeCorner = tabGridCorner(g.screenCorner, tabGridLayout.edge, columns.width, faceHeight);
  const corner = Math.min(g.cardCorner, Math.max(Math.min(columns.width, faceHeight) / 2, 0));
  const viewportTop = insets.top - tabGridLayout.topFade;
  const metrics = useMemo<TabGridMetrics>(
    () => ({ columns: columns.count, columnWidth: columns.width, columnSpacing: tabGridLayout.edge, side: insets.side, topPadding: tabGridCloseSlot.topPadding, bottomInset: insets.bottom, headerHeight: tabGridCloseSlot.side, headerGap: tabGridCloseSlot.cellSpacing, faceHeight, rowSpacing: tabGridCloseSlot.rowSpacing }),
    [columns.count, columns.width, insets.side, insets.bottom, faceHeight],
  );
  const [drag, setDrag] = useState<Drag | null>(null);
  const [leaving, setLeaving] = useState<Leaving[]>(NO_LEAVING);
  const dragFrom = drag ? tabs.findIndex((tab) => tab.id === drag.id) : -1;
  const dragTo = drag && dragFrom >= 0 ? Math.min(Math.max(drag.to, 0), Math.max(tabs.length - 1, 0)) : -1;
  const shownTabs = useMemo(() => (drag && dragFrom >= 0 ? movedOrder(tabs, dragFrom, dragTo) : tabs), [tabs, drag, dragFrom, dragTo]);
  const wanted = selectedId && tabs.some((tab) => tab.id === selectedId) ? selectedId : (tabs[tabs.length - 1]?.id ?? null);
  const [focusId, setFocusId] = useState(wanted);
  if (!shown && focusId !== wanted) setFocusId(wanted);
  const [viewport, setViewport] = useState(() => Math.max(g.height - viewportTop, 1));
  const showsNewTab = Boolean(onNewTab) && shownTabs.length > 0;
  const totalCells = shownTabs.length + (showsNewTab ? 1 : 0);
  const content = tabGridContentHeight(totalCells, metrics);
  const [startOffset] = useState(() => {
    const focus = tabs.findIndex((tab) => tab.id === focusId);
    const initialCells = tabs.length + (onNewTab && tabs.length > 0 ? 1 : 0);
    return tabGridStartOffset(focus, initialCells, columns.count, metrics.headerHeight + metrics.headerGap + metrics.faceHeight, g.height - viewportTop, insets.bottom);
  });
  const scroll = useAnimatedRef<Animated.ScrollView>();
  const offset = useSharedValue(startOffset);
  const [rows, setRows] = useState<TabGridRows>(() => tabGridRowsShown(startOffset, viewport, tabs.length + (onNewTab && tabs.length > 0 ? 1 : 0), metrics));
  const rowsKey = useRef(`${rows.first}:${rows.last}`);
  const showRows = useCallback(
    (at: number) => {
      const next = tabGridRowsShown(at, viewport, totalCells, metrics);
      const key = `${next.first}:${next.last}`;
      if (key === rowsKey.current) return;
      rowsKey.current = key;
      setRows(next);
    },
    [viewport, totalCells, metrics],
  );
  useLayoutEffect(() => showRows(offset.value), [showRows]);
  const stride = metrics.headerHeight + metrics.headerGap + metrics.faceHeight + metrics.rowSpacing;
  useAnimatedReaction(
    () => Math.floor(offset.value / Math.max(stride / 2, 1)),
    (step, was) => {
      if (was !== null && step !== was) runOnJS(showRows)(offset.value);
    },
    [stride, showRows],
  );
  const onScroll = useAnimatedScrollHandler({
    onScroll: (event) => {
      offset.value = event.contentOffset.y;
    },
    onBeginDrag: () => {
      releaseLiveDeckPreview(deckTurn.live.value);
    },
  });
  const frameAt = useCallback(
    (index: number, at: number): GridFrame => {
      const face = tabGridFaceCenter(index, metrics);
      return { centerX: face.x, centerY: viewportTop + face.y - at, width: metrics.columnWidth, height: metrics.faceHeight, corner };
    },
    [metrics, viewportTop, corner],
  );
  const latest = useRef({ tabs, shownTabs, frameAt, metrics, viewport, content, screenHeight: g.height, shown });
  latest.current = { tabs, shownTabs, frameAt, metrics, viewport, content, screenHeight: g.height, shown };
  useLayoutEffect(() => {
    if (!places) return;
    places.current = {
      frameOf: (id) => {
        const index = latest.current.shownTabs.findIndex((tab) => tab.id === id);
        if (index < 0) return null;
        const frame = latest.current.frameAt(index, offset.value);
        return tabGridFrameVisible(frame, latest.current.screenHeight) ? frame : null;
      },
    };
    return () => {
      places.current = null;
    };
  }, [places]);
  const centred = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (shown) return;
    const index = focusId ? tabs.findIndex((tab) => tab.id === focusId) : -1;
    if (!focusId || index < 0) return;
    const spot = tabGridSpot(index, metrics);
    const at = centredGridOffset(spot.y, metrics.headerHeight + metrics.headerGap + metrics.faceHeight, viewport, content);
    if (centred.current !== focusId || Math.abs(offset.value - at) > 0.5) {
      centred.current = focusId;
      offset.value = at;
      runOnUI((to: number) => {
        "worklet";
        scrollTo(scroll, 0, to, false);
      })(at);
      showRows(at);
    }
    onFocusFrame?.(focusId, frameAt(index, at));
  }, [shown, focusId, tabs, metrics, viewport, content]);

  const leave = useCallback((tab: BrowserTab, swiped: boolean): boolean => {
    const index = latest.current.shownTabs.findIndex((other) => other.id === tab.id);
    if (index < 0) return false;
    if (onClose(tab.id, swiped) === false) return false;
    setLeaving((now) => (now.some((card) => card.tab.id === tab.id) ? now : [...now, { tab, index, swiped }]));
    return true;
  }, [onClose]);
  const gone = useCallback((id: string) => setLeaving((now) => now.filter((card) => card.tab.id !== id)), []);
  useEffect(() => {
    if (!leaving.length) return;
    const alive = new Set(tabs.map((tab) => tab.id));
    if (leaving.some((card) => alive.has(card.tab.id))) setLeaving((now) => now.filter((card) => !alive.has(card.tab.id)));
  }, [tabs]);

  const draggable = Platform.OS === "ios" && !!onMove && tabDragAvailable() && nativeMenus();
  const dragState = useRef<Drag | null>(null);
  dragState.current = drag;
  const autoScroll = useRef<ReturnType<typeof setInterval> | null>(null);
  const autoScrollState = useRef<{ x: number; inView: number; speed: number } | null>(null);
  const stopAutoScroll = useCallback(() => {
    if (autoScroll.current !== null) clearInterval(autoScroll.current);
    autoScroll.current = null;
    autoScrollState.current = null;
  }, []);
  useEffect(() => stopAutoScroll, [stopAutoScroll]);
  useEffect(() => {
    if (shown) return;
    stopAutoScroll();
    if (dragState.current !== null) {
      dragState.current = null;
      setDrag(null);
    }
    setLeaving((now) => (now.length ? NO_LEAVING : now));
  }, [shown, stopAutoScroll]);
  useEffect(() => {
    if (!drag) return;
    if (!draggable || dragFrom < 0) {
      stopAutoScroll();
      dragState.current = null;
      setDrag(null);
      return;
    }
    if (dragTo !== drag.to) {
      const clamped = { id: drag.id, to: dragTo };
      dragState.current = clamped;
      setDrag(clamped);
    }
  }, [drag, draggable, dragFrom, dragTo, stopAutoScroll]);
  const edgeScroll = (x: number, y: number) => {
    const speed = tabGridDragEdgeSpeed(y, offset.value, latest.current.viewport, DRAG_EDGE, DRAG_EDGE_STEP);
    if (speed === 0) {
      stopAutoScroll();
      return;
    }
    autoScrollState.current = { x, inView: y - offset.value, speed };
    if (autoScroll.current !== null) return;
    let lastTick = performance.now();
    autoScroll.current = setInterval(() => {
      const state = autoScrollState.current;
      const now = dragState.current;
      if (!state || !now || state.speed === 0) {
        stopAutoScroll();
        return;
      }
      const tickNow = performance.now();
      const scale = Math.min(Math.max((tickNow - lastTick) / (1000 / 60), 0.25), 3);
      lastTick = tickNow;
      const maxOffset = Math.max(latest.current.content - latest.current.viewport, 0);
      const nextOffset = Math.min(Math.max(offset.value + state.speed * scale, 0), maxOffset);
      if (Math.abs(nextOffset - offset.value) < 0.5) return;
      runOnUI((next: number) => {
        "worklet";
        offset.value = next;
        scrollTo(scroll, 0, next, false);
      })(nextOffset);
      const to = tabGridIndexAt(state.x, nextOffset + state.inView, latest.current.tabs.length, latest.current.metrics);
      if (to >= 0 && to !== now.to) {
        const updated = { id: now.id, to };
        dragState.current = updated;
        haptics.tick();
        setDrag(updated);
      }
    }, DRAG_EDGE_MS);
  };
  const dragHandlers = useMemo<CardDrag | undefined>(
    () =>
      draggable
        ? {
            onStart: (id) => {
              if (!latest.current.shown) return;
              const at = latest.current.tabs.findIndex((tab) => tab.id === id);
              if (at < 0) return;
              const started = { id, to: at };
              dragState.current = started;
              setDrag(started);
            },
            onEnd: (id) => {
              if (dragState.current?.id !== id) return;
              stopAutoScroll();
              dragState.current = null;
              setDrag(null);
            },
          }
        : undefined,
    [draggable, stopAutoScroll],
  );
  const dragMoved = (point: TabDropPoint) => {
    const now = dragState.current;
    if (!now || now.id !== point.id) return;
    edgeScroll(point.x, point.y);
    const to = tabGridIndexAt(point.x, point.y, latest.current.tabs.length, latest.current.metrics);
    if (to < 0 || to === now.to) return;
    const updated = { id: now.id, to };
    dragState.current = updated;
    haptics.tick();
    setDrag(updated);
  };
  const dropped = (point: TabDropPoint) => {
    stopAutoScroll();
    const now = dragState.current;
    if (!now || now.id !== point.id) return;
    const current = latest.current.tabs;
    if (!current.some((tab) => tab.id === now.id)) {
      dragState.current = null;
      setDrag(null);
      return;
    }
    const rawTo = tabGridIndexAt(point.x, point.y, current.length, latest.current.metrics);
    const to = rawTo >= 0 ? rawTo : Math.min(Math.max(now.to, 0), Math.max(current.length - 1, 0));
    const before = tabGridDropBefore(current.map((tab) => tab.id), now.id, to);
    if (to !== now.to) {
      const updated = { id: now.id, to };
      dragState.current = updated;
      setDrag(updated);
    }
    haptics.tap();
    onMove?.(now.id, before);
  };
  const moveStep = useCallback(
    (id: string, delta: -1 | 1) => {
      if (!onMove) return;
      const current = latest.current.tabs;
      const at = current.findIndex((tab) => tab.id === id);
      if (at < 0) return;
      const target = at + delta;
      if (target < 0 || target >= current.length) return;
      const before = tabGridDropBefore(current.map((tab) => tab.id), id, target);
      haptics.tick();
      onMove(id, before);
    },
    [onMove],
  );
  const landing = drag && dragTo >= 0 ? landingFor(dragTo, metrics) : null;
  const dragging = drag !== null;

  const mounted: { tab: BrowserTab; index: number; leaving: Leaving | null }[] = [];
  const shownRows = totalCells > 0 && (rows.last < 0 || rows.first * metrics.columns >= totalCells) ? tabGridRowsShown(offset.value, viewport, totalCells, metrics) : rows;
  const firstIndex = shownRows.first * metrics.columns;
  const lastIndex = (shownRows.last + 1) * metrics.columns - 1;
  shownTabs.forEach((tab, index) => {
    if ((index >= firstIndex && index <= lastIndex) || tab.id === drag?.id) mounted.push({ tab, index, leaving: null });
  });
  for (const card of leaving) if (!shownTabs.some((tab) => tab.id === card.tab.id)) mounted.push({ tab: card.tab, index: card.index, leaving: card });

  const cells = [
    ...mounted.map(({ tab, index, leaving: going }) => (
      <TabGridTile
        key={tab.id}
        tab={tab}
        selected={tab.id === selectedId}
        index={index}
        metrics={metrics}
        corner={corner}
        closeCorner={closeCorner}
        aspect={aspect}
        reduceMotion={reduceMotion}
        lifted={tab.id === drag?.id}
        dragging={dragging}
        canMoveEarlier={!!onMove && index > 0}
        canMoveLater={!!onMove && index < shownTabs.length - 1}
        leaving={going}
        covering={covering}
        drag={dragHandlers}
        onOpen={onOpen}
        onLeave={leave}
        onGone={gone}
        onMoveStep={onMove ? moveStep : undefined}
      />
    )),
    ...(showsNewTab && onNewTab && shownTabs.length >= firstIndex && shownTabs.length <= lastIndex
      ? [
          <TabGridNewTabTile
            key="tab-grid-new-tab"
            index={shownTabs.length}
            metrics={metrics}
            corner={corner}
            aspect={aspect}
            reduceMotion={reduceMotion}
            dragging={dragging}
            incognito={incognito}
            opensIncognito={opensIncognito}
            onPress={onNewTab}
          />,
        ]
      : []),
  ];
  return (
    <FadeView testID="tabGrid" top={{ length: tabGridLayout.topFade }} style={[styles.viewport, { top: viewportTop }]}>
      <Animated.ScrollView
        bounces alwaysBounceVertical={false} overScrollMode="auto"
        testID="tabGridScroll"
        scrollsToTop={shown}
        ref={scroll}
        contentOffset={{ x: 0, y: startOffset }}
        onLayout={(event) => {
          const height = event.nativeEvent.layout.height;
          if (height > 0 && Math.abs(height - viewport) > 0.5) setViewport(height);
        }}
        onScroll={onScroll}
        scrollEventThrottle={1}
        showsVerticalScrollIndicator={false}
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={{ height: content }}
      >
        {draggable ? (
          <TabDropView testID="tabGridDrop" style={styles.drop} landing={landing} onTabDragMove={dragMoved} onTabDrop={dropped} onTabDragExit={stopAutoScroll} onTabDropEnd={stopAutoScroll}>
            {cells}
          </TabDropView>
        ) : (
          <View style={styles.drop}>{cells}</View>
        )}
      </Animated.ScrollView>
    </FadeView>
  );
}

const landingFor = (index: number, metrics: TabGridMetrics) => {
  const face = tabGridFaceCenter(index, metrics);
  return { x: face.x, y: face.y, width: metrics.columnWidth };
};

type TileProps = {
  tab: BrowserTab;
  selected: boolean;
  index: number;
  metrics: TabGridMetrics;
  corner: number;
  closeCorner: number;
  aspect: number;
  reduceMotion: boolean;
  lifted: boolean;
  dragging: boolean;
  canMoveEarlier: boolean;
  canMoveLater: boolean;
  leaving: Leaving | null;
  covering?: Reads<string>;
  drag?: CardDrag;
  onOpen: (id: string) => void;
  onLeave: (tab: BrowserTab, swiped: boolean) => boolean;
  onGone: (id: string) => void;
  onMoveStep?: (id: string, delta: -1 | 1) => void;
};

const TabGridTile = memo(function TabGridTile({ tab, selected, index, metrics, corner, closeCorner, aspect, reduceMotion, lifted, dragging, canMoveEarlier, canMoveLater, leaving, covering, drag, onOpen, onLeave, onGone, onMoveStep }: TileProps) {
  const theme = useTheme();
  const tone = shownTone(useHeldPageTone(tab.id), tab.themeColorHex);
  const picture = useHeldDeckPicture(tab, selected);
  const host = display(tab.url).host;
  const title = tabCardTitle(tab, host);
  const id = tab.id;
  const spot = tabGridSpot(index, metrics);
  const x = useSharedValue(spot.x);
  const y = useSharedValue(spot.y);
  const swipe = useSharedValue(0);
  const fade = useSharedValue(1);
  const placed = useRef(spot);
  useLayoutEffect(() => {
    if (placed.current.x === spot.x && placed.current.y === spot.y) return;
    placed.current = spot;
    if (reduceMotion) {
      x.value = withTiming(spot.x, { duration: tabsMotion.fade });
      y.value = withTiming(spot.y, { duration: tabsMotion.fade });
    } else {
      x.value = withSpring(spot.x, tabGridMotion.reflow);
      y.value = withSpring(spot.y, tabGridMotion.reflow);
    }
  }, [spot.x, spot.y, reduceMotion]);
  const width = metrics.columnWidth;
  const leavingNow = leaving !== null;
  const fadesOut = leavingNow && !leaving.swiped;
  useEffect(() => {
    if (!leavingNow) {
      cancelAnimation(swipe);
      cancelAnimation(fade);
      swipe.value = 0;
      fade.value = 1;
      return;
    }
    if (!leaving || leaving.swiped) return;
    fade.value = withTiming(0, { duration: tabsMotion.fade }, () => {
      runOnJS(onGone)(id);
    });
  }, [leavingNow, leaving?.swiped]);
  const leaveNow = () => {
    if (leavingNow || lifted || dragging) return;
    onLeave(tab, false);
  };
  const closeFromX = () => {
    if (leavingNow || lifted || dragging) return;
    if (onLeave(tab, false) === false) return;
    haptic("land");
  };
  const swiped = () => {
    if (leavingNow || lifted || dragging) return;
    if (onLeave(tab, true) === false) {
      cancelAnimation(swipe);
      cancelAnimation(fade);
      swipe.value = 0;
      fade.value = 1;
      return;
    }
    haptics.tap();
  };
  const flown = () => onGone(id);
  const pan = useMemo(
    () =>
      Gesture.Pan()
        .withTestId("tabGridSwipe")
        .enabled(!leavingNow && !lifted && !dragging)
        .activeOffsetX([-TAB_GRID_SWIPE.activation, TAB_GRID_SWIPE.activation])
        .failOffsetY([-TAB_GRID_SWIPE.verticalFail, TAB_GRID_SWIPE.verticalFail])
        .onStart(() => {
          cancelAnimation(swipe);
          releaseLiveDeckPreview(deckTurn.live.value);
        })
        .onUpdate((event) => {
          swipe.value = event.translationX;
        })
        .onEnd((event, success) => {
          if (!success) return;
          if (tabGridSwipeCloses(swipe.value, event.velocityX, width)) {
            runOnJS(swiped)();
            if (reduceMotion) {
              fade.value = withTiming(0, { duration: tabsMotion.fade }, () => {
                runOnJS(flown)();
              });
            } else {
              const away = Math.sign(swipe.value) * (width * 2 + Math.abs(swipe.value));
              swipe.value = withSpring(away, { ...TILE_FLY, velocity: event.velocityX, overshootClamping: true }, () => {
                runOnJS(flown)();
              });
            }
            return;
          }
          swipe.value = reduceMotion
            ? withTiming(0, { duration: tabsMotion.fade })
            : withSpring(0, { ...TILE_RETURN, velocity: event.velocityX, overshootClamping: true });
        })
        .onFinalize((_event, success) => {
          if (!success && swipe.value !== 0) {
            swipe.value = reduceMotion
              ? withTiming(0, { duration: tabsMotion.fade })
              : withSpring(0, { ...TILE_RETURN, overshootClamping: true });
          }
        }),
    [leavingNow, lifted, dragging, width, reduceMotion],
  );
  const tileStyle = useAnimatedStyle(() => ({
    opacity: lifted ? 0 : fade.value * tabGridSwipeFade(swipe.value, width),
    transform: [{ translateX: x.value + swipe.value }, { translateY: y.value }, { scale: fadesOut && !reduceMotion ? 0.94 + 0.06 * fade.value : 1 }],
  }), [width, fadesOut, lifted, reduceMotion]);
  const coverStyle = useAnimatedStyle(() => {
    const growing = deckPull.stage.value === PULL_STAGE.growing && deckPull.id.value === id && !deckPull.steady.value;
    return { opacity: growing || (covering && covering.value === id) ? 0 : 1 };
  }, [covering, id]);
  const card = useRef<ViewInstance>(null);
  const cardPress = usePressStyle("icon");
  const fill = tone.top ?? theme.canvas;
  const deckDark = useBackdropDark("deck", tab.isPrivate);
  const open = () => {
    if (leavingNow || lifted || dragging) return;
    onOpen(id);
  };
  const moveEarlier = onMoveStep && canMoveEarlier ? () => onMoveStep(id, -1) : undefined;
  const moveLater = onMoveStep && canMoveLater ? () => onMoveStep(id, 1) : undefined;
  const closeAt = tabGridCloseCenter(closeCorner, tabGridLayout.closePlate) - tabGridCloseSlot.side / 2;
  return (
    <GestureDetector gesture={pan}>
      <Animated.View
        testID="tabGridCell"
        collapsable={false}
        pointerEvents={leavingNow ? "none" : "auto"}
        importantForAccessibility={leavingNow ? "no-hide-descendants" : "auto"}
        accessibilityElementsHidden={leavingNow}
        style={[styles.cell, { width }, tileStyle]}
      >
        <View testID="tabGridHeader" style={styles.header}>
          <CardIcon tab={tab} />
          <Text testID="tabGridTitle" {...tabCardTitleText} style={[font.footnote, styles.title, { color: theme.headerText }]}>
            {deckHeaderTitle(tab, title)}
          </Text>
        </View>
        <View testID="tabGridCardArea">
        <CardMenu testID="tabGridCardMenu" tab={tab} close={leaveNow} haptic={menuOpenedHaptic} drag={drag} style={{ borderRadius: corner }}>
          {({ onLongPress, openFor }) => (
            <Pressable
              ref={card}
              testID="tabGridCard"
              {...tabCardAccess({ tab, title, host, selected, open, close: leaveNow, moveEarlier, moveLater, menu: onLongPress && !nativeMenus() ? () => (openFor ? openFor(card.current) : onLongPress()) : undefined })}
              onPress={open}
              onLongPress={onLongPress}
              style={cardPress}
            >
              <Animated.View testID="tabGridFace" style={[styles.card, { width, height: width / aspect, borderRadius: corner, backgroundColor: fill, boxShadow: shadowCss("card", theme.dark) }, coverStyle]}>
                <TabFace tab={tab} title={title} host={host} tone={tone.top} roles={theme} paintedAs={`deck:${tab.id}`} picture={picture} />
                {isUnseenReceived(tab) ? <ReceivedBadge cardCorner={corner} /> : null}
                <View
                  testID="tabGridEdge"
                  pointerEvents="none"
                  style={[styles.edge, { borderRadius: corner }, selected ? { borderWidth: tabGridLayout.selectedEdge, borderColor: theme.spaceAccentGlyph } : { borderWidth: stroke.chrome, borderColor: theme.cardEdge }]}
                />
              </Animated.View>
            </Pressable>
          )}
        </CardMenu>
        <Tappable testID="tabGridClose" kind="icon" scales={false} label={CLOSE_TAB} onPress={closeFromX} style={[styles.closeSlot, { top: closeAt, right: closeAt }]}>
          <ChromeGlass testID="tabGridClosePlate" shape="circle" cornerRadius={CLOSE_CORNER} incognito={tab.isPrivate} dark={deckDark} style={styles.closePlate}>
            <View pointerEvents="none">
              <PlateSymbol name="xmark" size={tabGridLayout.closeGlyph} role="secondaryLabel" />
            </View>
          </ChromeGlass>
        </Tappable>
        </View>
      </Animated.View>
    </GestureDetector>
  );
});

const TabGridNewTabTile = memo(function TabGridNewTabTile({
  index,
  metrics,
  corner,
  aspect,
  reduceMotion,
  dragging,
  incognito,
  opensIncognito,
  onPress,
}: {
  index: number;
  metrics: TabGridMetrics;
  corner: number;
  aspect: number;
  reduceMotion: boolean;
  dragging: boolean;
  incognito: boolean;
  opensIncognito: boolean;
  onPress: () => void;
}) {
  const theme = useTheme();
  const deckDark = useBackdropDark("deck", incognito);
  const cardPress = usePressStyle("icon");
  const spot = tabGridSpot(index, metrics);
  const x = useSharedValue(spot.x);
  const y = useSharedValue(spot.y);
  const placed = useRef(spot);
  useLayoutEffect(() => {
    if (placed.current.x === spot.x && placed.current.y === spot.y) return;
    placed.current = spot;
    if (reduceMotion) {
      x.value = withTiming(spot.x, { duration: tabsMotion.fade });
      y.value = withTiming(spot.y, { duration: tabsMotion.fade });
    } else {
      x.value = withSpring(spot.x, tabGridMotion.reflow);
      y.value = withSpring(spot.y, tabGridMotion.reflow);
    }
  }, [spot.x, spot.y, reduceMotion]);
  const width = metrics.columnWidth;
  const tileStyle = useAnimatedStyle(() => ({
    transform: [{ translateX: x.value }, { translateY: y.value }],
  }));
  const press = () => {
    if (dragging) return;
    haptics.tap();
    onPress();
  };
  return (
    <Animated.View testID="tabGridNewTabCell" style={[styles.cell, { width }, tileStyle]}>
      <View style={styles.header} />
      <Pressable
        testID="tabGridNewTab"
        accessibilityRole="button"
        accessibilityLabel={opensIncognito ? actionWords.newIncognitoTab : actionWords.newTab}
        disabled={dragging}
        onPress={press}
        style={cardPress}
      >
        <ChromeGlass
          testID="tabGridNewTabFace"
          shape="rounded"
          cornerRadius={corner}
          incognito={incognito}
          dark={deckDark}
          style={[styles.card, styles.newTabCard, { width, height: width / aspect, borderRadius: corner }]}
        >
          <View pointerEvents="none">
            <PlateSymbol name="plus" size={NEW_TAB_GLYPH} role="label" />
          </View>
          <View testID="tabGridNewTabEdge" pointerEvents="none" style={[styles.edge, { borderRadius: corner, borderWidth: stroke.chrome, borderColor: theme.cardEdge }]} />
        </ChromeGlass>
      </Pressable>
    </Animated.View>
  );
});

export function GridGrowingTile({ tab, geometry: g }: { tab: BrowserTab | null; geometry: DeckGeometry }) {
  const theme = useTheme();
  const id = tab?.id ?? "";
  const growingPose = () => {
    "worklet";
    const target: PullTarget | null = deckPull.target.value;
    const growing = deckPull.stage.value === PULL_STAGE.growing && deckPull.id.value === id && !deckPull.pageLive.value && !deckPull.steady.value;
    if (!target || !growing || target.id !== id) return null;
    const pose = pullPagePose(target, deckPull.shrink.value);
    return { pose, scale: Math.max(pose.scale, 0.01) };
  };
  const style = useAnimatedStyle(() => {
    const grown = growingPose();
    if (!grown) return { opacity: 0, transform: [{ translateX: 0 }, { translateY: 0 }, { scale: 1 }] };
    return { opacity: 1, transform: [{ translateX: grown.pose.x - g.width / 2 }, { translateY: grown.pose.y - g.height / 2 }, { scale: grown.scale }] };
  }, [id, g.width, g.height]);
  const corner = useAnimatedStyle(() => {
    const grown = growingPose();
    return { borderRadius: grown ? grown.pose.corner / grown.scale : 0 };
  }, [id]);
  if (!tab) return null;
  return (
    <Animated.View testID="tabGridGrowing" pointerEvents="none" style={[styles.growing, { width: g.width, height: g.height, backgroundColor: theme.canvas }, style, corner]}>
      <GrowingFace tab={tab} />
    </Animated.View>
  );
}

function GrowingFace({ tab }: { tab: BrowserTab }) {
  const theme = useTheme();
  const tone = shownTone(useHeldPageTone(tab.id), tab.themeColorHex);
  const picture = useHeldDeckPicture(tab, false);
  const host = display(tab.url).host;
  return <TabFace tab={tab} title={tabCardTitle(tab, host)} host={host} tone={tone.top} roles={theme} paintedAs={`grow:${tab.id}`} picture={picture} />;
}

const CLOSE_CORNER = capsule(tabGridLayout.closePlate);
const NEW_TAB_GLYPH = 28;
const TILE_FLY = spring(TAB_GRID_SWIPE.flyResponse, 1);
const TILE_RETURN = tabGridMotion.reflow;
const DRAG_EDGE = 72;
const DRAG_EDGE_STEP = 14;
const DRAG_EDGE_MS = 8;

const styles = StyleSheet.create({
  viewport: { position: "absolute", left: 0, right: 0, bottom: 0 },
  drop: { flex: 1 },
  cell: { position: "absolute", left: 0, top: 0, gap: tabGridCloseSlot.cellSpacing },
  header: { flexDirection: "row", alignItems: "center", gap: tabGridLayout.headerSpacing, height: tabGridCloseSlot.side },
  title: { flex: 1, fontWeight: "500" },
  closeSlot: { position: "absolute", width: tabGridCloseSlot.side, height: tabGridCloseSlot.side, alignItems: "center", justifyContent: "center" },
  closePlate: { width: tabGridLayout.closePlate, height: tabGridLayout.closePlate, alignItems: "center", justifyContent: "center", borderRadius: CLOSE_CORNER },
  card: { ...smoothCorners, overflow: "hidden" },
  newTabCard: { alignItems: "center", justifyContent: "center" },
  edge: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0, ...smoothCorners },
  growing: { position: "absolute", left: 0, top: 0, overflow: "hidden", ...smoothCorners },
});
