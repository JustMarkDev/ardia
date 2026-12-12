import { useEffect, useRef, useState } from "react";
import { liveTab } from "../../state/tabs/tabIndex";
import { Image, Platform, StyleSheet, Text, useWindowDimensions, View } from "react-native";
import Animated, { useAnimatedStyle, useSharedValue } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { collapsedPillCenter, floatingBarCenter } from "../../lib/deckGeometry";
import { display } from "../../state/search/omnibox";
import { MINI_PLAYER_WORDS } from "../../state/media/copy";
import { controlsThatFit, MINI_PLAYER_TARGET, miniPlayerLines, skipControls, type PlayingMedia, type SkipControl } from "../../state/media/nowPlaying";
import { closeMiniPlayer, floatMedia, noteMiniPlayerBeside, noteMiniPlayerShown, openMiniPlayerTab, setMiniPlayerRoom, skipMedia, toggleMediaPlayback, useMiniPlayer, useMiniPlayerBeside } from "../../state/media/store";
import { usePageBarDark, usePageBarShown } from "../../state/toasts/hooks";
import { concentricArtCorners, MINI_PLAYER_GLYPH, materialMiniPlayerGlyph, miniPlayerDark, miniPlayerGlyph, miniPlayerInk } from "./miniPlayerLook";
import { MINI_PLAYER_BESIDE } from "./miniPlayerTokens";
import { useTabs } from "../../state/tabs/store";
import { chromeLayout, Favicon, floatingBarLayout, font, PlateInk, PressInPlace, useDesign, useTheme } from "../ui";
import { ChromeGlass } from "../browsing/ChromeGlass";
import { NativeGlyph } from "../ui/Symbol";
import { MaterialArtwork } from "../ui/MaterialSymbol";
import { systemGlyphsAvailable } from "../ui/SystemGlyph";
import { GlassSource, PAGE_FROST, START_FROST, SURFACES_FROST } from "../ui/LookViews";
import { useBrowse } from "../../state/browse/store";
import { labTrace } from "../../platform/lab";
import { useBottomBarLayout } from "../ui/useBottomBarLayout";

export const MINI_PLAYER = { height: 56, radius: 28, inset: 8, art: 40, artRadius: 10, button: MINI_PLAYER_TARGET, gap: 10, maxWidth: 480, inMs: 180, outMs: 150, travel: 8, textScale: 1.35 } as const;

export const miniPlayerBottom = (safeBottom: number) => floatingBarCenter(safeBottom, Platform.OS) + floatingBarLayout.control / 2 + MINI_PLAYER.gap;

export const miniPlayerBesideBottom = (safeBottom: number) => collapsedPillCenter(safeBottom, Platform.OS, MINI_PLAYER_BESIDE.height) - MINI_PLAYER_BESIDE.height / 2;

export const miniPlayerBesideLeft = (windowWidth: number, pillWidth: number) => windowWidth / 2 + (pillWidth + MINI_PLAYER_BESIDE.gap) / 2 - MINI_PLAYER_BESIDE.width / 2;

export function MiniPlayer() {
  const { media, shows, skipSeconds } = useMiniPlayer();
  const [present, setPresent] = useState(shows);
  const kept = useRef<PlayingMedia | null>(media);
  const incognito = useTabs((s) => s.incognito);
  if (media) kept.current = media;
  else if (kept.current && kept.current.isPrivate !== incognito) kept.current = null;
  const otherSide = !media && kept.current === null;
  const hasMedia = useRef(media !== null);
  hasMedia.current = media !== null;
  if ((shows || media !== null) && !present) setPresent(true);
  useEffect(() => {
    if (otherSide) setPresent(false);
  }, [otherSide]);
  useEffect(() => labTrace(`MEDIALAB mini ${shows ? "in" : "out"} present=${present} media=${hasMedia.current}`), [shows]);
  useEffect(() => labTrace(`MEDIALAB mini present=${present}`), [present]);
  const surface = useBrowse((s) => s.surface);
  const pageBar = usePageBarShown();
  const pageBarDark = usePageBarDark();
  const material = useDesign() === "material";
  const barDark = !material && surface === "browsing" ? pageBarDark : null;
  const fold = useMiniPlayerBeside((s) => s.fold);
  const pillWidth = useMiniPlayerBeside((s) => s.pillWidth);
  const besideReady = surface === "browsing" && fold !== null && pillWidth > 0;
  const beside = besideReady && pageBar === "pill";
  useEffect(() => {
    setMiniPlayerRoom(shows && !beside ? MINI_PLAYER.height + MINI_PLAYER.gap : 0);
    if (shows && media) noteMiniPlayerShown(media);
  }, [shows, beside, media?.pageId, media?.startedAt]);
  useEffect(() => noteMiniPlayerBeside(beside && shows && present), [beside, shows, present]);
  useEffect(() => () => {
    setMiniPlayerRoom(0);
    noteMiniPlayerBeside(false);
  }, []);
  const resting = useSharedValue(0);
  const progress = besideReady && fold ? fold : resting;
  const settled = (shown: boolean) => {
    labTrace(`MEDIALAB mini ${shown ? "in" : "out"} finished`);
    if (!shown && !hasMedia.current) setPresent(false);
  };
  const insets = useSafeAreaInsets();
  const { width, fontScale } = useWindowDimensions();
  const { span } = useBottomBarLayout(width, chromeLayout.barSideInset);
  const plateWidth = Math.min(width - span.left - span.right, MINI_PLAYER.maxWidth);
  const drop = miniPlayerBottom(insets.bottom) - miniPlayerBesideBottom(insets.bottom);
  const fullStyle = useAnimatedStyle(() => ({ opacity: 1 - progress.value, transform: [{ translateY: drop * progress.value }, { scale: 1 - 0.12 * progress.value }] }), [drop, progress]);
  const besideStyle = useAnimatedStyle(() => ({ opacity: progress.value, transform: [{ translateY: -drop * (1 - progress.value) }, { scale: 0.85 + 0.15 * progress.value }] }), [drop, progress]);
  const showing = kept.current;
  if (!present || !showing) return null;
  const frost = surface === "browsing" ? PAGE_FROST : surface === "start" ? START_FROST : SURFACES_FROST;
  const fullTouchable = shows && !beside;
  return (
    <>
      <Animated.View testID="miniPlayerPlace" pointerEvents="box-none" style={[styles.place, { left: span.left, right: span.right, bottom: miniPlayerBottom(insets.bottom) }, fullStyle]}>
        <View testID="miniPlayer" collapsable={false} pointerEvents={fullTouchable ? "box-none" : "none"} accessibilityElementsHidden={!fullTouchable} importantForAccessibility={fullTouchable ? "auto" : "no-hide-descendants"} style={styles.motion}>
          <GlassSource name={frost}>
            <MiniPlayerCard media={showing} barDark={barDark} skipSeconds={skipSeconds} plateWidth={plateWidth} fontScale={fontScale} shows={shows} onSettled={settled} />
          </GlassSource>
        </View>
      </Animated.View>
      {besideReady ? (
        <Animated.View testID="miniPlayerBesidePlace" collapsable={false} pointerEvents={shows && beside ? "box-none" : "none"} accessibilityElementsHidden={!(shows && beside)} importantForAccessibility={shows && beside ? "auto" : "no-hide-descendants"} style={[styles.besidePlace, { left: miniPlayerBesideLeft(width, pillWidth), bottom: miniPlayerBesideBottom(insets.bottom) }, besideStyle]}>
          <GlassSource name={frost}>
            <MiniPlayerBeside media={showing} barDark={barDark} shows={shows} />
          </GlassSource>
        </Animated.View>
      ) : null}
    </>
  );
}

function skipWords(control: SkipControl) {
  const seconds = control.kind === "seconds" ? Math.abs(control.seconds) : 0;
  const backwards = control.kind === "seconds" ? control.seconds < 0 : control.command === "previous";
  const label = control.kind === "track" ? (backwards ? MINI_PLAYER_WORDS.previous : MINI_PLAYER_WORDS.next) : backwards ? MINI_PLAYER_WORDS.back(seconds) : MINI_PLAYER_WORDS.forward(seconds);
  const glyph = control.kind === "track" ? (backwards ? "backward.fill" : "forward.fill") : `${backwards ? "gobackward" : "goforward"}.${seconds}`;
  return { label, glyph, backwards };
}

function MiniPlayerCard({ media, barDark, skipSeconds, plateWidth, fontScale, shows, onSettled }: { media: PlayingMedia; barDark: boolean | null; skipSeconds: number; plateWidth: number; fontScale: number; shows: boolean; onSettled: (shown: boolean) => void }) {
  const theme = useTheme();
  const dark = miniPlayerDark(media.isPrivate, barDark, theme.dark);
  const tab = useTabs((s) => liveTab(s, media.pageId));
  const host = tab ? display(tab.url).host : "";
  const lines = miniPlayerLines(media, tab?.title ?? "", host);
  const { back, forward } = skipControls(media, skipSeconds);
  const floats = media.hasVideo && media.canPictureInPicture;
  const fit = controlsThatFit(plateWidth, fontScale, { back: back !== null, forward: forward !== null, pictureInPicture: floats });
  const hidden = [back && !fit.back ? back : null, forward && !fit.forward ? forward : null].filter((control): control is SkipControl => control !== null);
  const spokenExtras = [
    ...hidden.map((control) => ({ name: skipWords(control).backwards ? "skipBack" : "skipForward", label: skipWords(control).label, run: () => skipMedia(media, control) })),
    ...(floats && !fit.pictureInPicture ? [{ name: "pictureInPicture", label: media.inPictureInPicture ? MINI_PLAYER_WORDS.leavePictureInPicture : MINI_PLAYER_WORDS.pictureInPicture, run: () => floatMedia(media) }] : []),
  ];
  const playing = media.state === "playing";
  return (
    <ChromeGlass testID="miniPlayerPlate" shape="capsule" cornerRadius={MINI_PLAYER.radius} incognito={media.isPrivate} dark={dark} barShadow={chromeLayout.barCastsShadow} shown={shows} shownMs={shows ? MINI_PLAYER.inMs : MINI_PLAYER.outMs} fadesWithReduceMotion carriesContent tellsTone={false} shownTravel={MINI_PLAYER.travel} onShownEnd={(event) => onSettled(event.nativeEvent.shown)} style={styles.plate}>
      <PlateInk>
      {(plate) => {
      const ink = miniPlayerInk(plate.dark);
      return (
      <View testID="miniPlayerContent" style={styles.content}>
        <PressInPlace grow scales={false} label={MINI_PLAYER_WORDS.open(lines.title)} hint={MINI_PLAYER_WORDS.openHint} actions={spokenExtras.length ? spokenExtras : undefined} onPress={() => openMiniPlayerTab(media)} style={styles.lead}>
          <Artwork media={media} faviconUrl={tab?.faviconUrl ?? null} pageUrl={tab?.url ?? null} fill={ink.edge} />
          <View style={styles.lines}>
            <Text testID="miniPlayerTitle" numberOfLines={1} maxFontSizeMultiplier={MINI_PLAYER.textScale} style={[font.subheadline, styles.title, { color: ink.foreground }]}>
              {lines.title}
            </Text>
            {lines.detail ? (
              <Text testID="miniPlayerDetail" numberOfLines={1} maxFontSizeMultiplier={MINI_PLAYER.textScale} style={[font.footnote, { color: ink.secondary }]}>
                {lines.detail}
              </Text>
            ) : null}
          </View>
        </PressInPlace>
        {back && fit.back ? <SkipButton media={media} control={back} color={ink.foreground} /> : null}
        <ControlButton testID="miniPlayerPlayPause" label={playing ? MINI_PLAYER_WORDS.pause : MINI_PLAYER_WORDS.play} glyph={playing ? "pause.fill" : "play.fill"} color={ink.foreground} onPress={() => toggleMediaPlayback(media)} />
        {forward && fit.forward ? <SkipButton media={media} control={forward} color={ink.foreground} /> : null}
        {floats && fit.pictureInPicture ? (
          <ControlButton testID="miniPlayerPictureInPicture" label={media.inPictureInPicture ? MINI_PLAYER_WORDS.leavePictureInPicture : MINI_PLAYER_WORDS.pictureInPicture} glyph={media.inPictureInPicture ? "pip.exit" : "pip.enter"} color={ink.foreground} onPress={() => floatMedia(media)} />
        ) : null}
        <ControlButton testID="miniPlayerClose" label={MINI_PLAYER_WORDS.close} glyph="xmark" color={ink.secondary} onPress={() => closeMiniPlayer(media)} />
      </View>
      );
      }}
      </PlateInk>
    </ChromeGlass>
  );
}

function MiniPlayerBeside({ media, barDark, shows }: { media: PlayingMedia; barDark: boolean | null; shows: boolean }) {
  const theme = useTheme();
  const dark = miniPlayerDark(media.isPrivate, barDark, theme.dark);
  const tab = useTabs((s) => liveTab(s, media.pageId));
  const lines = miniPlayerLines(media, tab?.title ?? "", tab ? display(tab.url).host : "");
  const playing = media.state === "playing";
  return (
    <ChromeGlass testID="miniPlayerBeside" shape="capsule" cornerRadius={MINI_PLAYER_BESIDE.height / 2} incognito={media.isPrivate} dark={dark} barShadow={chromeLayout.barCastsShadow} shown={shows} shownMs={shows ? MINI_PLAYER.inMs : MINI_PLAYER.outMs} fadesWithReduceMotion carriesContent tellsTone={false} style={styles.beside}>
      <PlateInk>
      {(plate) => {
      const ink = miniPlayerInk(plate.dark);
      return (
      <View style={styles.besideRow}>
      <PressInPlace scales={false} label={MINI_PLAYER_WORDS.open(lines.title)} hint={MINI_PLAYER_WORDS.openHint} onPress={() => openMiniPlayerTab(media)} style={styles.besideLead}>
        <Artwork media={media} faviconUrl={tab?.faviconUrl ?? null} pageUrl={tab?.url ?? null} fill={ink.edge} size={MINI_PLAYER_BESIDE.art} corners={BESIDE_ART_CORNERS} />
      </PressInPlace>
      <ControlButton testID="miniPlayerBesidePlayPause" label={playing ? MINI_PLAYER_WORDS.pause : MINI_PLAYER_WORDS.play} glyph={playing ? "pause.fill" : "play.fill"} color={ink.foreground} glyphSize={MINI_PLAYER_BESIDE.glyph} compact onPress={() => toggleMediaPlayback(media)} />
      </View>
      );
      }}
      </PlateInk>
    </ChromeGlass>
  );
}

const CARD_ART_CORNERS = concentricArtCorners(MINI_PLAYER.radius, MINI_PLAYER.inset, MINI_PLAYER.artRadius);

const BESIDE_ART_CORNERS = concentricArtCorners(MINI_PLAYER_BESIDE.height / 2, (MINI_PLAYER_BESIDE.height - MINI_PLAYER_BESIDE.art) / 2, MINI_PLAYER_BESIDE.artRadius);

function Artwork({ media, faviconUrl, pageUrl, fill, size = MINI_PLAYER.art, corners = CARD_ART_CORNERS }: { media: PlayingMedia; faviconUrl: string | null; pageUrl: string | null; fill: string; size?: number; corners?: ReturnType<typeof concentricArtCorners> }) {
  const [failed, setFailed] = useState<string | null>(null);
  const art = !media.isPrivate && media.artworkUrl && failed !== media.artworkUrl ? media.artworkUrl : null;
  return (
    <View testID="miniPlayerArt" style={[styles.art, corners, { width: size, height: size, backgroundColor: fill }]}>
      {art ? <Image testID="miniPlayerArtwork" source={{ uri: art }} resizeMode="cover" style={{ width: size, height: size }} onError={() => setFailed(art)} accessibilityIgnoresInvertColors /> : <Favicon iconUrl={faviconUrl} pageUrl={pageUrl} size={Math.round(size * 0.55)} />}
    </View>
  );
}

function SkipButton({ media, control, color }: { media: PlayingMedia; control: SkipControl; color: string }) {
  const { label, glyph, backwards } = skipWords(control);
  return <ControlButton testID={backwards ? "miniPlayerBack" : "miniPlayerForward"} label={label} glyph={glyph} color={color} onPress={() => skipMedia(media, control)} />;
}

function ControlButton({ testID, label, glyph, color, glyphSize, compact = false, onPress }: { testID: string; label: string; glyph: string; color: string; glyphSize?: number; compact?: boolean; onPress: () => void }) {
  const look = miniPlayerGlyph(glyph);
  const material = systemGlyphsAvailable() ? null : materialMiniPlayerGlyph(glyph);
  return (
    <PressInPlace scales={false} label={label} onPress={onPress} style={compact ? styles.besideButton : styles.button}>
      <View testID={testID} style={styles.glyph}>
        {material ? (
          <MaterialArtwork symbol={material} size={Math.round(((glyphSize ?? MINI_PLAYER_GLYPH.size) * 4) / 3)} color={color} />
        ) : (
          <NativeGlyph systemName={glyph} pointSize={glyphSize ?? look.pointSize} weight={glyphSize ? MINI_PLAYER_GLYPH.weight : look.weight} color={color} style={styles.glyph} />
        )}
      </View>
    </PressInPlace>
  );
}

const styles = StyleSheet.create({
  place: { position: "absolute", height: MINI_PLAYER.height, alignItems: "center" },
  motion: { width: "100%", maxWidth: MINI_PLAYER.maxWidth, height: MINI_PLAYER.height },
  plate: { flex: 1, flexDirection: "row", alignItems: "center", paddingLeft: MINI_PLAYER.inset, paddingRight: 6 },
  content: { flex: 1, flexDirection: "row", alignItems: "center" },
  lead: { flex: 1, minWidth: 0, height: MINI_PLAYER.height, flexDirection: "row", alignItems: "center" },
  art: { overflow: "hidden", alignItems: "center", justifyContent: "center" },
  lines: { flex: 1, minWidth: 0, marginLeft: 10, marginRight: 4, justifyContent: "center" },
  title: { fontWeight: "600" },
  button: { width: MINI_PLAYER.button, height: MINI_PLAYER.height, alignItems: "center", justifyContent: "center" },
  glyph: { width: MINI_PLAYER_GLYPH.box, height: MINI_PLAYER_GLYPH.box, alignItems: "center", justifyContent: "center" },
  besidePlace: { position: "absolute", width: MINI_PLAYER_BESIDE.width, height: MINI_PLAYER_BESIDE.height },
  beside: { flex: 1, flexDirection: "row", alignItems: "center", paddingLeft: (MINI_PLAYER_BESIDE.height - MINI_PLAYER_BESIDE.art) / 2, paddingRight: 2 },
  besideRow: { flex: 1, flexDirection: "row", alignItems: "center" },
  besideLead: { height: MINI_PLAYER_BESIDE.height, justifyContent: "center", paddingRight: 4 },
  besideButton: { width: MINI_PLAYER_BESIDE.button, height: MINI_PLAYER_BESIDE.height, alignItems: "center", justifyContent: "center" },
});
