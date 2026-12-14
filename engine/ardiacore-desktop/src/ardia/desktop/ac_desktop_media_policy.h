#ifndef ARDIA_DESKTOP_AC_DESKTOP_MEDIA_POLICY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_MEDIA_POLICY_H_

#include <cmath>
#include <string>
#include <string_view>

namespace ardia::desktop_media {

inline constexpr double kMinPlaybackRate = 0.0625;
inline constexpr double kMaxPlaybackRate = 16.0;

inline bool IsValidPlaybackRate(double rate) {
  return std::isfinite(rate) && rate >= kMinPlaybackRate &&
         rate <= kMaxPlaybackRate;
}

inline constexpr char kMediaCommandScriptStart[] =
    "((command) => {"
    "const all = [];"
    "const collect = (doc) => {"
    "all.push(...doc.querySelectorAll('video,audio'));"
    "for (const frame of doc.querySelectorAll('iframe')) {"
    "try { if (frame.contentDocument) collect(frame.contentDocument); }"
    " catch (e) {}"
    "}"
    "};"
    "collect(document);"
    "const playing = (m) => !m.paused && !m.ended;"
    "const playable = (m) => m.currentSrc || m.srcObject || m.src || "
    "m.querySelector('source[src]');"
    "const el = all.find(playing) || all.find(playable) || null;"
    "if (!el) return;"
    "const seconds = Number(command.seconds) || 0;"
    "switch (command.action) {"
    "case 'play': el.play(); break;"
    "case 'pause': case 'stop': el.pause(); break;"
    "case 'toggle':"
    "if (navigator.mediaSession?.playbackState === 'playing' || !el.paused)"
    " el.pause(); else el.play();"
    "break;"
    "case 'seekBy':"
    "el.currentTime = Math.max(0, Math.min(el.duration || Infinity, "
    "el.currentTime + seconds));"
    "break;"
    "case 'seekTo': el.currentTime = seconds; break;"
    "case 'rate':"
    "if (typeof command.seconds === 'number' && "
    "Number.isFinite(command.seconds) && "
    "command.seconds >= 0.0625 && command.seconds <= 16)"
    " el.playbackRate = command.seconds;"
    "break;"
    "}"
    "})(";

inline constexpr char kMediaCommandScriptEnd[] = ")";

inline std::string MediaCommandScript(std::string_view command_json) {
  std::string script;
  script.reserve(sizeof(kMediaCommandScriptStart) - 1 + command_json.size() +
                 sizeof(kMediaCommandScriptEnd) - 1);
  script.append(kMediaCommandScriptStart);
  script.append(command_json);
  script.append(kMediaCommandScriptEnd);
  return script;
}

}

#endif
