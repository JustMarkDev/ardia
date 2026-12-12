import { StyleSheet, Text, useWindowDimensions, View } from "react-native";
import Animated, { FadeIn, ReduceMotion, FadeOut, LayoutAnimationConfig } from "react-native-reanimated";
import { destinationWords, dismissWords } from "../../lib/sharedWords";
import { pushSettings, requestCloseSettings, selectSettingsCategory, type SettingsCategory } from "../../state/settings/nav";
import { useSyncStatus } from "../../state/sync/hooks";
import { syncOffered } from "../../state/sync/offer";
import { syncRowSubtitle } from "../../state/sync/syncRules";
import { duration, font, settingsLayout, settingsTint, space, Symbol, useDesign, useTheme, useWarningInk, Press } from "../ui";
import { BarButton, Group, IconTile, NavRow, SettingsPage } from "./SettingsKit";
import { SettingsPaneList } from "./SettingsPanes";

export function SettingsRoot({ sidebar = false, selected = null }: { sidebar?: boolean; selected?: SettingsCategory | null }) {
  const stacks = useWindowDimensions().fontScale >= settingsLayout.accessibilityFontScale;
  const material = useDesign() === "material";
  const openCategory = (page: SettingsCategory) => sidebar ? selectSettingsCategory(page) : pushSettings({ page });
  return (
    <SettingsPage
      title={destinationWords.settings}
      mediumAppBar={material && !sidebar}
      onClose={material ? requestCloseSettings : undefined}
      trailing={material ? undefined : <BarButton title={dismissWords.done} plain emphasized onPress={requestCloseSettings} />}
    >
      {syncOffered() ? (
        <Group>
          {material ? <MaterialSyncRow selected={sidebar ? selected === "sync" : undefined} onPress={() => openCategory("sync")} /> : <SyncCard stacks={stacks} selected={sidebar ? selected === "sync" : undefined} onPress={() => openCategory("sync")} />}
        </Group>
      ) : null}
      <SettingsPaneList sidebar={sidebar} selected={selected} onSelect={openCategory} />
    </SettingsPage>
  );
}

function MaterialSyncRow({ selected, onPress }: { selected?: boolean; onPress: () => void }) {
  const line = syncRowSubtitle(useSyncStatus());
  return <NavRow title={destinationWords.sync} icon="macAndPhone" value={line.text} selected={selected} onPress={onPress} />;
}

function SyncCard({ stacks, selected, onPress }: { stacks: boolean; selected?: boolean; onPress: () => void }) {
  const theme = useTheme();
  const warningInk = useWarningInk();
  const status = useSyncStatus();
  const line = syncRowSubtitle(status);
  return (
    <Press kind="row"
      accessibilityRole="button"
      accessibilityLabel={destinationWords.sync}
      accessibilityValue={{ text: line.text }}
      accessibilityState={selected === undefined ? undefined : { selected }}
      onPress={onPress}
      style={[styles.syncCard, selected ? { backgroundColor: theme.fieldFill } : null]}
    >
      <View testID="syncCardContent" style={[styles.fill, stacks ? styles.syncStacked : styles.syncBeside]}>
        <IconTile icon="macAndPhone" tint={settingsTint.sync} side={stacks ? settingsLayout.syncTileLarge : settingsLayout.syncTile} />
        <View style={styles.syncText}>
          <Text style={[font.title3, styles.bold, { color: theme.label }]}>{destinationWords.sync}</Text>
          <LayoutAnimationConfig skipEntering>
            <Animated.Text
              key={line.text}
              testID="syncStatusLine"
              entering={FadeIn.duration(duration.crossfade).reduceMotion(ReduceMotion.Never)}
              exiting={FadeOut.duration(duration.crossfade).reduceMotion(ReduceMotion.Never)}
              style={[font.subheadline, { color: line.isWarning ? warningInk : theme.secondaryLabel }]}
              numberOfLines={stacks ? undefined : 2}
            >
              {line.text}
            </Animated.Text>
          </LayoutAnimationConfig>
        </View>
      </View>
      {selected === undefined ? <Symbol name="chevronRight" size={14} color={theme.tertiaryLabel} /> : null}
    </Press>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  bold: { fontWeight: "600" },
  syncCard: { flexDirection: "row", alignItems: "center", gap: space.m, paddingHorizontal: settingsLayout.rowInset, paddingVertical: space.m },
  syncText: { flexShrink: 1, gap: space.tight },
  syncBeside: { flexDirection: "row", alignItems: "center", gap: space.s + 2 },
  syncStacked: { flexDirection: "column", alignItems: "flex-start", gap: space.s },
});
