import { AppState, PlatformColor } from "react-native";
import { Button, ContentUnavailableView, Form, NavigationLink, Section, Text, Toggle } from "@expo/ui/swift-ui";
import { frame, navigationBarTitleDisplayMode, navigationTitle, tint } from "@expo/ui/swift-ui/modifiers";
import { neverSavedLine, passwordsCopy, passwordsReadyLine, passwordsView } from "../../lib/passwords";
import { settingsRouteKey } from "../../state/settings/nav";
import { clearNeverSavedSites, refreshPasswords, setPasswordsFill, setPasswordsOfferToSave, usePasswords } from "../../state/settings/passwords";
import { useSyncEnabled } from "../../state/sync/hooks";
import { syncOffered } from "../../state/sync/offer";
import { contentMargins, modifierList, neverBounces, settingsChrome, settingsLayout, settingsSwitchStyle } from "../ui";
import { ExpoRowText } from "./ExpoRowLabel";
import { useWhenOpened } from "./settingsOpened";

const COPY = passwordsCopy("ios");
const FILL = Number.MAX_SAFE_INTEGER;

export function ExpoPasswordsPage() {
  const state = usePasswords((s) => s.state);
  const syncEnabled = useSyncEnabled();
  const syncAvailable = syncOffered();
  const view = passwordsView(state, syncEnabled, syncAvailable);
  useWhenOpened(() => {
    void refreshPasswords();
    const returns = AppState.addEventListener("change", (next) => {
      if (next === "active") void refreshPasswords();
    });
    return () => returns.remove();
  }, []);
  const page = [navigationTitle(COPY.title), navigationBarTitleDisplayMode("inline"), tint(PlatformColor("systemBlue"))];
  if (view === "unread" || view === "unsupported" || (view === "syncOff" && !syncAvailable)) {
    return (
      <ContentUnavailableView
        title={view === "syncOff" ? COPY.syncOffTitle : COPY.unsupportedTitle}
        systemImage="key.fill"
        description={view === "syncOff" ? COPY.syncUnavailableDetail : view === "unread" ? COPY.unreadDetail : COPY.unsupportedDetail}
        modifiers={modifierList(...page, frame({ maxWidth: FILL, maxHeight: FILL }), settingsChrome(), neverBounces())}
      />
    );
  }
  return (
    <Form modifiers={modifierList(...page, settingsChrome(), neverBounces(), contentMargins({ edges: "top", length: settingsLayout.expoListTop }))}>
      {view === "ready" && state ? (
        <>
          <Section footer={<Text>{COPY.fillFooter}</Text>}>
            <Toggle isOn={state.providerEnabled} onIsOnChange={(on) => void setPasswordsFill(on)} modifiers={modifierList(settingsSwitchStyle())}>
              <ExpoRowText title={COPY.autofill} description={passwordsReadyLine(state)} />
            </Toggle>
          </Section>
          {state.providerEnabled ? (
            <Section footer={<Text>{[COPY.offerToSaveFooter, neverSavedLine(state.neverSaved)].filter(Boolean).join(" ")}</Text>}>
              <Toggle isOn={state.offersToSave === true} onIsOnChange={(on) => void setPasswordsOfferToSave(on)} modifiers={modifierList(settingsSwitchStyle())}>
                <ExpoRowText title={COPY.offerToSave} />
              </Toggle>
              {state.neverSaved ? <Button label={COPY.clearNeverSaved} onPress={() => void clearNeverSavedSites()} /> : null}
            </Section>
          ) : null}
        </>
      ) : (
        <Section title={COPY.syncOffTitle} footer={<Text>{COPY.syncOffDetail}</Text>}>
          <NavigationLink value={settingsRouteKey({ page: "sync" })}>
            <ExpoRowText title={COPY.setUpSync} />
          </NavigationLink>
        </Section>
      )}
    </Form>
  );
}
