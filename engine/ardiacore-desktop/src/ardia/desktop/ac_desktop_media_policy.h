#ifndef ARDIA_DESKTOP_AC_DESKTOP_MEDIA_POLICY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_MEDIA_POLICY_H_

#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <tuple>
#include <vector>

namespace ardia::desktop_media {

inline constexpr double kMinPlaybackRate = 0.0625;
inline constexpr double kMaxPlaybackRate = 16.0;
inline constexpr size_t kMaxTextCodePoints = 1024;
inline constexpr size_t kMaxArtworkBytes = 1u << 20;
inline constexpr size_t kMaxActions = 32;
inline constexpr double kMinSeekDeltaSeconds = 1e-6;
inline constexpr double kMaxSeekSeconds = 366.0 * 24.0 * 60.0 * 60.0;
inline constexpr double kPositionDriftThresholdSeconds = 0.5;

inline bool IsValidPlaybackRate(double rate) {
  return std::isfinite(rate) && rate >= kMinPlaybackRate &&
         rate <= kMaxPlaybackRate;
}

inline bool IsValidVolume(double level) {
  return std::isfinite(level) && level >= 0.0 && level <= 1.0;
}

inline std::string TruncateUtf8CodePoints(
    std::string_view text,
    size_t max_code_points = kMaxTextCodePoints) {
  size_t i = 0;
  size_t count = 0;
  while (i < text.size() && count < max_code_points) {
    const unsigned char lead = static_cast<unsigned char>(text[i]);
    size_t len = 1;
    if ((lead & 0x80) == 0x00) {
      len = 1;
    } else if ((lead & 0xE0) == 0xC0) {
      len = 2;
    } else if ((lead & 0xF0) == 0xE0) {
      len = 3;
    } else if ((lead & 0xF8) == 0xF0) {
      len = 4;
    }
    if (i + len > text.size()) {
      break;
    }
    bool valid = true;
    for (size_t j = 1; j < len; ++j) {
      if ((static_cast<unsigned char>(text[i + j]) & 0xC0) != 0x80) {
        valid = false;
        break;
      }
    }
    i += valid ? len : 1;
    ++count;
  }
  return std::string(text.substr(0, i));
}

inline bool AllowedArtworkUrl(std::string_view url) {
  if (url.empty() || url.size() > kMaxArtworkBytes) {
    return false;
  }
  return url.starts_with("https://") || url.starts_with("http://") ||
         url.starts_with("data:image/");
}

inline auto PictureInPictureRank(bool muted,
                                 bool main_frame,
                                 bool playing,
                                 int64_t area) {
  return std::tuple(!muted, main_frame, playing, area);
}

struct DesktopArtworkCandidate {
  std::string url;
  int64_t area = 0;
};

inline std::optional<std::string> PickBestArtworkUrl(
    const std::vector<DesktopArtworkCandidate>& candidates) {
  const DesktopArtworkCandidate* best = nullptr;
  for (const DesktopArtworkCandidate& candidate : candidates) {
    if (!AllowedArtworkUrl(candidate.url)) {
      continue;
    }
    if (!best) {
      best = &candidate;
      continue;
    }
    const int64_t candidate_area = candidate.area > 0 ? candidate.area : 0;
    const int64_t best_area = best->area > 0 ? best->area : 0;
    if (candidate_area > best_area) {
      best = &candidate;
    }
  }
  return best ? std::optional<std::string>(best->url) : std::nullopt;
}

enum class DesktopMediaSessionAction {
  kPlay,
  kPause,
  kPreviousTrack,
  kNextTrack,
  kSeekBackward,
  kSeekForward,
  kSkipAd,
  kStop,
  kSeekTo,
  kEnterPictureInPicture,
  kExitPictureInPicture,
  kToggleMicrophone,
  kToggleCamera,
  kHangUp,
  kPreviousSlide,
  kNextSlide,
  kEnterAutoPictureInPicture,
};

inline std::optional<std::string_view> MediaSessionActionName(
    DesktopMediaSessionAction action) {
  switch (action) {
    case DesktopMediaSessionAction::kPlay:
      return "play";
    case DesktopMediaSessionAction::kPause:
      return "pause";
    case DesktopMediaSessionAction::kPreviousTrack:
      return "previoustrack";
    case DesktopMediaSessionAction::kNextTrack:
      return "nexttrack";
    case DesktopMediaSessionAction::kSeekBackward:
      return "seekbackward";
    case DesktopMediaSessionAction::kSeekForward:
      return "seekforward";
    case DesktopMediaSessionAction::kSkipAd:
      return "skipad";
    case DesktopMediaSessionAction::kStop:
      return "stop";
    case DesktopMediaSessionAction::kSeekTo:
      return "seekto";
    case DesktopMediaSessionAction::kEnterPictureInPicture:
      return "enterpictureinpicture";
    case DesktopMediaSessionAction::kExitPictureInPicture:
      return "exitpictureinpicture";
    case DesktopMediaSessionAction::kToggleMicrophone:
      return "togglemicrophone";
    case DesktopMediaSessionAction::kToggleCamera:
      return "togglecamera";
    case DesktopMediaSessionAction::kHangUp:
      return "hangup";
    case DesktopMediaSessionAction::kPreviousSlide:
      return "previousslide";
    case DesktopMediaSessionAction::kNextSlide:
      return "nextslide";
    case DesktopMediaSessionAction::kEnterAutoPictureInPicture:
      return "enterautopictureinpicture";
  }
  return std::nullopt;
}

struct DesktopMediaSessionSample {
  bool active = false;
  bool playing = false;
  bool controllable = false;
  bool has_video = false;
  std::string title;
  std::string artist;
  std::string album;
  std::optional<std::string> artwork;
  std::optional<double> position;
  std::optional<double> duration;
  double playback_rate = 1.0;
  double now_ms = 0.0;
  std::vector<DesktopMediaSessionAction> actions;
};

struct DesktopNowPlaying {
  std::string title;
  std::string artist;
  std::string album;
  std::optional<std::string> artwork;
  std::string playback_state;
  double position = 0.0;
  std::optional<double> duration;
  double playback_rate = 1.0;
  double timestamp = 0.0;
  bool has_video = false;
  std::vector<std::string> actions;
  bool controllable = false;

  bool operator==(const DesktopNowPlaying&) const = default;
};

inline std::optional<DesktopNowPlaying> BuildDesktopNowPlaying(
    const DesktopMediaSessionSample& sample) {
  if (!sample.active) {
    return std::nullopt;
  }
  DesktopNowPlaying state;
  state.title = TruncateUtf8CodePoints(sample.title, kMaxTextCodePoints);
  state.artist = TruncateUtf8CodePoints(sample.artist, kMaxTextCodePoints);
  state.album = TruncateUtf8CodePoints(sample.album, kMaxTextCodePoints);
  if (sample.artwork && AllowedArtworkUrl(*sample.artwork)) {
    state.artwork = sample.artwork;
  }
  state.playback_state = sample.playing ? "playing" : "paused";
  if (sample.position && std::isfinite(*sample.position)) {
    state.position = std::max(0.0, *sample.position);
  }
  if (sample.duration && std::isfinite(*sample.duration) &&
      *sample.duration > 0.0) {
    state.duration = sample.duration;
    state.position = std::min(state.position, *sample.duration);
  }
  state.playback_rate =
      std::isfinite(sample.playback_rate) ? sample.playback_rate : 1.0;
  state.timestamp = std::isfinite(sample.now_ms) ? sample.now_ms : 0.0;
  state.has_video = sample.has_video;
  for (const DesktopMediaSessionAction action : sample.actions) {
    if (state.actions.size() >= kMaxActions) {
      break;
    }
    const std::optional<std::string_view> name = MediaSessionActionName(action);
    if (name &&
        std::find(state.actions.begin(), state.actions.end(), *name) ==
            state.actions.end()) {
      state.actions.emplace_back(*name);
    }
  }
  state.controllable = sample.controllable;
  return state;
}

inline bool SameDesktopNowPlaying(
    const std::optional<DesktopNowPlaying>& before,
    const std::optional<DesktopNowPlaying>& after) {
  if (!before || !after) {
    return !before && !after;
  }
  DesktopNowPlaying anchored = *after;
  anchored.position = before->position;
  anchored.timestamp = before->timestamp;
  if (!(anchored == *before)) {
    return false;
  }
  const double elapsed =
      before->playback_state == "playing"
          ? (after->timestamp - before->timestamp) / 1000.0 *
                before->playback_rate
          : 0.0;
  double expected = std::max(0.0, before->position + elapsed);
  if (before->duration) {
    expected = std::min(expected, *before->duration);
  }
  return std::abs(expected - after->position) < kPositionDriftThresholdSeconds;
}

enum class DesktopMediaCommandOp {
  kResume,
  kSuspend,
  kStop,
  kNextTrack,
  kPreviousTrack,
  kSeek,
  kSeekTo,
  kRate,
  kVolume,
};

struct DesktopMediaCommandPlan {
  DesktopMediaCommandOp operation;
  double seconds = 0.0;

  bool operator==(const DesktopMediaCommandPlan&) const = default;
};

inline std::optional<DesktopMediaCommandPlan> ResolveDesktopMediaCommand(
    std::string_view action,
    std::optional<double> seconds,
    bool playing) {
  if (action == "rate") {
    if (!seconds || !IsValidPlaybackRate(*seconds)) {
      return std::nullopt;
    }
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kRate, *seconds};
  }
  if (action == "volume") {
    if (!seconds || !IsValidVolume(*seconds)) {
      return std::nullopt;
    }
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kVolume, *seconds};
  }
  if (action == "seekBy") {
    if (!seconds || !std::isfinite(*seconds) ||
        std::abs(*seconds) < kMinSeekDeltaSeconds ||
        std::abs(*seconds) > kMaxSeekSeconds) {
      return std::nullopt;
    }
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kSeek, *seconds};
  }
  if (action == "seekTo") {
    if (!seconds || !std::isfinite(*seconds) || *seconds < 0.0 ||
        *seconds > kMaxSeekSeconds) {
      return std::nullopt;
    }
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kSeekTo, *seconds};
  }
  if (seconds && !std::isfinite(*seconds)) {
    return std::nullopt;
  }
  if (action == "play") {
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kResume, 0.0};
  }
  if (action == "pause") {
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kSuspend, 0.0};
  }
  if (action == "toggle") {
    return DesktopMediaCommandPlan{playing ? DesktopMediaCommandOp::kSuspend
                                           : DesktopMediaCommandOp::kResume,
                                   0.0};
  }
  if (action == "next") {
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kNextTrack, 0.0};
  }
  if (action == "previous") {
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kPreviousTrack, 0.0};
  }
  if (action == "stop") {
    return DesktopMediaCommandPlan{DesktopMediaCommandOp::kStop, 0.0};
  }
  return std::nullopt;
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
    "case 'volume':"
    "if (typeof command.seconds === 'number' && "
    "Number.isFinite(command.seconds) && "
    "command.seconds >= 0 && command.seconds <= 1)"
    " el.volume = command.seconds;"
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
