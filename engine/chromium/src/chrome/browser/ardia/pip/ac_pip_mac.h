// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_PIP_AC_PIP_MAC_H_
#define CHROME_BROWSER_ARDIA_PIP_AC_PIP_MAC_H_

#include <optional>

#include "base/time/time.h"
#include "build/build_config.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/gfx/native_ui_types.h"

namespace views {
class Widget;
}

std::optional<gfx::Rect> LoadArdiaPictureInPictureBounds();
void SaveArdiaPictureInPictureBounds(const gfx::Rect& bounds);

void FadeOutArdiaPictureInPicture(gfx::NativeWindow window,
                                      base::TimeDelta duration);
void ResetArdiaPictureInPictureFade(gfx::NativeWindow window);

#if BUILDFLAG(IS_LINUX)
void ResizeArdiaPictureInPicture(views::Widget* widget);
#endif

#endif
