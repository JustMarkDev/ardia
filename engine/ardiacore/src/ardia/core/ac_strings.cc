#include "ardia/core/ac_strings.h"

#include <optional>
#include <string_view>

#include "base/auto_reset.h"
#include "base/command_line.h"
#include "base/files/file_path.h"
#include "base/memory/ref_counted_memory.h"
#include "base/no_destructor.h"
#include "chrome/grit/branded_strings.h"
#include "chrome/grit/generated_resources.h"
#include "ui/base/ui_base_switches.h"
#include "ui/gfx/image/image.h"

namespace ardiacore {

namespace {

constexpr char16_t kManageExtensions[] = u"Manage your extensions from the Extensions menu.";

class Strings : public ui::ResourceBundle::Delegate {
 public:
  base::FilePath GetPathForResourcePack(const base::FilePath& pack_path,
                                        ui::ResourceScaleFactor) override {
    return pack_path;
  }
  gfx::Image GetImageNamed(int) override { return gfx::Image(); }
  gfx::Image GetNativeImageNamed(int) override { return gfx::Image(); }
  bool HasDataResource(int) const override { return false; }
  scoped_refptr<base::RefCountedMemory> LoadDataResourceBytes(
      int,
      ui::ResourceScaleFactor) override {
    return nullptr;
  }
  std::optional<std::string> LoadDataResourceString(int) override {
    return std::nullopt;
  }
  bool GetRawDataResource(int,
                          ui::ResourceScaleFactor,
                          std::string_view*) const override {
    return false;
  }

  bool GetLocalizedString(int message_id,
                          std::u16string* value) const override {
    if (message_id == IDS_EXTENSION_INSTALLED_MANAGE_INFO) {
      *value = kManageExtensions;
      return true;
    }
    if (message_id == IDS_ABOUT_VERSION_COPYRIGHT ||
        message_id == IDS_ABOUT_VERSION_COMPANY_NAME) {
      return false;
    }
    static const bool mangled = base::CommandLine::ForCurrentProcess()->HasSwitch(
        switches::kMangleLocalizedStrings);
    thread_local bool reading = false;
    if (mangled || reading || !ui::ResourceBundle::HasSharedInstance()) {
      return false;
    }
    base::AutoReset<bool> inner(&reading, true);
    *value = ui::ResourceBundle::GetSharedInstance().GetLocalizedString(message_id);
    RenameProduct(*value);
    return true;
  }
};

bool Letter(char16_t c) {
  return (c >= u'A' && c <= u'Z') || (c >= u'a' && c <= u'z');
}

}

ui::ResourceBundle::Delegate* ProductStrings() {
  static base::NoDestructor<Strings> strings;
  return strings.get();
}

bool RenameProduct(std::u16string& text) {
  static constexpr std::u16string_view kFroms[] = {u"Chromium", u"Helium"};
  static constexpr std::u16string_view kTo = u"Ardia";
  static constexpr std::u16string_view kCredits[] = {u" Authors", u" open source",
                                                     u"</a> open source"};
  const auto credit = [&](size_t end) {
    const std::u16string_view rest = std::u16string_view(text).substr(end);
    for (std::u16string_view after : kCredits) {
      if (rest.starts_with(after)) {
        return true;
      }
    }
    return false;
  };
  bool renamed = false;
  for (std::u16string_view from : kFroms) {
    for (size_t at = text.find(from); at != std::u16string::npos;
         at = text.find(from, at)) {
      const size_t end = at + from.size();
      if ((at > 0 && Letter(text[at - 1])) ||
          (end < text.size() && Letter(text[end])) || credit(end)) {
        at = end;
        continue;
      }
      text.replace(at, from.size(), kTo);
      at += kTo.size();
      renamed = true;
    }
  }
  return renamed;
}

}
