// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_PIP_AC_PIP_GLASS_LAYOUT_H_
#define CHROME_BROWSER_ARDIA_PIP_AC_PIP_GLASS_LAYOUT_H_

#include <algorithm>
#include <cmath>
#include <string>

namespace ardia_pip_glass {

inline constexpr float kWindowCornerRadius = 24;
inline constexpr float kEdgeInset = 7;
inline constexpr float kCornerButton = 34;
inline constexpr float kPlayButton = 64;
inline constexpr float kSkipButton = 48;
inline constexpr float kSkipCenterOffset = 76;
inline constexpr float kTimelineHeight = 34;
inline constexpr float kTimelineBottomInset = 8;
inline constexpr float kTimelinePadding = 17;
inline constexpr float kTrackHeight = 7;
inline constexpr float kTrackGap = 9;
inline constexpr float kMinimumTrack = 60;
inline constexpr float kCentreClearance = 6;
inline constexpr float kSmallestCentreScale = 0.6f;
inline constexpr float kScrimAlpha = 0.4f;
inline constexpr float kIncreasedContrastScrimAlpha = 0.55f;
inline constexpr float kUnderGlassScrimAlpha = 0.25f;
inline constexpr float kLabelPointSize = 11;
inline constexpr float kDigitAdvance = 6.8f;
inline constexpr float kColonAdvance = 3.3f;
inline constexpr float kMinusAdvance = 6.8f;
inline constexpr double kFadeSeconds = 0.2;

enum class GlassStyle { kRegular = 0, kClear = 1 };

struct GlassLook {
  GlassStyle style = GlassStyle::kClear;
  float scrim = kScrimAlpha;
  float under_glass_scrim = kUnderGlassScrimAlpha;
  bool hairline = false;
};

inline GlassLook LookFor(bool glass, bool increased_contrast) {
  GlassLook look;
  look.style = increased_contrast ? GlassStyle::kRegular : GlassStyle::kClear;
  look.scrim = increased_contrast ? kIncreasedContrastScrimAlpha : kScrimAlpha;
  look.under_glass_scrim = glass ? kUnderGlassScrimAlpha : look.scrim;
  look.hairline = increased_contrast || !glass;
  return look;
}

struct Box {
  float x = 0, y = 0, width = 0, height = 0;
  float right() const { return x + width; }
  float bottom() const { return y + height; }
  float centre_x() const { return x + width / 2; }
  float centre_y() const { return y + height / 2; }
  bool empty() const { return width <= 0 || height <= 0; }
  bool Contains(float px, float py) const {
    return !empty() && px >= x && px < right() && py >= y && py < bottom();
  }
  bool Intersects(const Box& other) const {
    return !empty() && !other.empty() && x < other.right() &&
           other.x < right() && y < other.bottom() && other.y < bottom();
  }
};

struct Layout {
  Box close;
  Box back_to_tab;
  Box play_pause;
  Box replay;
  Box forward;
  Box timeline;
  Box track;
  Box elapsed;
  Box remaining;
  float centre_scale = 1;
  bool shows_skip = false;
  bool shows_timeline = false;
  bool shows_labels = false;
};

inline Box Circle(float centre_x, float centre_y, float diameter) {
  return {centre_x - diameter / 2, centre_y - diameter / 2, diameter,
          diameter};
}

inline std::string TwoDigits(long value) {
  return (value < 10 ? "0" : "") + std::to_string(value);
}

inline std::string FormatTime(double seconds) {
  const double clamped =
      std::isfinite(seconds) ? std::clamp(seconds, 0.0, 359999.0) : 0.0;
  const long total = std::lround(clamped);
  const long hours = total / 3600, minutes = total / 60 % 60,
             rest = total % 60;
  if (hours > 0) {
    return std::to_string(hours) + ":" + TwoDigits(minutes) + ":" +
           TwoDigits(rest);
  }
  return std::to_string(minutes) + ":" + TwoDigits(rest);
}

inline std::string FormatRemaining(double seconds) {
  return "\xE2\x88\x92" + FormatTime(seconds);
}

inline float LabelWidth(double duration_seconds, bool remaining) {
  const std::string shape = FormatTime(duration_seconds);
  float width = remaining ? kMinusAdvance : 0;
  for (char c : shape) {
    width += c == ':' ? kColonAdvance : kDigitAdvance;
  }
  return std::ceil(width);
}

inline float PlayedWidth(float track_width,
                         float track_height,
                         double fraction) {
  const double clamped =
      std::isfinite(fraction) ? std::clamp(fraction, 0.0, 1.0) : 0.0;
  if (clamped <= 0 || track_width <= 0) {
    return 0;
  }
  const float played = static_cast<float>(track_width * clamped);
  return std::min(track_width, std::max(track_height, played));
}

inline Layout LayoutFor(float width,
                        float height,
                        bool live,
                        double duration_seconds) {
  Layout layout;
  const float half = kCornerButton / 2;
  layout.close = Circle(kEdgeInset + half, kEdgeInset + half, kCornerButton);
  layout.back_to_tab =
      Circle(width - kEdgeInset - half, kEdgeInset + half, kCornerButton);

  layout.shows_timeline = !live && duration_seconds > 0 &&
                          width > 2 * (kEdgeInset + kTimelinePadding);
  const float timeline_top = height - kTimelineBottomInset - kTimelineHeight;
  if (layout.shows_timeline) {
    layout.timeline = {kEdgeInset, timeline_top, width - 2 * kEdgeInset,
                       kTimelineHeight};
    const float elapsed_width = LabelWidth(duration_seconds, false);
    const float remaining_width = LabelWidth(duration_seconds, true);
    const float inner_left = layout.timeline.x + kTimelinePadding;
    const float inner_right = layout.timeline.right() - kTimelinePadding;
    const float track_y =
        layout.timeline.centre_y() - kTrackHeight / 2;
    const float labelled_left = inner_left + elapsed_width + kTrackGap;
    const float labelled_right = inner_right - remaining_width - kTrackGap;
    layout.shows_labels = labelled_right - labelled_left >= kMinimumTrack;
    const float track_left = layout.shows_labels ? labelled_left : inner_left;
    const float track_right =
        layout.shows_labels ? labelled_right : inner_right;
    layout.track = {track_left, track_y, std::max(0.f, track_right - track_left),
                    kTrackHeight};
    if (layout.shows_labels) {
      layout.elapsed = {inner_left, layout.timeline.y, elapsed_width,
                        kTimelineHeight};
      layout.remaining = {inner_right - remaining_width, layout.timeline.y,
                          remaining_width, kTimelineHeight};
    }
  }

  const float top_clear = layout.close.bottom() + kCentreClearance;
  const float bottom_clear =
      (layout.shows_timeline ? timeline_top : height - kEdgeInset) -
      kCentreClearance;
  const float centre_y = height / 2;
  const float room =
      2 * std::min(centre_y - top_clear, bottom_clear - centre_y);
  layout.centre_scale =
      std::clamp(room / kPlayButton, kSmallestCentreScale, 1.f);
  const float scale = layout.centre_scale;
  const float centre_x = width / 2;
  layout.play_pause = Circle(centre_x, centre_y, kPlayButton * scale);
  const float skip = kSkipButton * scale;
  const float offset = kSkipCenterOffset * scale;
  layout.shows_skip =
      centre_x - offset - skip / 2 >= kEdgeInset && room >= skip;
  if (layout.shows_skip) {
    layout.replay = Circle(centre_x - offset, centre_y, skip);
    layout.forward = Circle(centre_x + offset, centre_y, skip);
  }
  return layout;
}

}

#endif
