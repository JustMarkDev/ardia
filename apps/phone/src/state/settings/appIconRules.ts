import { create } from "zustand";
import { DEFAULT_APP_ICON, isAppIcon, isTintedAppIcon, offeredAppIcons, offeredTints, tintFollowUp, wantedDefaultIcon, type TintWish } from "../../lib/appIcons.ts";

export type AppIconNative = {
  choices(): Promise<string[]>;
  current(): Promise<string>;
  choose(id: string): Promise<string>;
};

export type AppIconState = { offered: string[]; tints: string[]; current: string; defaultIcon: string; themeChoices: number; loaded: boolean };

export type FollowingMemory = { read(): boolean; write(following: boolean): void };

export type AppIconEffects = { changed: (id: string) => void; failed: () => void; following?: FollowingMemory; waitsForTheme?: () => boolean };

function memoryFollowing(): FollowingMemory {
  let following = false;
  return { read: () => following, write: (next) => (following = next) };
}

const knownOr = (id: string, fallback: string) => (isAppIcon(id) ? id : fallback);

export function createAppIconStore(native: AppIconNative, effects: AppIconEffects) {
  const store = create<AppIconState>()(() => ({ offered: [], tints: [], current: DEFAULT_APP_ICON, defaultIcon: DEFAULT_APP_ICON, themeChoices: 0, loaded: false }));
  let changing = 0;
  let unsettled = 0;
  let settled = 0;
  let confirmed = DEFAULT_APP_ICON;
  let turn: Promise<void> = Promise.resolve();
  let wish: TintWish | null = null;
  const following = effects.following ?? memoryFollowing();
  const remember = (next: boolean) => {
    if (following.read() !== next) following.write(next);
  };

  async function load() {
    const seen = changing + settled;
    const quiet = unsettled === 0;
    const fresh = () => quiet && seen === changing + settled;
    try {
      const [choices, current] = await Promise.all([native.choices(), native.current()]);
      if (!fresh()) return;
      confirmed = knownOr(current, DEFAULT_APP_ICON);
      store.setState({ offered: offeredAppIcons(choices), tints: offeredTints(choices), current: confirmed, loaded: true });
    } catch {
      if (fresh()) store.setState({ loaded: true });
    }
    if (fresh()) followTheme();
  }

  async function apply(id: string, attempt: number, follows: boolean | null) {
    try {
      confirmed = knownOr(await native.choose(id), id);
      unsettled -= 1;
      settled += 1;
      if (follows !== null) remember(follows);
      if (attempt === changing) store.setState({ current: confirmed });
      effects.changed(confirmed);
    } catch {
      unsettled -= 1;
      settled += 1;
      effects.failed();
      if (attempt !== changing) return;
      store.setState({ current: confirmed });
      confirmed = knownOr(await native.current().catch(() => confirmed), confirmed);
      if (attempt === changing) store.setState({ current: confirmed });
    }
  }

  function send(id: string, follows: boolean | null = null): Promise<void> {
    changing += 1;
    unsettled += 1;
    const attempt = changing;
    store.setState({ current: id });
    turn = turn.then(() => apply(id, attempt, follows));
    return turn;
  }

  const defaultIcon = () => (wish ? wantedDefaultIcon(wish, store.getState().tints) : DEFAULT_APP_ICON);

  function choose(id: string): Promise<void> {
    const { current: before, offered, tints } = store.getState();
    const target = id === DEFAULT_APP_ICON ? defaultIcon() : id;
    if (target === before || !(offered.includes(target) || tints.includes(target))) return Promise.resolve();
    return send(target, id === DEFAULT_APP_ICON || isTintedAppIcon(target));
  }

  function followTheme(): Promise<void> {
    const wanted = defaultIcon();
    if (store.getState().defaultIcon !== wanted) store.setState({ defaultIcon: wanted });
    const { loaded, current } = store.getState();
    if (!wish || !loaded || effects.waitsForTheme?.()) return Promise.resolve();
    if (isTintedAppIcon(current)) remember(true);
    const next = tintFollowUp(current, wanted, following.read());
    return next === null ? Promise.resolve() : send(next);
  }

  let firstLoad: Promise<void> | null = null;

  function follow(next: TintWish): Promise<void> {
    wish = next;
    if (store.getState().loaded) return followTheme();
    firstLoad ??= load();
    return firstLoad;
  }

  function noteThemeChosen() {
    remember(true);
    store.setState((state) => ({ themeChoices: state.themeChoices + 1 }));
  }

  return { store, load, choose, follow, noteThemeChosen };
}
