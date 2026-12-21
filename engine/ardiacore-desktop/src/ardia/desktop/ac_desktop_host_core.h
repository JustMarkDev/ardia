#ifndef ARDIA_DESKTOP_AC_DESKTOP_HOST_CORE_H_
#define ARDIA_DESKTOP_AC_DESKTOP_HOST_CORE_H_

#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <vector>

#include "ardia/desktop/ac_desktop_quit_stall.h"
#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "base/auto_reset.h"
#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/time/time.h"
#include "base/values.h"
#include "chrome/browser/ui/tabs/tab_strip_model_observer.h"
#include "ui/base/window_open_disposition.h"

class Browser;
class BrowserWindowInterface;
class Profile;
class TabStripModel;

namespace base {
class SingleThreadTaskRunner;
}

namespace blink::mojom {
class WindowFeatures;
}

namespace content {
class WebContents;
}

namespace ardia::desktop {

inline constexpr char kDesktopOfferedPrefix[] = "ardiacore:";

class CommittedQuitWatch {
 public:
  CommittedQuitWatch();
  CommittedQuitWatch(const CommittedQuitWatch&) = delete;
  CommittedQuitWatch& operator=(const CommittedQuitWatch&) = delete;
  ~CommittedQuitWatch();

  CommittedQuitState Read(bool host_asks_about_downloads) const;

 private:
  class AnswerCounter;
  uint64_t answered_ = 0;
  std::vector<std::unique_ptr<AnswerCounter>> counters_;
};

struct DesktopOffer {
  base::WeakPtr<content::WebContents> contents;
  uint64_t parent = 0;
  bool heard = false;
  std::string profile_name;
};

struct DesktopOpening {
  raw_ptr<Browser> browser = nullptr;
  bool popup = false;
  base::DictValue bounds;
};

struct DesktopOpenedTab {
  base::DictValue payload;
  bool popup = false;
  bool foreground = false;
  bool foreign = false;
  std::string opener_key;
};

struct DesktopTabGeometry {
  bool window_visible = false;
  int left = 0;
  int top = 0;
  int width = 0;
  int height = 0;
};

struct DesktopHostInfoParams {
  int private_sessions = 0;
  int page_windows = 0;
  bool test_instance = false;
  std::string keyboard_page;
  bool keyboard_may_move = false;
  std::vector<std::string> keyboard_wanted;
};

class DesktopHostCore {
 public:
  DesktopHostCore();
  DesktopHostCore(const DesktopHostCore&) = delete;
  DesktopHostCore& operator=(const DesktopHostCore&) = delete;
  ~DesktopHostCore();

  static Browser* BrowserOf(content::WebContents* contents);
  static std::optional<int> ParseOfferId(std::string_view adopt);

  content::WebContents* FindTab(const std::string& key) const;
  void SetTab(const std::string& key, content::WebContents* contents);
  void TabDestroyed(DesktopTabObserver* observer);

  Browser* CreateHostedBrowser(Profile* profile,
                               TabStripModelObserver* observer);
  void ClearBrowsers();
  bool IsForeignBrowser(Browser* browser) const;
  Browser* ForeignOwnerOf(const TabStripModel* model) const;
  bool OpensLivePage(const content::WebContents* contents) const;

  content::WebContents* FindOfferedInOffers(std::string_view adopt) const;
  content::WebContents* FindOfferedInBrowsers(
      std::string_view adopt,
      const std::vector<Browser*>& hosted_browsers) const;
  void NoteOffer(content::WebContents* contents,
                 uint64_t parent,
                 base::TimeDelta deadline,
                 scoped_refptr<base::SingleThreadTaskRunner> runner = nullptr,
                 std::string profile_name = {});
  std::string OfferProfileName(int tab_id) const;
  void ExpireOffer(int tab_id);
  void MarkOfferHeard(content::WebContents* contents);
  void EraseOffer(int tab_id);
  void CloseOffered(content::WebContents* contents);
  base::DictValue DiscardOffered(content::WebContents* contents);
  std::vector<base::WeakPtr<content::WebContents>> OffersForParent(
      uint64_t parent) const;

  bool OpenAsOffer(BrowserWindowInterface* browser,
                   WindowOpenDisposition disposition,
                   const blink::mojom::WindowFeatures& features,
                   bool is_hosted);
  void OfferInserted();

  bool MoveTab(content::WebContents* contents,
               Browser* from,
               Browser* target,
               base::OnceClosure hide_if_shown);
  content::WebContents* OpenNewTab(
      Browser* browser,
      const std::string& key,
      const std::string& url,
      const std::string& container,
      base::OnceCallback<DesktopTabObserver*(content::WebContents*,
                                             std::string)> attach_tab,
      std::string* error_out);
  base::DictValue CloseTab(
      const std::string& key,
      bool allow_before_unload,
      base::OnceCallback<void(Browser*)> hide_if_shown);
  void DeleteClosedTab(content::WebContents* contents);

  void CloseBrowsersOfProfile(
      Profile* profile,
      base::RepeatingCallback<void(Browser*)> close_browser);
  void ForceCloseBrowser(Browser* browser);

  DesktopOpenedTab BuildOpenedTab(Browser* browser,
                                  TabStripModel* model,
                                  content::WebContents* contents,
                                  int index,
                                  bool foreground,
                                  uint64_t parent,
                                  const std::string& profile_name);
  base::DictValue BuildHostInfo(const DesktopHostInfoParams& params) const;
  base::DictValue BuildListTabs(
      base::RepeatingCallback<int(Profile*)> session_number,
      base::RepeatingCallback<bool(Browser*, const std::string&)> is_shown,
      base::RepeatingCallback<DesktopTabGeometry(Browser*)> geometry) const;

  void ReplaceTabContents(
      content::WebContents* old_contents,
      content::WebContents* new_contents,
      bool shown_in_browser,
      DesktopTabObserverDelegate delegate,
      base::OnceCallback<void(content::WebContents*, bool)> sync_visibility);
  bool HandleBrowserCreated(BrowserWindowInterface* browser,
                            TabStripModelObserver* observer);
  void HandleBrowserClosed(BrowserWindowInterface* browser);
  void HandleTabRemoved(
      Browser* browser,
      const TabStripModelChange::Remove& remove,
      base::RepeatingCallback<void(Browser*, const std::string&)> hide_if_shown);

  bool creating_browser() const { return creating_browser_; }
  base::AutoReset<bool> ScopedCreatingTab();
  bool creating_tab() const { return creating_tab_; }
  bool moving_tab() const { return moving_tab_; }
  const std::set<Browser*>& foreign_browsers() const { return foreign_; }
  const std::set<Browser*>& popup_browsers() const { return popup_browsers_; }
  const std::map<int, DesktopOffer>& offers() const { return offers_; }
  const std::map<std::string, raw_ptr<content::WebContents>>& tabs() const {
    return tabs_;
  }

 private:
  std::map<std::string, raw_ptr<content::WebContents>> tabs_;
  std::map<int, DesktopOffer> offers_;
  std::set<Browser*> foreign_;
  std::set<Browser*> popup_browsers_;
  DesktopOpening opening_;
  bool creating_browser_ = false;
  bool creating_tab_ = false;
  bool moving_tab_ = false;
  raw_ptr<content::WebContents> closing_tab_by_host_ = nullptr;
  base::WeakPtrFactory<DesktopHostCore> weak_factory_{this};
};

}

#endif
