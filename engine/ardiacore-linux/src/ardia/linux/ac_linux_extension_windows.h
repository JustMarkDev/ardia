#ifndef ARDIA_LINUX_AC_LINUX_EXTENSION_WINDOWS_H_
#define ARDIA_LINUX_AC_LINUX_EXTENSION_WINDOWS_H_

#include <cstddef>
#include <cstdint>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "base/memory/raw_ref.h"
#include "base/values.h"
#include "chrome/browser/extensions/ardia_app_windows.h"

class BrowserWindowInterface;
class Profile;

namespace content {
class WebContents;
}

namespace ardiacore::linux_app {

inline constexpr char kExtensionWindowsCapability[] =
    "ArdiaShell.extensionWindows";

class ExtensionWindowsDelegate {
 public:
  virtual bool HostsBrowser(const BrowserWindowInterface* browser) const = 0;
  virtual uint64_t ParentOfBrowser(
      const BrowserWindowInterface* browser) const = 0;
  virtual content::WebContents* TabWithKey(const std::string& key) const = 0;
  virtual std::string KeyOfTab(int tab_id) const = 0;
  virtual std::optional<std::string> DesktopNameOf(Profile* profile) const = 0;
  virtual void EmitToApp(std::string_view topic, base::DictValue payload) = 0;
  virtual BrowserWindowInterface* OpenEmptyPage(uint64_t parent,
                                                Profile* profile) = 0;

 protected:
  ~ExtensionWindowsDelegate() = default;
};

class ExtensionWindows : public extensions::ardia_app_windows::Host {
 public:
  explicit ExtensionWindows(ExtensionWindowsDelegate& delegate);
  ExtensionWindows(const ExtensionWindows&) = delete;
  ExtensionWindows& operator=(const ExtensionWindows&) = delete;
  ~ExtensionWindows() override;

  void Enable();
  std::optional<base::DictValue> HandleWindowOp(const std::string& op,
                                                const base::DictValue& args,
                                                uint64_t app_window);
  void Hosted(BrowserWindowInterface* browser);
  void TabShown(uint64_t app_window, content::WebContents* contents);
  void TabHidden(content::WebContents* contents);
  void KeyBound(const std::string& key);
  void WindowDetached(uint64_t app_window);
  void MembershipChanged();
  void DescribeOffer(base::DictValue& offer, content::WebContents* contents);

  bool Hosts(const BrowserWindowInterface* browser) const override;
  uint64_t ParentOf(const BrowserWindowInterface* browser) const override;
  gfx::Rect BoundsOf(uint64_t app_window) const override;
  bool SendMoveTabs(const std::string& request,
                    const std::vector<int>& tabs,
                    uint64_t app_window,
                    int before_tab) override;
  bool SendCreateWindow(const std::string& request,
                        const std::vector<int>& tabs,
                        const std::vector<std::string>& urls,
                        bool focused,
                        const std::string& state,
                        Profile* profile) override;
  bool SendUpdateWindow(const std::string& request,
                        uint64_t app_window,
                        std::optional<bool> focused,
                        std::optional<std::string> state) override;
  bool SendRemoveWindow(const std::string& request,
                        uint64_t app_window,
                        Profile* profile) override;
  BrowserWindowInterface* OpenEmptyPage(uint64_t app_window,
                                        Profile* profile) override;

 private:
  struct Report {
    std::vector<std::string> keys;
    bool focused = false;
    std::string state;
    std::string active;
    size_t pinned = 0;
  };

  base::DictValue Describe(const base::DictValue& args, uint64_t app_window);
  void Push(uint64_t app_window, std::vector<std::string> done = {});
  std::optional<base::ListValue> KeysOf(const std::vector<int>& tabs) const;

  raw_ref<ExtensionWindowsDelegate> delegate_;
  std::map<uint64_t, Report> reports_;
};

}

#endif
