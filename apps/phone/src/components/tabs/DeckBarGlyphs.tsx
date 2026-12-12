import { StyleSheet, Text, View } from "react-native";
import { IncognitoEyes } from "../ui/IncognitoEyes";
import { BarPlusGlyph, deckChromeLayout, startLayout, SystemGlyph, useSurfaceInk } from "../ui";
import { CIRCLE_SYSTEM_GLYPH } from "./ChromeButtons";

export function IncognitoGlyph({ incognito }: { incognito: boolean }) {
  return <IncognitoEyes incognito={incognito} size={deckChromeLayout.incognitoEyes} color={useSurfaceInk().roles.label} />;
}

export function SpacesGlyph() {
  return <SystemGlyph systemName="laptopcomputer" pointSize={CIRCLE_SYSTEM_GLYPH} weight="medium" name="laptop" size={startLayout.circleGlyph} color={useSurfaceInk().roles.label} />;
}

export function DeckLeadingGlyph({ spaces, incognito }: { spaces: boolean; incognito: boolean }) {
  return spaces ? <SpacesGlyph /> : <IncognitoGlyph incognito={incognito} />;
}

export function SearchTabsGlyphs() {
  const { roles } = useSurfaceInk();
  return (
    <View style={styles.search}>
      <View style={styles.glyph}>
        <SystemGlyph systemName="magnifyingglass" pointSize={14} weight="medium" fitted name="magnifyingglass" size={deckChromeLayout.searchGlyph} color={roles.secondaryLabel} />
      </View>
      <Text numberOfLines={1} maxFontSizeMultiplier={deckChromeLayout.searchMaxTextScale} style={[styles.words, { color: roles.tertiaryLabel }]}>
        Search Tabs
      </Text>
    </View>
  );
}

export function SearchTabsGlyph() {
  return <SystemGlyph systemName="magnifyingglass" pointSize={18} weight="medium" fitted name="magnifyingglass" size={deckChromeLayout.searchGlyph} color={useSurfaceInk().roles.label} />;
}

export function PlusGlyph() {
  return <BarPlusGlyph color={useSurfaceInk().roles.label} />;
}

const styles = StyleSheet.create({
  search: { flex: 1, alignSelf: "stretch", flexDirection: "row", alignItems: "center", gap: deckChromeLayout.searchSpacing, paddingLeft: deckChromeLayout.searchLead, paddingRight: deckChromeLayout.searchTrail },
  glyph: { width: deckChromeLayout.searchGlyph, height: deckChromeLayout.searchGlyph, alignItems: "center", justifyContent: "center" },
  words: { flex: 1, fontSize: deckChromeLayout.searchText },
});
