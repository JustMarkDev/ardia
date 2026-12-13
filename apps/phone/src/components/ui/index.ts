import {
  reachesTarget as reachesTargetBase,
  slopToReach as slopToReachBase,
  slotAround as slotAroundBase,
  slotSide as slotSideBase,
  type SlotBox,
  type SlotInsets,
} from "./hitTarget";
import { controlSize } from "./tokens";
export { isDarkColor } from "../../lib/color";
export { AppIcon } from "./AppIcon";
export { useWarningInk } from "./warningInk";
export { PrimaryButton } from "./PrimaryButton";
export { ActionButton, actionInk, type ActionButtonProps, type ActionInk, type ActionTone, type ActionVariant } from "./ActionButton";
export { pressedLook, Tappable, usePressStyle, type PressKind, type TappableRole } from "./pressFeedback";
export { Press } from "./Press";
export { FieldAccessory, ToggleIconButton, type SlotLayout, type ToggleIconRole } from "./FieldControls";
export type { SlotBox, SlotInsets };
export const slotSide = (visual: number, minimum: number = controlSize.hitTarget) => slotSideBase(visual, minimum);
export const slotAround = (width: number, height: number = width, minimum: number = controlSize.hitTarget) => slotAroundBase(width, height, minimum);
export const slopToReach = (width: number, height: number = width, minimum: number = controlSize.hitTarget) => slopToReachBase(width, height, minimum);
export const reachesTarget = (width: number, height: number, slop: SlotInsets = { top: 0, bottom: 0, left: 0, right: 0 }, minimum: number = controlSize.hitTarget) =>
  reachesTargetBase(width, height, slop, minimum);
export { closingGate, ModalOverlay, useModalOverlay, type OverlayTouch } from "./ModalOverlay";
export { EmptyState, LoadingState, NoResultsState } from "./ListStates";
export { iconRoles, type IconRole } from "./iconRoles";
export { BarPlusGlyph, TextSizeGlyph } from "./BarGlyphs";
export { sfName } from "./sfSymbolNames";
export { contrastBetween, legibleAgainst } from "./accentRoles";
export { ArdiaLogo } from "./ArdiaLogo";
export { Backdrop } from "./Backdrop";
export { barCenterFromBottom, barHeight, deckCenterFromBottom } from "./barGeometry";
export { CodeCamera } from "./CodeCamera";
export { Favicon } from "./Favicon";
export { LoadingLine, type LoadWatch } from "./LoadingLine";
export { LoadWash, materialWashTint, useWashTint, type LoadWashValues, type WashTint } from "./LoadWash";
export { barReturnMotion, deckChromeMotion, departBezier, duration, easeOutBezier, fadeMotion, menuMotion, motionAliases, motionTokens, reducedFade, snapSpring, travelOrFade, iPhoneOr, moveTo, pageMenuMotion, scanMotion, trayLandingDelayMs, settingsMotion, spaceMotion, spring, stageMotion, startMotion, tabsCurve, tabsMotion, toastMotion, trayMotion } from "./motion";
export { ConfirmDialog, Dialog, showActionSheet, type Confirmation, type DialogButton } from "./Dialog";
export { FloatingMenu, Menu, menuExitMs, MenuFloorProvider, MenuFrostProvider, pointPlacer, type MenuPlacer, onDrawnMenuActionChosen, onDrawnMenuOpened, type MenuAction, type MenuItem, type MenuSubmenu } from "./Menu";
export { ActionSheet, ConfirmSheet, type SheetAction } from "./ActionSheet";
export { confirmInSheet, MenuTrigger, nativeMenus, onNativeMenuOpened, spaceSystemImage, type MenuHandlers } from "./MenuTrigger";
export { MaterialIconButton, materialIconButtonColors, materialIconRipple, type MaterialIconButtonProps, type MaterialIconButtonSize, type MaterialIconButtonVariant } from "./MaterialIconButton";
export { Shade } from "./Shade";
export { measureAnchor, OverlayHost, Portal } from "./Overlay";
export { Sheet, SheetScrollView, sheetMaxHeight, usePresence } from "./Sheet";
export { Toggle, ToggleRow, ToggleTrack, type TogglePress } from "./Toggle";
export { screenReaderActions, type ScreenReaderAction } from "./screenReaderActions";
export { PageView, type PageNavigationState, type PageTone, type PageViewHandle } from "./Page";
export { PressInPlace } from "./PressInPlace";
export { Symbol } from "./Symbol";
export { PlatePlusGlyph, PlateSymbol, PlateSystemGlyph, PlateText, type PlateRole } from "./PlateGlyphs";
export { backdropColors, backdropShade, PlateInk, SurfaceInkProvider, surfaceInkFor, useBackdropDark, useOnPlate, useSurfaceInk, type BackdropKind, type SurfaceInk } from "./surfaceInk";
export { IncognitoSpecs } from "./IncognitoSpecs";
export { SystemGlyph, systemGlyphsAvailable, type SystemGlyphWeight } from "./SystemGlyph";
export { placeholderTint, TabFace, tabFill } from "./TabFace";
export { isSymbolName, type SymbolName } from "./symbolPaths";
export { DEFAULT_PROFILE_COLOR, PROFILE_PRESETS, ProfileLookContext, rolesFor, spaceAccentFor, useProfileLook, usePageTheme, useTheme, type SpaceAccent, type StartBackdrop, type Theme } from "./theme";
export { accentGlowCss, actionLayout, appIconPickerLayout, barGlyphLayout, controlSize, elevation, emptyStateLayout, faviconLayout, glyphSlot, nativeShadowRadius, overlayInk, press, shadowCss, stroke, type ActionSize, type ElevationLevel, appIconLayout, browseLayout, capsule, concentricRadius, controlRadius, shape, smoothCorners, font, ink, radius, space, dialogLayout, actionSheetLook, menuLayout, menuLook, floatingSheetLayout, pageInk, pageMenuInk, pageMenuLayout, readerInk, readerLayout, settingsBarInk, settingsLayout, settingsTint, themeEditorInk, themeEditorLayout, PROFILE_COLORS, scanInk, scanLayout, shadowRadius, spacesLayout, expoSpacesLayout, syncInk, tabsInk, voiceInk, voiceLayout, failureLayout, archiveCardLayout, onboardingArt, syncSketch, chromeInk, chromeLayout, floatingBarLayout, floatingPanelLayout, deckChromeInk, deckChromeLayout, startInk, startLayout, tabsLayout, toastLayout, trayShadow, type ColorRoles, type ProfileColor } from "./tokens";
export { focusForScreenReader, useCoverFocus } from "./coverFocus";
export { useFocusReturn } from "./focusReturn";
export { FullSheet, SheetBackground, SheetHiddenContext, useSheetFrame } from "./FullSheet";
export { SwipeToDelete } from "./SwipeToDelete";
export { useIncreasedContrast, useReduceMotion, useReduceTransparency } from "./contrast";
export { FadingBackdrop } from "./FadingBackdrop";
export { ChromeSurface, overlayInkFor, overlayPlateFill, CustomLookBackdrop, DeckLookBackdrop, DeckLookBackdropBase, LookBackdrop, LookBackdropBase, LookFrost, LookGlass, GlassBehind, GlassBranch, GlassPrivacy, GlassSource, PAGE_FROST, START_FROST, SURFACES_FROST, useDrawsGlass, usesGlass } from "./LookViews";
export { appDesign, currentDesign, DesignProvider, designWith, followDesign, materialYouOffered, useDesign, usePageSoftScrollEdges, usePageUnderBars } from "./design";
export { FadeView, fadeIsNative, FrostSource, motionReportsNearEnd, pageObscuresInsets, pageReportsDrawn, pageSoftScrollEdges, PasteButton, pasteButtonIsNative, ScrollActions } from "@ardia/phone-native";
export { MotionView, type MotionCurve, type MotionTarget } from "@ardia/phone-native";
export { AppIconChoice, AppIconPreview, bouncesWhenLong, neverBounces, BrowseForMeSettings, CheckmarkLabel, chromeSurface, ColorSwatch, contentMargins, FilterTextEditor, FullScreenCover, GlassCircleButton, legibleInk, minListRowHeight, modifierList, navigationBarBackButtonHidden, navigationBarHidden, PageZoomStepper, PinnedTiles, pressableStyle, profileLook, settingsChrome, SettingsHeroContent, SettingsIconTile, settingsPage, SettingsRowLabel, SettingsShortcuts, settingsSwitchStyle, settingsUIAvailable, SetupStepRow, spaceBackdrop, spaceColor, spaceMenuSymbol, SpacePageDots, spaceSymbol, SpaceTitle, type ProfilePresetName, type SettingsTintName, type SetupProgress } from "./settingsPieces";
