// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CLI_SCREENSHOT_H_
#define CHROME_BROWSER_ARDIA_AC_CLI_SCREENSHOT_H_

#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>

#include "base/functional/callback.h"
#include "base/time/time.h"
#include "base/types/expected.h"
#include "base/values.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/geometry/rect_f.h"
#include "ui/gfx/geometry/size.h"

namespace content {
class WebContents;
}

namespace ardia {

inline constexpr char kScreenshotTooBig[] =
    "the screenshot is too big to send; ask for jpeg, webp, a lower quality, a "
    "clip or a smaller scale";
inline constexpr char kScreenshotQueueFull[] = "too many screenshots in flight";
inline constexpr char kScreenshotQueueTimedOut[] =
    "timed out waiting for a screenshot slot";
inline constexpr char kScreenshotTimedOut[] = "timed out";
inline constexpr char kScreenshotSurfaceCopyFailed[] =
    "the page's surface couldn't be copied";
inline constexpr char kScreenshotCancelled[] = "cancelled";

inline constexpr int64_t kMaxScreenshotPixels = 40'000'000;
inline constexpr int64_t kScreenshotBytesPerPixel = 8;
inline constexpr int64_t kScreenshotBytesInFlight =
    kMaxScreenshotPixels * kScreenshotBytesPerPixel;

enum class ScreenshotFormat {
  kPng,
  kJpeg,
  kWebp,
};

struct ScreenshotOptions {
  ScreenshotFormat format = ScreenshotFormat::kJpeg;
  int quality = 80;
  std::optional<gfx::RectF> clip;
  std::string ref;
  bool clip_in_dips = false;
  double scale = 1.0;
  int max_edge = 0;
  bool fresh_frame = true;
  bool marks = false;
  std::string if_hash_matches;
  std::string owner;
  bool allow_file_pages = true;
  std::optional<base::TimeDelta> timeout;
  size_t max_encoded_bytes = 64 * 1024 * 1024;
};

gfx::Size ComputeScreenshotOutputSize(gfx::Size source,
                                      float scale,
                                      int max_edge);

using ScreenshotDone =
    base::OnceCallback<void(base::expected<base::DictValue, std::string>)>;

void CaptureTabScreenshot(content::WebContents* contents,
                          ScreenshotOptions options,
                          ScreenshotDone done);

const char* ScreenshotFormatName(ScreenshotFormat format);

base::expected<std::string, std::string> EncodeScreenshot(
    const SkBitmap& bitmap,
    ScreenshotFormat format,
    int quality,
    size_t max_encoded);

int64_t ScreenshotReservationBytes(gfx::Size output);

int64_t ScreenshotBytesInFlightForTesting();

size_t ScreenshotSlotsInUseForTesting();

bool ScreenshotFailureIsFinal(std::string_view error);

bool TabDrawsOnScreen(content::WebContents* contents);

std::optional<ScreenshotOptions> ScreenshotOptionsFromCdp(
    const base::DictValue& params);

std::optional<ScreenshotOptions> ScreenshotOptionsFromArgs(
    const base::DictValue& args,
    std::string* error);

}

#endif
