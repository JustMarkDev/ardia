import type { Ref } from "react";
import { Pressable, StyleSheet, Text, TextInput, View, type GestureResponderEvent, type PressableProps, type StyleProp, type ViewInstance, type ViewStyle } from "react-native";
import Animated, { useAnimatedProps, useAnimatedStyle } from "react-native-reanimated";
import { destination, destinationAddresses, destinationStandsIn } from "../../state/browse/destination";
import { pageBarPreviewShown } from "../../state/browse/deckPull";
import { usePageBusy } from "../../state/page/hooks";
import { Favicon, floatingBarLayout, screenReaderActions, Symbol, usePressStyle, useSurfaceInk } from "../ui";
import { privateMark } from "../ui/IncognitoSpecs";
import { spokenAddress, type BarAddress } from "./FloatingBar";
import { NotSecureLock } from "./NotSecureLock";

type Props = {
  address: BarAddress | null;
  testIDPrefix: string;
  style: StyleProp<ViewStyle>;
  onPress: () => void;
  onLongPress?: (event?: GestureResponderEvent) => void;
  onPressIn?: () => void;
  actions?: { name: string; label: string; run: () => void }[];
  hasMenu?: boolean;
  pressRef?: Ref<ViewInstance>;
  centered?: boolean;
};

export type SpokenValue = Partial<{ accessibilityValue: { text: string } }>;

type PressStyle = ReturnType<typeof usePressStyle>;

function PressableWithPressStyle({ pressStyle, style: _animatedStyle, ...rest }: Omit<PressableProps, "style"> & { style?: unknown; pressStyle: PressStyle; ref?: Ref<ViewInstance> }) {
  return <Pressable {...rest} style={pressStyle} />;
}

const AnimatedPressable = Animated.createAnimatedComponent(PressableWithPressStyle);

export function AddressFace({ address, testIDPrefix, style, onPress, onLongPress, onPressIn, actions, hasMenu = false, pressRef, spoken, centered = false }: Props & { spoken?: SpokenValue }) {
  const ink = useSurfaceInk().chrome;
  const pressStyle = usePressStyle("text", { style, scales: false });
  const busy = usePageBusy(address?.tabId ?? null);
  const exposed = actions && actions.length > 0 ? screenReaderActions([{ name: "activate", run: onPress }, ...actions]) : {};
  const hint = hasMenu ? "Opens search with this page’s address. Touch and hold for link options." : "Opens search with this page’s address.";
  const glyphs = <AddressGlyphs address={address} ink={ink} testIDPrefix={testIDPrefix} centered={centered} />;
  if (spoken)
    return (
      <AnimatedPressable ref={pressRef as never} accessibilityRole="button" accessibilityLabel="Address" accessibilityValue={{ text: spokenAddress(address) }} accessibilityState={{ busy }} accessibilityHint={hint} {...exposed} onPress={onPress} onLongPress={onLongPress} onPressIn={onPressIn} animatedProps={spoken} style={pressStyle as never} pressStyle={pressStyle}>
        {glyphs}
      </AnimatedPressable>
    );
  return (
    <Pressable ref={pressRef} accessibilityRole="button" accessibilityLabel="Address" accessibilityValue={{ text: spokenAddress(address) }} accessibilityState={{ busy }} accessibilityHint={hint} {...exposed} onPress={onPress} onLongPress={onLongPress} onPressIn={onPressIn} style={pressStyle}>
      {glyphs}
    </Pressable>
  );
}

type AddressInk = { secondary: string; notSecure: string; foreground: string };

function SearchGlyph({ ink, testIDPrefix }: { ink: AddressInk; testIDPrefix: string }) {
  return (
    <View testID={`${testIDPrefix}SearchGlyph`} pointerEvents="none" importantForAccessibility="no-hide-descendants" accessibilityElementsHidden style={styles.searchGlyph}>
      <Symbol name="magnifyingglass" size={floatingBarLayout.searchSymbol} weight="medium" color={ink.foreground} />
    </View>
  );
}

function AddressGlyphs({ address, ink, testIDPrefix, centered = false }: { address: BarAddress | null; ink: AddressInk; testIDPrefix: string; centered?: boolean }) {
  return (
    <>
      {centered ? <SearchGlyph ink={ink} testIDPrefix={testIDPrefix} /> : null}
      {address?.isPrivate ? <Symbol name={privateMark} size={floatingBarLayout.privateSymbol} color={ink.secondary} /> : null}
      {address?.insecure ? (
        <NotSecureLock testID={`${testIDPrefix}NotSecure`} size={floatingBarLayout.siteIcon} color={ink.notSecure} />
      ) : address?.isPrivate || centered ? null : address?.pageUrl ? (
        <Favicon iconUrl={address.iconUrl} pageUrl={address.pageUrl} size={floatingBarLayout.siteIcon} />
      ) : null}
      <Text testID={`${testIDPrefix}Host`} maxFontSizeMultiplier={floatingBarLayout.maxTextScale} numberOfLines={1} ellipsizeMode="middle" style={[styles.host, { color: ink.foreground }]}>
        {address?.host ?? ""}
      </Text>
    </>
  );
}

export function AddressLeaf({ address, testIDPrefix, style, centered = false }: { address: Props["address"]; testIDPrefix: string; style?: Props["style"]; centered?: boolean }) {
  const ink = useSurfaceInk().chrome;
  return (
    <View style={[styles.leaf, style]} pointerEvents="none">
      <AddressGlyphs address={address} ink={ink} testIDPrefix={testIDPrefix} centered={centered} />
    </View>
  );
}

const styles = StyleSheet.create({
  leaf: { flexDirection: "row", alignItems: "center" },
  fallbackLeaf: { gap: 0 },
  leafStack: { flex: 1, flexDirection: "row" },
  glyphSlot: { overflow: "hidden" },
  hostField: { padding: 0, margin: 0 },
  host: { flexShrink: 1, fontSize: floatingBarLayout.hostText },
  searchGlyph: { position: "absolute", left: 0, top: 0, bottom: 0, width: floatingBarLayout.control, alignItems: "center", justifyContent: "center" },
});

const AnimatedHost = Animated.createAnimatedComponent(TextInput);

export function DestinationFallbackLeaf({ shownId, leafId, style, centered = false }: { shownId: string; leafId: string | null; style?: Props["style"]; centered?: boolean }) {
  const ink = useSurfaceInk().chrome;
  const shows = useAnimatedStyle(() => {
    const lifted = destination.id.value;
    const previewShown = pageBarPreviewShown.value;
    return { opacity: destinationStandsIn(lifted, shownId, previewShown) && lifted !== leafId ? 1 : 0 };
  }, [shownId, leafId]);
  const privateGlyph = useAnimatedStyle(() => ({ opacity: destinationAddresses.value[destination.id.value]?.isPrivate ? 1 : 0 }));
  const privateGlyphBox = useAnimatedStyle(() => {
    const isPrivate = destinationAddresses.value[destination.id.value]?.isPrivate === true;
    return {
      width: isPrivate ? floatingBarLayout.privateSymbol : 0,
      marginRight: isPrivate ? floatingBarLayout.addressSpacing : 0,
    };
  });
  const insecureGlyph = useAnimatedStyle(() => ({ opacity: destinationAddresses.value[destination.id.value]?.insecure ? 1 : 0 }));
  const insecureGlyphBox = useAnimatedStyle(() => {
    const insecure = destinationAddresses.value[destination.id.value]?.insecure === true;
    return {
      width: insecure ? floatingBarLayout.siteIcon : 0,
      marginRight: insecure ? floatingBarLayout.addressSpacing : 0,
    };
  });
  const host = useAnimatedProps(() => {
    const lifted = destination.id.value;
    const table = destinationAddresses.value;
    return { text: table[lifted]?.host ?? "" } as Record<string, string>;
  });
  return (
    <Animated.View testID="floatingBarDestinationLeaf" collapsable={false} pointerEvents="none" importantForAccessibility="no-hide-descendants" accessibilityElementsHidden style={[StyleSheet.absoluteFill, styles.leafStack, shows]}>
      <View style={[styles.leaf, style, styles.fallbackLeaf]} pointerEvents="none">
        {centered ? <SearchGlyph ink={ink} testIDPrefix="floatingBarDestination" /> : null}
        <Animated.View testID="floatingBarDestinationPrivateSlot" style={[styles.glyphSlot, privateGlyphBox, privateGlyph]}>
          <Symbol name={privateMark} size={floatingBarLayout.privateSymbol} color={ink.secondary} />
        </Animated.View>
        <Animated.View testID="floatingBarDestinationNotSecureSlot" style={[styles.glyphSlot, insecureGlyphBox, insecureGlyph]}>
          <NotSecureLock testID="floatingBarDestinationNotSecure" size={floatingBarLayout.siteIcon} color={ink.notSecure} />
        </Animated.View>
        <AnimatedHost testID="floatingBarDestinationHost" editable={false} caretHidden underlineColorAndroid="transparent" maxFontSizeMultiplier={floatingBarLayout.maxTextScale} animatedProps={host} style={[styles.host, styles.hostField, { color: ink.foreground }]} />
      </View>
    </Animated.View>
  );
}
