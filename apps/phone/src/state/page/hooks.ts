import { useRef } from "react";
import { liveTab } from "../tabs/tabIndex";
import { useShallow } from "zustand/react/shallow";
import { offersDefaultBrowser } from "../settings/settingsRules";
import { launchArguments } from "../app/launchFlags";
import { usePages } from "../pages/store";
import { useDarkScheme } from "../settings/appearance";
import { usePreferences } from "../settings/store";
import { useTabs } from "../tabs/store";
import { menuModel, menuTitle, searchQuery, type MenuModel } from "./pageMenu";
import { usePageUi } from "./store";
import { display } from "../search/omnibox";
import { useDefaultBrowser } from "../settings/defaultBrowser";
import type { Request } from "./pagePrompts";

export const useMenuOpen = () => usePageUi((s) => s.menuOpen);

export const useMenuOpening = () => usePageUi((s) => s.menuOpening);

export const useMenuActionOrder = () => usePageUi((s) => s.menuActionOrder);

export const useDrawnMenuOpen = (systemSheet: boolean) => usePageUi((s) => !systemSheet && s.menuOpen);

export const usePageQuiet = (id: string, already: boolean) => usePages((s) => already || s.navigation[id]?.isLoading === false);

export const useTranslationConfirmed = () => usePageUi((s) => s.menuTranslation?.confirmed ?? false);

export const useTranslationAsk = () => usePageUi((s) => s.translationAsk);

export const useMenuPage = () => usePageUi((s) => s.menuPage);
export const useMenuDocked = () => usePageUi((s) => s.menuDocked);
export const useTitleFeedback = () => usePageUi((s) => s.titleFeedback);
export const useFindOpen = () => usePageUi((s) => s.findOpen);
export const useFindQuery = () => usePageUi((s) => s.findQuery);
export const useReaderTabId = () => usePageUi((s) => s.readerTabId);
export const usePress = () => usePageUi((s) => s.press);
export const usePressOpen = () => usePageUi((s) => s.press !== null);

export const usePageBusy = (id: string | null) => usePages((s) => id !== null && (launchArguments().loadFreeze !== null || (s.navigation[id]?.isLoading ?? true)));

export const useFindResult = (id: string | null) => usePages((s) => (id ? s.finds[id] ?? null : null));

export const usePageRequest = (id: string | null) => usePages((s) => (id ? (s.requests[id] as Request | null | undefined) ?? null : null));

const NO_PAGE = { hasPage: false, url: null, canGoBack: false, canGoForward: false, isLoading: false, pageZoom: 1, isDesktopSite: false, blockedRequests: 0 } as const;

type MenuPage = { hasPage: boolean; url: string | null; canGoBack: boolean; canGoForward: boolean; isLoading: boolean; pageZoom: number; isDesktopSite: boolean; blockedRequests: number };

type PageNavigation = ReturnType<typeof usePages.getState>["navigation"][string];

const menuPageOf = (page: PageNavigation | undefined): MenuPage =>
  page ? { hasPage: true, url: page.url, canGoBack: page.canGoBack, canGoForward: page.canGoForward, isLoading: page.isLoading, pageZoom: page.pageZoom, isDesktopSite: page.isDesktopSite, blockedRequests: page.blockedRequests } : NO_PAGE;

export function closedMenuPage(fresh: MenuPage, held: MenuPage | null): MenuPage {
  if (held === null) return fresh;
  if (fresh.isLoading) return held;
  return fresh.blockedRequests === held.blockedRequests ? fresh : { ...fresh, blockedRequests: held.blockedRequests };
}

export function useMenuModel(id: string, live = true): MenuModel {
  const dark = useDarkScheme();
  const held = useRef<MenuPage | null>(null);
  const state = usePages(
    useShallow((s): MenuPage => {
      const fresh = menuPageOf(s.navigation[id]);
      return live ? fresh : closedMenuPage(fresh, held.current);
    }),
  );
  held.current = state;
  const tabUrl = useTabs((s) => liveTab(s, id)?.url ?? "");
  const isPrivate = useTabs((s) => liveTab(s, id)?.isPrivate === true);
  const site = usePageUi((s) => s.menuSite);
  const openInAppUrl = usePageUi((s) => s.menuOpenInAppUrl);
  const levels = usePageUi((s) => s.zoomLevels);
  const translationLanguageName = usePageUi((s) => s.menuTranslation?.languageName ?? null);
  const browserStatus = useDefaultBrowser((s) => s.status);
  const isDefault = browserStatus?.isDefault ?? false;
  const url = state.url ?? tabUrl;
  return menuModel({
    url,
    hasPage: state.hasPage,
    canGoBack: state.canGoBack,
    canGoForward: state.canGoForward,
    isLoading: state.isLoading,
    pageZoom: state.pageZoom,
    zoomLevels: levels,
    isDesktopSite: state.isDesktopSite,
    nightShade: site?.nightShade ?? "disabled",
    systemDark: dark,
    blockersEnabled: site?.blockersEnabled ?? true,
    siteKnown: site !== null && site.isPrivate === isPrivate && site.host === (display(url).host || null),
    blockedRequests: state.blockedRequests,
    isDefaultBrowser: isDefault,
    canOfferDefaultBrowser: offersDefaultBrowser(browserStatus),
    canOpenInApp: openInAppUrl !== null && openInAppUrl === url,
    translationLanguageName,
  });
}

export function useMenuTitle(id: string): string {
  const tab = useTabs((s) => liveTab(s, id));
  if (!tab) return "";
  return menuTitle(tab.title, tab.url, display(tab.url).host || null, searchQuery(tab.url));
}

export const useReaderSettings = () => ({
  step: usePreferences((p) => p.readerStep),
  serif: usePreferences((p) => p.readerSerif),
  theme: usePreferences((p) => p.readerTheme),
});
