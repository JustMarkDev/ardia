// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_act.h"

#include <cmath>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

#include "base/json/json_writer.h"
#include "base/strings/string_util.h"
#include "base/time/time.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_screenshot_som.h"
#include "content/public/browser/web_contents.h"
#include "url/gurl.h"

namespace ardia {
namespace {

constexpr double kMaxSafeSeq = 9007199254740991.0;

std::optional<uint64_t> WholeU64(const base::Value* value) {
  if (!value || !(value->is_int() || value->is_double())) {
    return std::nullopt;
  }
  const double number = value->GetDouble();
  if (!std::isfinite(number) || number < 0 || number > kMaxSafeSeq ||
      number != std::floor(number)) {
    return std::nullopt;
  }
  return static_cast<uint64_t>(number);
}

bool ReadStrictBool(const base::DictValue& args,
                    const char* key,
                    bool fallback,
                    bool* out,
                    std::string* error) {
  const base::Value* value = args.Find(key);
  if (!value) {
    *out = fallback;
    return true;
  }
  if (!value->is_bool()) {
    *error = std::string(key) + " must be true or false";
    return false;
  }
  *out = value->GetBool();
  return true;
}

bool ReadStrictInt(const base::DictValue& args,
                   const char* key,
                   int low,
                   int high,
                   std::optional<int>* out,
                   std::string* error) {
  const base::Value* value = args.Find(key);
  if (!value) {
    return true;
  }
  if (!(value->is_int() || value->is_double())) {
    *error = std::string(key) + " must be an integer";
    return false;
  }
  const double d = value->GetDouble();
  if (!std::isfinite(d) || d != std::floor(d) || d < low || d > high) {
    *error = std::string(key) + " is out of range";
    return false;
  }
  *out = static_cast<int>(d);
  return true;
}

bool ParseActPointValues(const base::Value* xv,
                         const base::Value* yv,
                         double max_coordinate,
                         gfx::PointF* out,
                         std::string* error) {
  if (!xv || !yv || !(xv->is_int() || xv->is_double()) ||
      !(yv->is_int() || yv->is_double())) {
    *error = "x and y must be numbers";
    return false;
  }
  const double x = xv->GetDouble();
  const double y = yv->GetDouble();
  if (!std::isfinite(x) || !std::isfinite(y) || std::abs(x) > max_coordinate ||
      std::abs(y) > max_coordinate) {
    *error = "that point is outside the page";
    return false;
  }
  *out = gfx::PointF(static_cast<float>(x), static_cast<float>(y));
  return true;
}

bool ReadActButton(const base::DictValue& args,
                   std::string* out,
                   std::string* error) {
  const base::Value* bv = args.Find("button");
  if (!bv) {
    return true;
  }
  if (!bv->is_string() ||
      (bv->GetString() != "left" && bv->GetString() != "right" &&
       bv->GetString() != "middle")) {
    *error = "button must be left, right or middle";
    return false;
  }
  *out = bv->GetString();
  return true;
}

bool ReadBatchPoints(const base::DictValue& args,
                     std::vector<gfx::PointF>* out,
                     std::string* error) {
  const base::ListValue* list = args.FindList("points");
  if (!list || list->empty()) {
    *error = "points must be a non-empty list of 1 to 256 points";
    return false;
  }
  if (list->size() > kMaxActBatchPoints) {
    *error = "points can have at most 256 entries";
    return false;
  }
  out->reserve(list->size());
  for (const base::Value& entry : *list) {
    const base::Value* xv = nullptr;
    const base::Value* yv = nullptr;
    if (const base::ListValue* pair = entry.GetIfList()) {
      if (pair->size() != 2) {
        *error = "each point must be [x, y] or {x, y} with finite coordinates";
        return false;
      }
      xv = &(*pair)[0];
      yv = &(*pair)[1];
    } else if (const base::DictValue* dict = entry.GetIfDict()) {
      if (dict->size() != 2) {
        *error = "each point must be [x, y] or {x, y} with finite coordinates";
        return false;
      }
      xv = dict->Find("x");
      yv = dict->Find("y");
      if (!xv || !yv) {
        *error = "each point must be [x, y] or {x, y} with finite coordinates";
        return false;
      }
    } else {
      *error = "each point must be [x, y] or {x, y} with finite coordinates";
      return false;
    }
    gfx::PointF point;
    if (!ParseActPointValues(xv, yv, kMaxActBatchCoordinate, &point, error)) {
      return false;
    }
    out->push_back(point);
  }
  return true;
}

bool ReadOptionalTarget(const base::DictValue& args,
                        ActArgs* out,
                        bool required,
                        std::string* error) {
  if (const std::string* ref = args.FindString("ref")) {
    if (!ValidScreenshotRef(*ref)) {
      *error = "ref must look like e12 or @e12";
      return false;
    }
    out->ref = NormalizeRef(*ref);
  } else if (args.Find("ref")) {
    *error = "ref must be a string";
    return false;
  }
  const base::Value* xv = args.Find("x");
  const base::Value* yv = args.Find("y");
  if ((xv != nullptr) != (yv != nullptr)) {
    *error = "give both x and y";
    return false;
  }
  if (xv) {
    gfx::PointF point;
    if (!ParseActPointValues(xv, yv, 1e6, &point, error)) {
      return false;
    }
    out->point = point;
  }
  if (!out->ref.empty() && out->point.has_value()) {
    *error = "give a ref or a point (x, y), not both";
    return false;
  }
  if (required && out->ref.empty() && !out->point.has_value()) {
    *error = "click needs a ref or a point (x, y)";
    return false;
  }
  return true;
}

bool ValidKeyName(std::string_view key) {
  if (key.empty() || key.size() > kMaxActKeyBytes) {
    return false;
  }
  for (unsigned char c : key) {
    if (c < 0x20 || c == 0x7f) {
      return false;
    }
  }
  return true;
}

bool IsContextMenuKey(std::string_view key,
                      std::string_view code,
                      int modifiers) {
  if (base::EqualsCaseInsensitiveASCII(key, "ContextMenu") ||
      base::EqualsCaseInsensitiveASCII(code, "ContextMenu")) {
    return true;
  }
  return (modifiers & 8) != 0 &&
         (base::EqualsCaseInsensitiveASCII(key, "F10") ||
          base::EqualsCaseInsensitiveASCII(code, "F10"));
}

int WindowsVirtualKeyCode(std::string_view key) {
  if (key == "Enter") return 13;
  if (key == "Tab") return 9;
  if (key == "Backspace") return 8;
  if (key == "Escape") return 27;
  if (key == "Delete") return 46;
  if (key == "ArrowLeft") return 37;
  if (key == "ArrowUp") return 38;
  if (key == "ArrowRight") return 39;
  if (key == "ArrowDown") return 40;
  if (key == "Home") return 36;
  if (key == "End") return 35;
  if (key == "PageUp") return 33;
  if (key == "PageDown") return 34;
  if (key == " ") return 32;
  if (key.size() == 1) {
    const char c = key[0];
    if (c >= 'a' && c <= 'z') return c - 'a' + 65;
    if (c >= 'A' && c <= 'Z') return c;
    if (c >= '0' && c <= '9') return c;
  }
  return 0;
}

}

const char* ActActionName(ActAction action) {
  switch (action) {
    case ActAction::kClick:
      return "click";
    case ActAction::kClickBatch:
      return "clickBatch";
    case ActAction::kType:
      return "type";
    case ActAction::kPress:
      return "press";
    case ActAction::kNavigate:
      return "navigate";
  }
  return "click";
}

const char* ActBatchModeName(ActBatchMode mode) {
  switch (mode) {
    case ActBatchMode::kClick:
      return "click";
    case ActBatchMode::kStroke:
      return "stroke";
  }
  return "click";
}

bool IsSingleUnicodeCodepoint(std::string_view text) {
  if (text.empty() || text.size() > 4) {
    return false;
  }
  const unsigned char b0 = static_cast<unsigned char>(text[0]);
  if (b0 < 0x80) {
    return text.size() == 1 && b0 >= 0x20 && b0 != 0x7f;
  }
  size_t expected = 0;
  uint32_t cp = 0;
  if ((b0 & 0xE0) == 0xC0) {
    expected = 2;
    cp = b0 & 0x1F;
  } else if ((b0 & 0xF0) == 0xE0) {
    expected = 3;
    cp = b0 & 0x0F;
  } else if ((b0 & 0xF8) == 0xF0) {
    expected = 4;
    cp = b0 & 0x07;
  } else {
    return false;
  }
  if (text.size() != expected) {
    return false;
  }
  for (size_t i = 1; i < expected; ++i) {
    const unsigned char bx = static_cast<unsigned char>(text[i]);
    if ((bx & 0xC0) != 0x80) {
      return false;
    }
    cp = (cp << 6) | (bx & 0x3F);
  }
  if ((expected == 2 && cp < 0x80) || (expected == 3 && cp < 0x800) ||
      (expected == 4 && cp < 0x10000) || cp > 0x10FFFF ||
      (cp >= 0xD800 && cp <= 0xDFFF)) {
    return false;
  }
  return true;
}

bool ValidActNavigateUrl(const GURL& url, bool allow_file_pages) {
  if (!url.is_valid()) {
    return false;
  }
  if (url.IsAboutBlank()) {
    return true;
  }
  if (url.SchemeIsHTTPOrHTTPS()) {
    return !url.host().empty() && !url.has_username() && !url.has_password();
  }
  if (url.SchemeIsFile()) {
    return allow_file_pages;
  }
  return false;
}

std::optional<ActArgs> ActArgsFromDict(const base::DictValue& args,
                                       std::string* error) {
  const std::string* action_name = args.FindString("action");
  if (!action_name) {
    *error = "action must be click, clickBatch, type, press or navigate";
    return std::nullopt;
  }
  ActArgs out;
  out.settle_args.timeout = base::Milliseconds(5000);
  out.settle_args.quiet = base::Milliseconds(250);
  if (!ReadStrictBool(args, "allowFilePages", true, &out.allow_file_pages,
                      error)) {
    return std::nullopt;
  }
  out.settle_args.allow_file_pages = out.allow_file_pages;
  if (const base::Value* owner = args.Find("owner")) {
    if (!owner->is_string() ||
        (!owner->GetString().empty() && !ValidCliOwner(owner->GetString()))) {
      *error = "bad owner";
      return std::nullopt;
    }
    out.owner = owner->GetString();
    out.settle_args.owner = out.owner;
  }

  if (*action_name == "click") {
    out.action = ActAction::kClick;
    if (!ReadOptionalTarget(args, &out, true, error) ||
        !ReadStrictBool(args, "force", false, &out.force, error) ||
        !ReadActButton(args, &out.button, error)) {
      return std::nullopt;
    }
    std::optional<int> count;
    std::optional<int> mods;
    if (!ReadStrictInt(args, "clickCount", 1, 3, &count, error) ||
        !ReadStrictInt(args, "modifiers", 0, 15, &mods, error)) {
      return std::nullopt;
    }
    if (count) out.click_count = *count;
    if (mods) out.modifiers = *mods;
  } else if (*action_name == "clickBatch") {
    out.action = ActAction::kClickBatch;
    if (args.Find("ref") || args.Find("x") || args.Find("y")) {
      *error = "clickBatch uses points, not ref or x/y";
      return std::nullopt;
    }
    if (!ReadBatchPoints(args, &out.points, error) ||
        !ReadStrictBool(args, "force", false, &out.force, error) ||
        !ReadActButton(args, &out.button, error)) {
      return std::nullopt;
    }
    if (const base::Value* mv = args.Find("mode")) {
      if (!mv->is_string() ||
          (mv->GetString() != "click" && mv->GetString() != "stroke")) {
        *error = "mode must be click or stroke";
        return std::nullopt;
      }
      out.batch_mode = mv->GetString() == "stroke" ? ActBatchMode::kStroke
                                                   : ActBatchMode::kClick;
    }
    if (out.batch_mode == ActBatchMode::kStroke && out.points.size() < 2) {
      *error = "stroke mode needs at least 2 points";
      return std::nullopt;
    }
    std::optional<int> count;
    std::optional<int> mods;
    std::optional<int> delay;
    if (!ReadStrictInt(args, "clickCount", 1, 3, &count, error) ||
        !ReadStrictInt(args, "modifiers", 0, 15, &mods, error) ||
        !ReadStrictInt(args, "delayMs", 0, kMaxActBatchDelayMs, &delay, error)) {
      return std::nullopt;
    }
    if (count) {
      if (out.batch_mode == ActBatchMode::kStroke && *count != 1) {
        *error = "clickCount must be 1 in stroke mode";
        return std::nullopt;
      }
      out.click_count = *count;
    }
    if (mods) out.modifiers = *mods;
    if (delay) out.delay_ms = *delay;
    if (out.delay_ms > 0 && out.points.size() > 1 &&
        static_cast<int64_t>(out.delay_ms) *
                static_cast<int64_t>(out.points.size() - 1) >
            kMaxActBatchTotalDelayMs) {
      *error = "total batch delay must be at most 30000 ms";
      return std::nullopt;
    }
  } else if (*action_name == "type") {
    out.action = ActAction::kType;
    if (!ReadOptionalTarget(args, &out, false, error) ||
        !ReadStrictBool(args, "clear", false, &out.clear, error) ||
        !ReadStrictBool(args, "submit", false, &out.submit, error) ||
        !ReadStrictBool(args, "force", false, &out.force, error)) {
      return std::nullopt;
    }
    const std::string* text = args.FindString("text");
    if (!text || text->size() > kMaxActTextBytes ||
        text->find('\0') != std::string::npos) {
      *error = "text must be a string of at most 4096 bytes with no NUL";
      return std::nullopt;
    }
    out.text = *text;
  } else if (*action_name == "press") {
    out.action = ActAction::kPress;
    if (!ReadOptionalTarget(args, &out, false, error) ||
        !ReadStrictBool(args, "force", false, &out.force, error)) {
      return std::nullopt;
    }
    const std::string* key = args.FindString("key");
    if (!key || !ValidKeyName(*key)) {
      *error = "key must be a valid key name or character";
      return std::nullopt;
    }
    out.key = *key;
    if (const base::Value* cv = args.Find("code")) {
      if (!cv->is_string() ||
          (!cv->GetString().empty() && !ValidKeyName(cv->GetString()))) {
        *error = "code must be a valid key code";
        return std::nullopt;
      }
      out.code = cv->GetString();
    }
    std::optional<int> mods;
    if (!ReadStrictInt(args, "modifiers", 0, 15, &mods, error)) {
      return std::nullopt;
    }
    if (mods) out.modifiers = *mods;
    if (IsContextMenuKey(out.key, out.code, out.modifiers)) {
      *error =
          "the context menu key opens Ardia's own menu, so tabs.act doesn't "
          "send it";
      return std::nullopt;
    }
  } else if (*action_name == "navigate") {
    out.action = ActAction::kNavigate;
    const std::string* url = args.FindString("url");
    if (!url || url->empty() || url->size() > 8192) {
      *error = "url must be a valid http, https or about:blank URL";
      return std::nullopt;
    }
    const GURL parsed(*url);
    if (!ValidActNavigateUrl(parsed, out.allow_file_pages)) {
      *error = "url scheme or format isn't allowed for navigate";
      return std::nullopt;
    }
    out.url = parsed.spec();
  } else {
    *error = "action must be click, clickBatch, type, press or navigate";
    return std::nullopt;
  }

  if (!ReadStrictBool(args, "settle", true, &out.settle, error) ||
      !ReadStrictBool(args, "observePage", true, &out.observe_page, error) ||
      !ReadStrictBool(args, "interactiveOnly", false, &out.interactive_only,
                      error) ||
      !ReadStrictBool(args, "wholePage", false, &out.whole_page, error) ||
      !ReadStrictBool(args, "occlusion", false, &out.occlusion, error) ||
      !ReadStrictBool(args, "idle", true, &out.settle_args.idle, error) ||
      !ReadStrictBool(args, "frame", true, &out.settle_args.frame, error)) {
    return std::nullopt;
  }

  std::optional<int> timeout_ms;
  std::optional<int> quiet_ms;
  std::optional<int> long_ms;
  std::optional<int> inflight;
  std::optional<int> max_refs;
  std::optional<int> max_text;
  std::optional<int> console_limit;
  std::optional<int> network_limit;
  std::optional<int> max_delta;
  if (!ReadStrictInt(args, "timeoutMs", 100, 60000, &timeout_ms, error) ||
      !ReadStrictInt(args, "quietMs", 0, 5000, &quiet_ms, error) ||
      !ReadStrictInt(args, "longRequestMs", 500, 60000, &long_ms, error) ||
      !ReadStrictInt(args, "maxInflight", 0, 16, &inflight, error) ||
      !ReadStrictInt(args, "maxRefs", 1, 2000, &max_refs, error) ||
      !ReadStrictInt(args, "maxTextBytes", 1024, 512 * 1024, &max_text,
                     error) ||
      !ReadStrictInt(args, "consoleLimit", 1,
                     static_cast<int>(kConsoleDeltaMax), &console_limit,
                     error) ||
      !ReadStrictInt(args, "networkLimit", 1,
                     static_cast<int>(kNetworkDeltaMax), &network_limit,
                     error) ||
      !ReadStrictInt(args, "maxDeltaBytes", 4096,
                     static_cast<int>(kMaxPageDeltaBytes), &max_delta, error)) {
    return std::nullopt;
  }
  if (timeout_ms) out.settle_args.timeout = base::Milliseconds(*timeout_ms);
  if (quiet_ms) out.settle_args.quiet = base::Milliseconds(*quiet_ms);
  if (long_ms) out.settle_args.long_request = base::Milliseconds(*long_ms);
  if (inflight) out.settle_args.max_inflight = *inflight;
  if (max_refs) out.max_refs = static_cast<size_t>(*max_refs);
  if (max_text) out.max_text = static_cast<size_t>(*max_text);
  if (console_limit) out.console_limit = static_cast<size_t>(*console_limit);
  if (network_limit) out.network_limit = static_cast<size_t>(*network_limit);
  if (max_delta) out.max_delta_bytes = static_cast<size_t>(*max_delta);

  if (const base::Value* since = args.Find("sinceGen")) {
    std::optional<uint64_t> parsed = WholeU64(since);
    if (!parsed) {
      *error = "sinceGen must be a non-negative whole number";
      return std::nullopt;
    }
    out.since_gen = *parsed;
  }
  return out;
}

base::DictValue KeyEventParams(std::string_view type,
                               std::string_view key,
                               std::string_view code,
                               int modifiers) {
  base::DictValue params;
  params.Set("type", std::string(type));
  params.Set("key", std::string(key));
  if (!code.empty()) {
    params.Set("code", std::string(code));
  }
  params.Set("modifiers", modifiers);
  const int vk = WindowsVirtualKeyCode(key);
  if (vk > 0) {
    params.Set("windowsVirtualKeyCode", vk);
    params.Set("nativeVirtualKeyCode", vk);
  }
  if (type == "char") {
    if (key == "Enter") {
      params.Set("text", "\r");
      params.Set("unmodifiedText", "\r");
    } else if (IsSingleUnicodeCodepoint(key)) {
      params.Set("text", std::string(key));
      params.Set("unmodifiedText", std::string(key));
    }
  }
  return params;
}

}
