import { useRef } from "react";
import { Platform, StyleSheet, Text, useWindowDimensions, View, type GestureResponderEvent, type LayoutChangeEvent } from "react-native";
import { nativeSymbolsAvailable } from "@ardia/phone-native";
import { haptics } from "../../state/app/haptics";
import { LIBRARY_NAMES, LIBRARY_SECTIONS, LIBRARY_SYMBOLS, showLibrarySection, useLibrary, type LibrarySection } from "../../state/library/store";
import { font, Symbol, useTheme, type SymbolName } from "../ui";
import { NativeGlyph } from "../ui/Symbol";
import { screenReaderActions } from "../ui/screenReaderActions";
import { libraryLayout as L, librarySegmentAt, librarySwitcherFaceHeight, librarySwitcherInset, librarySwitcherShowsName, type LibrarySwitcherChrome, type LibrarySwitcherFrame } from "./listSheetTokens";

export const LIBRARY_SECTION_SYMBOLS: Record<LibrarySection, SymbolName> = { history: "clockArrow", bookmarks: "star", downloads: "arrowDownCircle" };

export type { LibrarySwitcherChrome };

const DRAG_SLOP = 6;

function pick(next: LibrarySection | undefined) {
  if (!next || next === useLibrary.getState().section) return;
  haptics.selection();
  showLibrarySection(next);
}

function SectionGlyph({ section, color }: { section: LibrarySection; color: string }) {
  if (Platform.OS === "ios" && nativeSymbolsAvailable()) return <NativeGlyph systemName={LIBRARY_SYMBOLS[section]} pointSize={L.sectionGlyph} weight="regular" color={color} style={styles.glyph} />;
  return <Symbol name={LIBRARY_SECTION_SYMBOLS[section]} size={L.sectionGlyph} color={color} />;
}

export function LibrarySwitcher({ section, budget, chrome }: { section: LibrarySection; budget: number; chrome: LibrarySwitcherChrome }) {
  const theme = useTheme();
  const { fontScale } = useWindowDimensions();
  const frames = useRef<(LibrarySwitcherFrame | undefined)[]>([]);
  const start = useRef(0);
  const dragged = useRef(false);
  const showsName = librarySwitcherShowsName(LIBRARY_NAMES[section], fontScale, LIBRARY_SECTIONS.length, budget, chrome);
  const shape = chrome === "drawn" ? drawnShape : toolbarShape;
  const at = (event: GestureResponderEvent) => LIBRARY_SECTIONS[librarySegmentAt(event.nativeEvent.locationX, frames.current)];
  const measured = (index: number) => (event: LayoutChangeEvent) => {
    const { x, width } = event.nativeEvent.layout;
    frames.current[index] = { x, width };
  };
  const selectedFill = chrome === "drawn" ? theme.groupFill : theme.fieldFill;
  return (
    <View
      testID="librarySwitcher"
      accessibilityRole="tablist"
      style={[styles.switcher, shape.track, chrome === "drawn" ? [styles.drawn, { backgroundColor: theme.fieldFill }] : null]}
      onStartShouldSetResponder={() => true}
      onResponderTerminationRequest={() => !dragged.current}
      onResponderGrant={(event) => {
        start.current = event.nativeEvent.locationX;
        dragged.current = false;
      }}
      onResponderMove={(event) => {
        if (!dragged.current && Math.abs(event.nativeEvent.locationX - start.current) < DRAG_SLOP) return;
        dragged.current = true;
      }}
      onResponderRelease={(event) => {
        pick(at(event));
        dragged.current = false;
      }}
    >
      {LIBRARY_SECTIONS.map((item, index) => {
        const selected = item === section;
        const ink = selected ? theme.label : theme.secondaryLabel;
        return (
          <View
            key={item}
            testID={`librarySection:${item}`}
            accessible
            accessibilityRole="tab"
            accessibilityLabel={LIBRARY_NAMES[item]}
            accessibilityState={{ selected }}
            {...screenReaderActions([{ name: "activate", run: () => pick(item) }])}
            pointerEvents="none"
            onLayout={measured(index)}
            style={[styles.slot, shape.slot]}
          >
            <View testID={`librarySectionFace:${item}`} style={[styles.face, shape.face, selected ? { backgroundColor: selectedFill } : null, selected && showsName ? styles.named : null]}>
              <SectionGlyph section={item} color={ink} />
              {selected && showsName ? (
                <Text testID="librarySectionName" numberOfLines={1} maxFontSizeMultiplier={L.switcherNameScaleCap} style={[font.body, styles.name, { color: ink }]}>
                  {LIBRARY_NAMES[item]}
                </Text>
              ) : null}
            </View>
          </View>
        );
      })}
    </View>
  );
}

function switcherShape(chrome: LibrarySwitcherChrome) {
  const inset = librarySwitcherInset(chrome);
  const face = librarySwitcherFaceHeight(chrome);
  return StyleSheet.create({
    track: { padding: inset, borderRadius: L.switcherHeight / 2 },
    slot: { minWidth: L.switcherTarget, height: face },
    face: { minWidth: face, height: face, borderRadius: face / 2 },
  });
}

const toolbarShape = switcherShape("toolbar");
const drawnShape = switcherShape("drawn");

const styles = StyleSheet.create({
  switcher: { flexDirection: "row", alignItems: "center", alignSelf: "center" },
  drawn: { marginTop: L.switcherInset * 2 },
  slot: { alignItems: "center", justifyContent: "center" },
  face: { flexDirection: "row", alignItems: "center", justifyContent: "center" },
  named: { paddingHorizontal: L.switcherNamePadding, gap: L.switcherNameGap },
  name: { fontWeight: "600" },
  glyph: { width: L.sectionGlyph, height: L.sectionGlyph },
});
