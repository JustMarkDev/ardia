import { useEffect, useLayoutEffect, useMemo, useRef, type ComponentType, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { Gesture } from "react-native-gesture-handler";
import Animated, { cancelAnimation, runOnUI, useAnimatedStyle, useSharedValue, withDelay, withTiming, type SharedValue } from "react-native-reanimated";
import { scheduleOnRN } from "react-native-worklets";
import { haptic } from "../../state/app/haptics";
import { useLookOf } from "../../state/sync/hooks";
import { pickSpace, selectedProfileId, syncData, type SyncedProfile } from "../../state/sync/store";
import { publicUsageCountingWindow } from "../../state/telemetry/telemetry";
import { useTabs } from "../../state/tabs/store";
import type { BrowserTab } from "../../state/tabs/tabModels";
import { spacePreviewOrder } from "../../state/tabs/tabsState";
import { initialDeckScroll, type DeckGeometry } from "../../lib/deckGeometry";
import { SPACE_PAGING, releaseSpaceDrag, spaceNeighbourShown, spacePageOffset, spaceShiftAfterEntering, type SpaceRelease } from "../../lib/spacePaging";
import { DEFAULT_PROFILE_COLOR, PROFILE_PRESETS, ProfileLookContext, spaceColor, spaceMotion } from "../ui";
import type { DeckMotion } from "./DeckCard";

const SETTLE = spaceMotion.settle;
const DOTS_IN = spaceMotion.dotsIn;
const DOTS_OUT = spaceMotion.dotsOut;
const PEEK_CARDS = 4;

export type SpaceSwipeGesture = ReturnType<typeof Gesture.Pan>;

export function useSpacePager(spaces: readonly SyncedProfile[], current: string | null, width: number, enabled: boolean, slides: boolean) {
  const shift = useSharedValue(0);
  const dots = useSharedValue(0);
  const dragging = useSharedValue(false);
  const handoff = useSharedValue(0);
  const ids = useMemo(() => spaces.map((space) => space.syncId), [spaces]);
  const index = ids.indexOf(current ?? "");
  const count = ids.length;
  const canSwipe = enabled && index >= 0 && count > 1;
  const entering = useRef<string | null>(null);
  const live = useRef(false);
  const canLand = useRef(false);

  useLayoutEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      entering.current = null;
      dragging.value = false;
      handoff.value = 0;
      shift.value = 0;
      dots.value = 0;
    };
  }, [dragging, handoff, shift, dots]);

  useLayoutEffect(() => {
    canLand.current = canSwipe;
    if (!canSwipe || !slides) shift.value = 0;
    if (!canSwipe) {
      entering.current = null;
      dragging.value = false;
      handoff.value = 0;
      dots.value = 0;
    }
  }, [canSwipe, slides, dragging, handoff, shift, dots]);

  const gesture = useMemo(() => {
    const land = (from: string, id: string, deadline: number) => {
      if (!live.current || handoff.value !== deadline) return;
      const accepted = Date.now() < deadline && canLand.current && selectedProfileId() === from && syncData().view.profiles.some((space) => space.syncId === id);
      runOnUI((expected: number, keep: boolean) => {
        "worklet";
        if (handoff.value !== expected) return;
        cancelAnimation(shift);
        if (!keep) {
          handoff.value = 0;
          shift.value = withTiming(0, SETTLE);
          dots.value = withTiming(0, DOTS_OUT);
        }
      })(deadline, accepted);
      if (!accepted) return;
      entering.current = id;
      const countUsage = publicUsageCountingWindow();
      pickSpace(id, () => countUsage("spaces_swiped"));
    };
    const finish = (event?: SpaceRelease) => {
      "worklet";
      const target = releaseSpaceDrag(dragging, index, count, width, event);
      if (target === null) return;
      if (target === index) {
        shift.value = withTiming(0, SETTLE);
        dots.value = withTiming(0, DOTS_OUT);
        return;
      }
      dots.value = withDelay(SPACE_PAGING.dotsHoldMs, withTiming(0, DOTS_OUT));
      const deadline = Date.now() + SPACE_PAGING.handoffMs;
      handoff.value = deadline;
      if (slides) shift.value = withDelay(SPACE_PAGING.handoffMs, withTiming(0, SETTLE));
      haptic("detent");
      scheduleOnRN(land, ids[index]!, ids[target]!, deadline);
    };
    return Gesture.Pan()
      .withTestId("deckSpaceSwipe")
      .enabled(canSwipe)
      .maxPointers(1)
      .activeOffsetX([-SPACE_PAGING.activation, SPACE_PAGING.activation])
      .failOffsetY([-SPACE_PAGING.verticalFail, SPACE_PAGING.verticalFail])
      .onStart(() => {
        if (Date.now() < handoff.value) return;
        handoff.value = 0;
        dragging.value = true;
        shift.value = 0;
        dots.value = withTiming(1, DOTS_IN);
      })
      .onUpdate((event) => {
        if (dragging.value && slides) shift.value = spacePageOffset(event.translationX, index, count, width);
      })
      .onEnd((event, success) => finish(success ? event : undefined))
      .onTouchesCancelled(() => finish())
      .onFinalize(() => finish());
  }, [canSwipe, count, index, width, slides, ids, dots, dragging, handoff, shift]);

  const entered = (from: string | null, to: string | null) => {
    const was = ids.indexOf(from ?? "");
    const now = ids.indexOf(to ?? "");
    const slide = entering.current !== null && entering.current === to && slides && was >= 0 && now >= 0;
    entering.current = null;
    runOnUI((move: boolean, pageWidth: number, a: number, b: number) => {
      "worklet";
      dragging.value = false;
      handoff.value = 0;
      cancelAnimation(shift);
      shift.value = move ? spaceShiftAfterEntering(shift.value, pageWidth, a, b) : 0;
      if (move) shift.value = withTiming(0, SETTLE);
    })(slide, width, was, now);
    return slide;
  };

  return { shift, dots, gesture, entered, canSwipe };
}

export function spaceNeighbours(spaces: readonly SyncedProfile[], current: string | null): { before: SyncedProfile | null; after: SyncedProfile | null } {
  const at = Math.max(spaces.findIndex((space) => space.syncId === current), 0);
  return { before: spaces[at - 1] ?? null, after: spaces[at + 1] ?? null };
}

function useSpaceTabs(space: SyncedProfile | null): BrowserTab[] {
  const open = useTabs((s) => s.open);
  const spaces = useTabs((s) => s.spaces);
  const privates = useTabs((s) => s.privates);
  const selectedId = useTabs((s) => s.selectedId);
  return useMemo(() => (space ? spacePreviewOrder({ open, privates, selectedId }, { ...spaces, current: space.syncId }) : []), [open, privates, selectedId, spaces, space]);
}

type PeekProps = { space: SyncedProfile | null; side: -1 | 1; shift: SharedValue<number>; width: number; geometry: DeckGeometry; motion: DeckMotion; Card: ComponentType<PeekCardProps>; empty: ReactNode };

export type PeekCardProps = { tab: BrowserTab; index: number; geometry: DeckGeometry; motion: DeckMotion; onOpen: (index: number) => void; onClose: (index: number) => void; onCloseNow: (index: number) => void };

const ignore = () => undefined;

export function SpacePeek({ space, side, shift, width, geometry: g, motion, Card, empty }: PeekProps) {
  const tabs = useSpaceTabs(space);
  const ids = useMemo(() => tabs.map((tab) => tab.id), [tabs]);
  const orderIds = useSharedValue<readonly string[]>(ids);
  const scroll = useSharedValue(initialDeckScroll(ids.length));
  const shiftBy = useSharedValue(0);
  const fromSlots = useSharedValue({});
  const gap = useSharedValue(1);
  const dragIndex = useSharedValue(-1);
  const dragLift = useSharedValue(0);
  const leaving = useSharedValue({});
  const flyClock = useSharedValue(0);
  useEffect(() => {
    orderIds.value = ids;
    scroll.value = initialDeckScroll(ids.length);
  }, [ids, orderIds, scroll]);
  const peekMotion = useMemo<DeckMotion>(
    () => ({ ...motion, orderIds, scroll, shiftBy, fromSlots, gap, dragIndex, dragLift, leaving, flyClock }),
    [motion, orderIds, scroll, shiftBy, fromSlots, gap, dragIndex, dragLift, leaving, flyClock],
  );
  const style = useAnimatedStyle(() => {
    const seen = spaceNeighbourShown(shift.value, width, side);
    return { opacity: seen > 0 ? 1 : 0, transform: [{ translateX: shift.value + side * width }] };
  }, [side, width]);
  if (!space) return null;
  const first = Math.max(tabs.length - PEEK_CARDS, 0);
  return (
    <Animated.View testID={side < 0 ? "deckSpacePeekBefore" : "deckSpacePeekAfter"} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[StyleSheet.absoluteFill, style]}>
      {tabs.length ? tabs.slice(first).map((tab, offset) => <Card key={tab.id} tab={tab} index={first + offset} geometry={g} motion={peekMotion} onOpen={ignore} onClose={ignore} onCloseNow={ignore} />) : empty}
    </Animated.View>
  );
}

export function SpaceBackdropBlend({ space, side, shift, width, children }: { space: SyncedProfile | null; side: -1 | 1; shift: SharedValue<number>; width: number; children: ReactNode }) {
  const look = useLookOf(space, PROFILE_PRESETS, DEFAULT_PROFILE_COLOR);
  const style = useAnimatedStyle(() => ({ opacity: spaceNeighbourShown(shift.value, width, side) }), [side, width]);
  if (!space) return null;
  return (
    <Animated.View testID={side < 0 ? "deckSpaceBackdropBefore" : "deckSpaceBackdropAfter"} pointerEvents="none" style={[StyleSheet.absoluteFill, style]}>
      <ProfileLookContext.Provider value={look}>{children}</ProfileLookContext.Provider>
    </Animated.View>
  );
}

export function SpaceDots({ spaces, current, dark, dots, top }: { spaces: readonly SyncedProfile[]; current: string | null; dark: boolean; dots: SharedValue<number>; top: number }) {
  const style = useAnimatedStyle(() => ({ opacity: dots.value }));
  if (spaces.length < 2) return null;
  const index = Math.max(spaces.findIndex((space) => space.syncId === current), 0);
  return (
    <Animated.View testID="deckSpaceDots" pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.row, { top }, style]}>
      {spaces.map((space, dot) => {
        const tint = spaceColor(space.color);
        const ink = tint ? (dark ? tint.dark : tint.light) : dark ? "#FFFFFF" : "#000000";
        return <View key={space.syncId} style={[styles.dot, { backgroundColor: ink, opacity: dot === index ? 1 : 0.35 }, dot === index ? styles.current : null]} />;
      })}
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  row: { position: "absolute", left: 0, right: 0, flexDirection: "row", justifyContent: "center", alignItems: "center", gap: 8, height: 12 },
  dot: { width: 7, height: 7, borderRadius: 3.5 },
  current: { width: 8, height: 8, borderRadius: 4 },
});
