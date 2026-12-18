#ifndef ARDIA_LINUX_AC_LINUX_PAGE_SHORTCUTS_H_
#define ARDIA_LINUX_AC_LINUX_PAGE_SHORTCUTS_H_

namespace ardiacore::linux_app {

inline constexpr int kShortcutVkeyShift = 0x10;
inline constexpr int kShortcutVkeyControl = 0x11;
inline constexpr int kShortcutVkeyMenu = 0x12;
inline constexpr int kShortcutVkeyCapital = 0x14;
inline constexpr int kShortcutVkeyC = 0x43;
inline constexpr int kShortcutVkeyLeftWin = 0x5B;
inline constexpr int kShortcutVkeyRightWin = 0x5C;
inline constexpr int kShortcutVkeyF1 = 0x70;
inline constexpr int kShortcutVkeyF24 = 0x87;
inline constexpr int kShortcutVkeyLeftShift = 0xA0;
inline constexpr int kShortcutVkeyRightMenu = 0xA5;
inline constexpr int kShortcutVkeyProcessKey = 0xE5;
inline constexpr int kShortcutVkeyAltGr = 0xE1;

struct PageShortcutPress {
  int key_code = 0;
  bool control = false;
  bool alt = false;
  bool meta = false;
  bool shift = false;
  bool altgr = false;
  bool released = false;
  bool composing = false;
  bool in_devtools = false;
};

inline bool IsModifierOnlyKey(int key_code) {
  return key_code == kShortcutVkeyShift || key_code == kShortcutVkeyControl ||
         key_code == kShortcutVkeyMenu || key_code == kShortcutVkeyCapital ||
         key_code == kShortcutVkeyLeftWin || key_code == kShortcutVkeyRightWin ||
         key_code == kShortcutVkeyAltGr ||
         (key_code >= kShortcutVkeyLeftShift && key_code <= kShortcutVkeyRightMenu);
}

inline bool DevToolsKeepsKey(const PageShortcutPress& press) {
  return press.in_devtools && press.key_code == kShortcutVkeyC &&
         press.control && press.shift && !press.alt && !press.meta;
}

inline bool ReportsModifierRelease(const PageShortcutPress& press) {
  return press.released && press.key_code != kShortcutVkeyCapital &&
         press.key_code != kShortcutVkeyAltGr && IsModifierOnlyKey(press.key_code);
}

inline bool AsksAppForPageShortcut(const PageShortcutPress& press) {
  if (press.released || press.altgr || press.key_code <= 0 ||
      press.key_code == kShortcutVkeyProcessKey || press.composing ||
      IsModifierOnlyKey(press.key_code)) {
    return false;
  }
  if (!press.control && !press.alt && !press.meta) {
    return press.key_code >= kShortcutVkeyF1 && press.key_code <= kShortcutVkeyF24;
  }
  return !DevToolsKeepsKey(press);
}

}

#endif
