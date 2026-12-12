import { useEffect, useState } from "react";
import { AppState, Platform } from "react-native";
import { neverSavedLine, passwordsCopy, passwordsLeftCopy, passwordsReadyLine, passwordsView } from "../../lib/passwords";
import { popSettings, pushSettings } from "../../state/settings/nav";
import { clearNeverSavedSites, refreshPasswords, removePasswordsFromPhone, setPasswordsFill, setPasswordsOfferToSave, usePasswords } from "../../state/settings/passwords";
import { useSyncEnabled } from "../../state/sync/hooks";
import { syncOffered } from "../../state/sync/offer";
import { ButtonRow, EmptyState, Group, NavRow, SettingsPage, ToggleRow } from "./SettingsKit";

export function PasswordsPage() {
  const state = usePasswords((s) => s.state);
  const syncEnabled = useSyncEnabled();
  const syncAvailable = syncOffered();
  const platform = Platform.OS === "ios" ? "ios" : "android";
  const copy = passwordsCopy(platform);
  const left = passwordsLeftCopy(platform);
  const view = passwordsView(state, syncEnabled, syncAvailable);
  const [removing, setRemoving] = useState(false);
  const removePasswords = async () => {
    setRemoving(true);
    await removePasswordsFromPhone();
    setRemoving(false);
  };
  useEffect(() => {
    void refreshPasswords();
    const returns = AppState.addEventListener("change", (next) => {
      if (next === "active") void refreshPasswords();
    });
    return () => returns.remove();
  }, []);
  return (
    <SettingsPage title={copy.title} onBack={popSettings}>
      {view === "ready" && state ? (
        <>
          <Group footer={copy.fillFooter}>
            <ToggleRow title={copy.autofill} value={state.providerEnabled} detail={passwordsReadyLine(state, platform)} onChange={(on) => void setPasswordsFill(on)} />
          </Group>
          {state.providerEnabled ? (
            <Group footer={[copy.offerToSaveFooter, neverSavedLine(state.neverSaved)].filter(Boolean).join(" ")}>
              <ToggleRow title={copy.offerToSave} value={state.offersToSave === true} onChange={(on) => void setPasswordsOfferToSave(on)} />
              {state.neverSaved ? <ButtonRow title={copy.clearNeverSaved} onPress={() => void clearNeverSavedSites()} /> : null}
            </Group>
          ) : null}
        </>
      ) : view === "syncOff" && syncAvailable ? (
        <Group header={copy.syncOffTitle} footer={copy.syncOffDetail}>
          <NavRow title={copy.setUpSync} onPress={() => pushSettings({ page: "sync" })} />
        </Group>
      ) : (
        <EmptyState
          title={view === "syncOff" ? copy.syncOffTitle : copy.unsupportedTitle}
          message={view === "syncOff" ? copy.syncUnavailableDetail : view === "unread" ? copy.unreadDetail : copy.unsupportedDetail}
          icon="lockFill"
        />
      )}
      {platform === "android" && state?.leftOnPhone ? (
        <Group header={left.title} footer={left.footer}>
          <ButtonRow title={left.action} destructive enabled={!removing} busy={removing} onPress={() => void removePasswords()} />
        </Group>
      ) : null}
    </SettingsPage>
  );
}
