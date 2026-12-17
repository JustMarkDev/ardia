#include "ardia/desktop/ac_desktop_engine_api.h"

#include <array>
#include <cmath>
#include <cstdint>
#include <limits>
#include <utility>

#include "ardia/desktop/ac_desktop_paths.h"
#include "base/files/file_path.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/profiles/profile.h"
#include "components/input/native_web_keyboard_event.h"
#include "third_party/blink/public/common/input/web_input_event.h"
#include "third_party/blink/public/common/input/web_keyboard_event.h"
#include "ui/events/keycodes/keyboard_codes.h"

namespace ardia::desktop {

namespace {

std::string KeyboardText(
    const std::array<char16_t, blink::WebKeyboardEvent::kTextLengthCap>& text) {
  size_t length = 0;
  while (length < text.size() && text[length] != 0) {
    ++length;
  }
  return base::UTF16ToUTF8(std::u16string_view(text.data(), length));
}

uint32_t KeyModifiersOf(int blink_modifiers) {
  uint32_t result = 0;
  if (blink_modifiers & blink::WebInputEvent::kCapsLockOn) {
    result |= 1u << 16;
  }
  if (blink_modifiers & blink::WebInputEvent::kShiftKey) {
    result |= 1u << 17;
  }
  if (blink_modifiers & blink::WebInputEvent::kControlKey) {
    result |= 1u << 18;
  }
  if (blink_modifiers & blink::WebInputEvent::kAltKey) {
    result |= 1u << 19;
  }
  if (blink_modifiers & blink::WebInputEvent::kMetaKey) {
    result |= 1u << 20;
  }
  if (blink_modifiers & blink::WebInputEvent::kIsKeyPad) {
    result |= 1u << 21;
  }
  return result;
}

}

base::DictValue KeyEventDict(const input::NativeWebKeyboardEvent& event,
                             const char* kind) {
  std::string characters = KeyboardText(event.text);
  std::string unmodified = KeyboardText(event.unmodified_text);
  if (unmodified.empty()) {
    if (event.windows_key_code == ui::VKEY_ESCAPE) {
      unmodified = "\x1b";
    } else {
      unmodified = characters;
    }
  }
  if (characters.empty() && event.windows_key_code == ui::VKEY_ESCAPE) {
    characters = "\x1b";
  }
  base::DictValue key_event;
  key_event.Set("kind", kind);
  key_event.Set("keyCode", event.windows_key_code);
  key_event.Set("characters", std::move(characters));
  key_event.Set("charactersIgnoringModifiers", std::move(unmodified));
  key_event.Set("modifiers", static_cast<int>(KeyModifiersOf(event.GetModifiers())));
  key_event.Set(
      "isRepeat",
      (event.GetModifiers() & blink::WebInputEvent::kIsAutoRepeat) != 0);
  return key_event;
}

std::string SerializeJson(base::ValueView value) {
  return base::WriteJson(value).value_or("{}");
}

base::DictValue OkDict() {
  base::DictValue result;
  result.Set("ok", true);
  return result;
}

base::DictValue ErrorDict(std::string_view message) {
  base::DictValue result;
  result.Set("error", message);
  return result;
}

std::string StringArg(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

std::optional<int> OptionalIntArg(const base::DictValue& args,
                                  std::string_view key) {
  if (std::optional<int> value = args.FindInt(key)) {
    return *value;
  }
  if (std::optional<double> value = args.FindDouble(key)) {
    if (!std::isfinite(*value) || std::trunc(*value) != *value ||
        *value < std::numeric_limits<int>::min() ||
        *value > std::numeric_limits<int>::max()) {
      return std::nullopt;
    }
    return static_cast<int>(*value);
  }
  return std::nullopt;
}

void RunEngineServiceCall(std::string_view name,
                          bool off_the_record,
                          ardia::Secret args,
                          Profile* profile,
                          EngineServiceCall call,
                          EngineServiceError error) {
  if (!profile) {
    std::move(error).Run("profile not loaded");
    return;
  }
  const std::string directory =
      ardia::desktop_paths::Text(profile->GetOriginalProfile()->GetPath());
  if (!off_the_record) {
    std::move(call).Run(name, directory, args.value());
    return;
  }
  std::optional<base::Value> parsed =
      base::JSONReader::Read(args.value(), base::JSON_PARSE_RFC);
  if (!parsed || !parsed->is_dict()) {
    if (parsed) {
      ardia::Cleanse(*parsed);
    }
    std::move(error).Run("bad arguments");
    return;
  }
  parsed->GetDict().Set("offTheRecord", true);
  std::string marked = SerializeJson(parsed->GetDict());
  ardia::Cleanse(*parsed);
  std::move(call).Run(name, directory, marked);
  ardia::Cleanse(marked);
}

}
