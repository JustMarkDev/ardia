#include <cstdio>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "prelude.h"

namespace helium_before {
#include "before.inc"
}

namespace ardia_after {
#include "after.inc"
}

namespace service_common {

using SpellcheckURLFn = GURL (*)(const PrefService&);

class HunspellObserver {
 public:
  virtual ~HunspellObserver() = default;
  virtual void OnHunspellDictionaryInitialized(const std::string& language) {}
  virtual void OnHunspellDictionaryDownloadBegin(const std::string& language) {}
  virtual void OnHunspellDictionaryDownloadSuccess(
      const std::string& language) {}
  virtual void OnHunspellDictionaryDownloadFailure(
      const std::string& language) {}
};

class SpellcheckCustomDictionary {
 public:
  void AddObserver(const void* observer) {
    CHECK(!HasObserver(observer));
    observers_.push_back(observer);
  }

  void RemoveObserver(const void* observer) {
    const std::size_t removed = std::erase(observers_, observer);
    CHECK(removed == 1);
  }

  bool HasObserver(const void* observer) const {
    for (const void* entry : observers_) {
      if (entry == observer) {
        return true;
      }
    }
    return false;
  }

 private:
  std::vector<const void*> observers_;
};

class FakeHunspellDictionary {
 public:
  FakeHunspellDictionary(std::string language,
                         std::string platform_spellcheck_language,
                         content::BrowserContext* browser_context,
                         HunspellObserver* observer,
                         SpellcheckURLFn url_fn)
      : language_(std::move(language)),
        platform_spellcheck_language_(std::move(platform_spellcheck_language)),
        browser_context_(browser_context),
        url_fn_(url_fn) {
    (void)platform_spellcheck_language_;
    (void)observer;
  }

  ~FakeHunspellDictionary() { *alive_ = false; }

  void AddObserver(HunspellObserver* observer) {
    CHECK(!HasObserver(observer));
    observers_.push_back(observer);
  }

  void RemoveObserver(HunspellObserver* observer) {
    const std::size_t removed = std::erase(observers_, observer);
    CHECK(removed == 1);
  }

  bool HasObserver(const HunspellObserver* observer) const {
    for (const HunspellObserver* entry : observers_) {
      if (entry == observer) {
        return true;
      }
    }
    return false;
  }

  int observer_count() const { return static_cast<int>(observers_.size()); }

  void Load() {
    ++load_calls_;
    bdict_file_ = language_ + "-10-2.bdic";
    if (browser_context_ && browser_context_->defer_disk_check) {
      std::shared_ptr<bool> alive = alive_;
      browser_context_->pending_disk_checks.push_back([this, alive]() {
        if (!*alive) {
          return;
        }
        CompleteDiskCheck();
      });
      return;
    }
    CompleteDiskCheck();
  }

  void RetryDownloadDictionary(content::BrowserContext* browser_context) {
    if (file_valid_ || bdict_file_.empty()) {
      std::abort();
    }
    ++retry_calls_;
    browser_context_ = browser_context;
    DownloadDictionary(GetDictionaryURL());
  }

  bool IsReady() const { return file_valid_; }
  bool IsDownloadInProgress() { return download_status_ == DOWNLOAD_IN_PROGRESS; }
  bool IsDownloadFailure() { return download_status_ == DOWNLOAD_FAILED; }
  const std::string& GetLanguage() const { return language_; }
  int load_calls() const { return load_calls_; }
  int retry_calls() const { return retry_calls_; }

 protected:
  const std::shared_ptr<bool>& alive() const { return alive_; }

 private:
  enum DownloadStatus {
    DOWNLOAD_NONE,
    DOWNLOAD_IN_PROGRESS,
    DOWNLOAD_FAILED,
  };

  void NotifyObservers(void (HunspellObserver::*method)(const std::string&)) {
    const std::vector<HunspellObserver*> snapshot = observers_;
    for (HunspellObserver* observer : snapshot) {
      (observer->*method)(language_);
    }
  }

  GURL GetDictionaryURL() const {
    if (!browser_context_ || !browser_context_->prefs) {
      return GURL("https://failed-getting-spellcheck.qjz9zk/");
    }
    return url_fn_(*browser_context_->prefs).Resolve(bdict_file_);
  }

  void CompleteDiskCheck() {
    if (browser_context_ && browser_context_->disk_files.contains(bdict_file_)) {
      file_valid_ = true;
      download_status_ = DOWNLOAD_NONE;
      NotifyObservers(&HunspellObserver::OnHunspellDictionaryInitialized);
      return;
    }
    if (browser_context_) {
      DownloadDictionary(GetDictionaryURL());
      return;
    }
    NotifyObservers(&HunspellObserver::OnHunspellDictionaryInitialized);
  }

  void DownloadDictionary(GURL url) {
    content::BrowserContext* context = browser_context_;
    browser_context_ = nullptr;
    download_status_ = DOWNLOAD_IN_PROGRESS;
    NotifyObservers(&HunspellObserver::OnHunspellDictionaryDownloadBegin);
    context->downloads.push_back(url.spec());
    if (context->defer_downloads) {
      std::shared_ptr<bool> alive = alive_;
      context->pending_downloads.push_back([this, alive, context, url]() {
        if (!*alive) {
          return;
        }
        CompleteDownload(context, url);
      });
      return;
    }
    CompleteDownload(context, url);
  }

  void CompleteDownload(content::BrowserContext* context, const GURL& url) {
    const bool allowed_host =
        url.spec().starts_with("https://redirector.gvt1.com/edgedl/chrome/dict/");
    if (allowed_host && context->online) {
      context->disk_files.insert(bdict_file_);
      download_status_ = DOWNLOAD_NONE;
      NotifyObservers(&HunspellObserver::OnHunspellDictionaryDownloadSuccess);
      file_valid_ = true;
      NotifyObservers(&HunspellObserver::OnHunspellDictionaryInitialized);
    } else {
      download_status_ = DOWNLOAD_FAILED;
      NotifyObservers(&HunspellObserver::OnHunspellDictionaryDownloadFailure);
    }
  }

  std::string language_;
  std::string platform_spellcheck_language_;
  std::string bdict_file_;
  content::BrowserContext* browser_context_ = nullptr;
  std::vector<HunspellObserver*> observers_;
  SpellcheckURLFn url_fn_;
  std::shared_ptr<bool> alive_ = std::make_shared<bool>(true);
  DownloadStatus download_status_ = DOWNLOAD_NONE;
  bool file_valid_ = false;
  int load_calls_ = 0;
  int retry_calls_ = 0;
};

}

namespace service_before {

class SpellcheckService;

class SpellcheckHunspellDictionary
    : public service_common::FakeHunspellDictionary {
 public:
  SpellcheckHunspellDictionary(std::string language,
                               std::string platform_spellcheck_language,
                               content::BrowserContext* browser_context,
                               service_common::HunspellObserver* observer)
      : FakeHunspellDictionary(std::move(language),
                               std::move(platform_spellcheck_language),
                               browser_context,
                               observer,
                               &ardia_after::GetSpellcheckURL) {}
};

class SpellcheckService : public service_common::HunspellObserver {
 public:
  explicit SpellcheckService(content::BrowserContext* context)
      : context_(context) {
    PrefService* prefs = user_prefs::UserPrefs::Get(context_);
    pref_change_registrar_.Init(prefs);
    pref_change_registrar_.Add(
        spellcheck::prefs::kSpellCheckDictionaries,
        base::BindRepeating(&SpellcheckService::LoadDictionaries,
                            base::Unretained(this)));
    RegisterEnableObserverForTest();
    LoadDictionaries();
  }

  ~SpellcheckService() override;

  const std::vector<std::unique_ptr<SpellcheckHunspellDictionary>>&
  GetHunspellDictionaries() const {
    return hunspell_dictionaries_;
  }

  void OnHunspellDictionaryInitialized(const std::string& language) override {
    (void)language;
    InitForAllRenderers();
  }

  int init_calls() const { return init_calls_; }
  int last_ready_count() const { return last_ready_count_; }

 private:
  void RegisterEnableObserverForTest();
  void LoadDictionaries();

  void InitForAllRenderers() {
    ++init_calls_;
    last_ready_count_ = 0;
    if (pref_change_registrar_.prefs()->GetBoolean(
            spellcheck::prefs::kSpellCheckEnable)) {
      for (const auto& dictionary : hunspell_dictionaries_) {
        if (dictionary->IsReady()) {
          ++last_ready_count_;
        }
      }
    }
  }

  PrefChangeRegistrar pref_change_registrar_;
  raw_ptr<content::BrowserContext> context_;
  std::vector<std::unique_ptr<SpellcheckHunspellDictionary>>
      hunspell_dictionaries_;
  bool dictionaries_loaded_ = false;
  int init_calls_ = 0;
  int last_ready_count_ = 0;
};

#include "service_before.inc"

}

namespace service_after {

class SpellcheckService;

class SpellcheckHunspellDictionary
    : public service_common::FakeHunspellDictionary {
 public:
  SpellcheckHunspellDictionary(std::string language,
                               std::string platform_spellcheck_language,
                               content::BrowserContext* browser_context,
                               service_common::HunspellObserver* observer)
      : FakeHunspellDictionary(std::move(language),
                               std::move(platform_spellcheck_language),
                               browser_context,
                               observer,
                               &ardia_after::GetSpellcheckURL) {}

  base::WeakPtr<SpellcheckHunspellDictionary> AsWeakPtr() {
    return base::WeakPtr<SpellcheckHunspellDictionary>(this, alive());
  }
};

class SpellcheckService : public service_common::HunspellObserver {
 public:
  explicit SpellcheckService(content::BrowserContext* context)
      : context_(context) {
    context_->spellcheck_service = this;
    PrefService* prefs = user_prefs::UserPrefs::Get(context_);
    pref_change_registrar_.Init(prefs);
    pref_change_registrar_.Add(
        spellcheck::prefs::kSpellCheckDictionaries,
        base::BindRepeating(&SpellcheckService::LoadDictionaries,
                            base::Unretained(this)));
    RegisterEnableObserverForTest();
    LoadDictionaries();
  }

  ~SpellcheckService() override;

  const std::vector<std::unique_ptr<SpellcheckHunspellDictionary>>&
  GetHunspellDictionaries() const {
    return hunspell_dictionaries_;
  }

  service_common::SpellcheckCustomDictionary* GetCustomDictionary() {
    return &custom_dictionary_;
  }

  void OnHunspellDictionaryInitialized(const std::string& language) override {
    (void)language;
    InitForAllRenderers();
  }

  int init_calls() const { return init_calls_; }
  int last_ready_count() const { return last_ready_count_; }

 private:
  void RegisterEnableObserverForTest();
  void LoadDictionaries();

  void InitForAllRenderers() {
    ++init_calls_;
    last_ready_count_ = 0;
    if (pref_change_registrar_.prefs()->GetBoolean(
            spellcheck::prefs::kSpellCheckEnable)) {
      for (const auto& dictionary : hunspell_dictionaries_) {
        if (dictionary->IsReady()) {
          ++last_ready_count_;
        }
      }
    }
  }

  PrefChangeRegistrar pref_change_registrar_;
  raw_ptr<content::BrowserContext> context_;
  service_common::SpellcheckCustomDictionary custom_dictionary_;
  std::vector<std::unique_ptr<SpellcheckHunspellDictionary>>
      hunspell_dictionaries_;
  bool dictionaries_loaded_ = false;
  int init_calls_ = 0;
  int last_ready_count_ = 0;
};

#include "service_after.inc"

}

namespace delegate_common {

namespace language_settings_private {

struct SpellcheckDictionaryStatus {
  std::string language_code;
  bool is_ready = false;
  bool is_downloading = false;
  bool download_failed = false;
};

struct OnSpellcheckDictionariesChanged {
  static constexpr char kEventName[] =
      "languageSettingsPrivate.onSpellcheckDictionariesChanged";
};

struct OnCustomDictionaryChanged {
  static constexpr char kEventName[] =
      "languageSettingsPrivate.onCustomDictionaryChanged";
};

}

class EventRouter {
 public:
  static EventRouter* Get(content::BrowserContext* context) {
    return static_cast<EventRouter*>(context->event_router);
  }

  void SetListener(const std::string& event_name, bool active) {
    if (active) {
      listeners_.insert(event_name);
    } else {
      listeners_.erase(event_name);
    }
  }

  bool HasEventListener(const std::string& event_name) const {
    return listeners_.contains(event_name);
  }

  void RecordBroadcast(
      std::vector<language_settings_private::SpellcheckDictionaryStatus>
          statuses) {
    broadcasts_.push_back(std::move(statuses));
  }

  const std::vector<
      std::vector<language_settings_private::SpellcheckDictionaryStatus>>&
  broadcasts() const {
    return broadcasts_;
  }

 private:
  std::set<std::string> listeners_;
  std::vector<
      std::vector<language_settings_private::SpellcheckDictionaryStatus>>
      broadcasts_;
};

struct SpellcheckServiceFactory {
  static service_after::SpellcheckService* GetForContext(
      content::BrowserContext* context) {
    return static_cast<service_after::SpellcheckService*>(
        context->spellcheck_service);
  }
};

}

namespace delegate_before {

using delegate_common::EventRouter;
using delegate_common::SpellcheckServiceFactory;
using service_after::SpellcheckHunspellDictionary;
using service_after::SpellcheckService;
using service_common::SpellcheckCustomDictionary;
namespace language_settings_private =
    delegate_common::language_settings_private;

class LanguageSettingsPrivateDelegate
    : public service_common::HunspellObserver {
 public:
  explicit LanguageSettingsPrivateDelegate(content::BrowserContext* context)
      : custom_dictionary_(nullptr),
        context_(context),
        listening_spellcheck_(false) {
    pref_change_registrar_.Init(user_prefs::UserPrefs::Get(context_));
    StartOrStopListeningForSpellcheckChanges();
  }

  ~LanguageSettingsPrivateDelegate() override {
    if (listening_spellcheck_) {
      RemoveDictionaryObservers();
      listening_spellcheck_ = false;
    }
    pref_change_registrar_.RemoveAll();
  }

  std::vector<language_settings_private::SpellcheckDictionaryStatus>
  GetHunspellDictionaryStatuses();
  void RetryDownloadHunspellDictionary(const std::string& language);

  void OnSpellcheckListenerChanged() {
    StartOrStopListeningForSpellcheckChanges();
  }

  bool listening_spellcheck() const { return listening_spellcheck_; }
  const PrefChangeRegistrar& pref_change_registrar() const {
    return pref_change_registrar_;
  }

  void OnHunspellDictionaryInitialized(const std::string& language) override;
  void OnHunspellDictionaryDownloadBegin(const std::string& language) override;
  void OnHunspellDictionaryDownloadSuccess(
      const std::string& language) override;
  void OnHunspellDictionaryDownloadFailure(
      const std::string& language) override;

 private:
  using WeakDictionaries =
      std::vector<base::WeakPtr<SpellcheckHunspellDictionary>>;

  void RefreshDictionaries(bool was_listening, bool should_listen);
  const WeakDictionaries& GetHunspellDictionaries();
  void StartOrStopListeningForSpellcheckChanges();
  void OnSpellcheckDictionariesChanged();
  void BroadcastDictionariesChangedEvent() {
    EventRouter::Get(context_)->RecordBroadcast(
        GetHunspellDictionaryStatuses());
  }
  void RemoveDictionaryObservers();

  WeakDictionaries hunspell_dictionaries_;
  raw_ptr<SpellcheckCustomDictionary> custom_dictionary_;
  raw_ptr<content::BrowserContext> context_;
  bool listening_spellcheck_;
  PrefChangeRegistrar pref_change_registrar_;
};

#include "delegate_before.inc"

}

namespace delegate_after {

using delegate_common::EventRouter;
using delegate_common::SpellcheckServiceFactory;
using service_after::SpellcheckHunspellDictionary;
using service_after::SpellcheckService;
using service_common::SpellcheckCustomDictionary;
namespace language_settings_private =
    delegate_common::language_settings_private;

class LanguageSettingsPrivateDelegate
    : public service_common::HunspellObserver {
 public:
  explicit LanguageSettingsPrivateDelegate(content::BrowserContext* context)
      : custom_dictionary_(nullptr),
        context_(context),
        listening_spellcheck_(false) {
    pref_change_registrar_.Init(user_prefs::UserPrefs::Get(context_));
    StartOrStopListeningForSpellcheckChanges();
  }

  ~LanguageSettingsPrivateDelegate() override {
    if (listening_spellcheck_) {
      RemoveDictionaryObservers();
      listening_spellcheck_ = false;
    }
    pref_change_registrar_.RemoveAll();
  }

  std::vector<language_settings_private::SpellcheckDictionaryStatus>
  GetHunspellDictionaryStatuses();
  void RetryDownloadHunspellDictionary(const std::string& language);

  void OnSpellcheckListenerChanged() {
    StartOrStopListeningForSpellcheckChanges();
  }

  bool listening_spellcheck() const { return listening_spellcheck_; }
  const PrefChangeRegistrar& pref_change_registrar() const {
    return pref_change_registrar_;
  }

  void OnHunspellDictionaryInitialized(const std::string& language) override;
  void OnHunspellDictionaryDownloadBegin(const std::string& language) override;
  void OnHunspellDictionaryDownloadSuccess(
      const std::string& language) override;
  void OnHunspellDictionaryDownloadFailure(
      const std::string& language) override;

 private:
  using WeakDictionaries =
      std::vector<base::WeakPtr<SpellcheckHunspellDictionary>>;

  void RefreshDictionaries(bool was_listening, bool should_listen);
  const WeakDictionaries& GetHunspellDictionaries();
  void StartOrStopListeningForSpellcheckChanges();
  void OnSpellcheckDictionariesChanged();
  void BroadcastDictionariesChangedEvent() {
    EventRouter::Get(context_)->RecordBroadcast(
        GetHunspellDictionaryStatuses());
  }
  void RemoveDictionaryObservers();

  WeakDictionaries hunspell_dictionaries_;
  raw_ptr<SpellcheckCustomDictionary> custom_dictionary_;
  raw_ptr<content::BrowserContext> context_;
  bool listening_spellcheck_;
  PrefChangeRegistrar pref_change_registrar_;
};

#include "delegate_after.inc"

}

namespace {

int checks = 0;
int failures = 0;

void ExpectEq(const std::string& got,
              const std::string& want,
              const char* label) {
  ++checks;
  if (got == want) {
    return;
  }
  ++failures;
  std::printf("FAIL %s: got %s, want %s\n", label, got.c_str(), want.c_str());
}

void ExpectBool(bool got, bool want, const char* label) {
  ++checks;
  if (got == want) {
    return;
  }
  ++failures;
  std::printf("FAIL %s: got %s, want %s\n", label, got ? "true" : "false",
              want ? "true" : "false");
}

void ExpectInt(int got, int want, const char* label) {
  ++checks;
  if (got == want) {
    return;
  }
  ++failures;
  std::printf("FAIL %s: got %d, want %d\n", label, got, want);
}

std::string DownloadAt(const content::BrowserContext& context,
                       std::size_t index) {
  return index < context.downloads.size() ? context.downloads[index]
                                          : std::string("<missing>");
}

void ExpectBroadcastStatus(const delegate_common::EventRouter& router,
                           std::size_t index,
                           const std::string& language,
                           bool is_ready,
                           bool is_downloading,
                           bool download_failed,
                           const char* label) {
  if (index >= router.broadcasts().size()) {
    ++checks;
    ++failures;
    std::printf("FAIL %s: missing broadcast index %zu (have %zu)\n", label,
                index, router.broadcasts().size());
    return;
  }
  const auto& statuses = router.broadcasts()[index];
  ExpectInt(static_cast<int>(statuses.size()), 1, label);
  if (statuses.empty()) {
    return;
  }
  ExpectEq(statuses[0].language_code, language, label);
  ExpectBool(statuses[0].is_ready, is_ready, label);
  ExpectBool(statuses[0].is_downloading, is_downloading, label);
  ExpectBool(statuses[0].download_failed, download_failed, label);
}

}

int main() {
  {
    PrefService prefs;
    prefs.SetBoolean("browser.enable_spellchecking", true);
    prefs.SetBoolean(prefs::kHeliumServicesEnabled, false);
    prefs.SetBoolean(prefs::kHeliumServicesConsented, false);
    prefs.SetBoolean(prefs::kHeliumSpellcheckEnabled, false);
    prefs.SetString(prefs::kHeliumServicesOrigin, "https://override.example");

    ExpectEq(
        helium_before::GetSpellcheckURL(prefs).Resolve("en-US-10-2.bdic").spec(),
        "https://services-disabled.qjz9zk/en-US-10-2.bdic",
        "reverted GetSpellcheckURL stays unresolvable when spellcheck enabled");
    ExpectEq(
        ardia_after::GetSpellcheckURL(prefs).spec(),
        "https://redirector.gvt1.com/edgedl/chrome/dict/",
        "patched GetSpellcheckURL returns Chromium dictionary base URL");
    ExpectEq(
        ardia_after::GetSpellcheckURL(prefs).Resolve("en-US-10-2.bdic").spec(),
        "https://redirector.gvt1.com/edgedl/chrome/dict/en-US-10-2.bdic",
        "patched GetSpellcheckURL resolves en-US bdic");
    ExpectEq(
        ardia_after::GetSpellcheckURL(prefs).Resolve("pt-BR-3-1.bdic").spec(),
        "https://redirector.gvt1.com/edgedl/chrome/dict/pt-BR-3-1.bdic",
        "patched GetSpellcheckURL resolves pt-BR bdic");
  }

  {
    PrefService prefs;
    prefs.SetBoolean("browser.enable_spellchecking", false);
    prefs.SetBoolean(prefs::kHeliumServicesEnabled, true);
    prefs.SetBoolean(prefs::kHeliumServicesConsented, true);
    prefs.SetBoolean(prefs::kHeliumSpellcheckEnabled, true);

    ExpectBool(ardia_after::ShouldAccessServices(prefs), false,
               "ShouldAccessServices stays false");
    ExpectBool(ardia_after::ShouldAccessDictionaryService(prefs), false,
               "ShouldAccessDictionaryService is false when spellcheck off");
    ExpectEq(
        ardia_after::GetSpellcheckURL(prefs).spec(),
        "https://services-disabled.qjz9zk",
        "patched GetSpellcheckURL returns dummy URL when spellcheck disabled");
  }

  {
    PrefService prefs;
    ExpectBool(ardia_after::ShouldAccessDictionaryService(prefs), false,
               "ShouldAccessDictionaryService is false when pref unregistered");
    ExpectEq(
        ardia_after::GetSpellcheckURL(prefs).spec(),
        "https://services-disabled.qjz9zk",
        "patched GetSpellcheckURL returns dummy URL when pref unregistered");

    prefs.SetInt("browser.enable_spellchecking", 1);
    ExpectBool(ardia_after::ShouldAccessDictionaryService(prefs), false,
               "ShouldAccessDictionaryService is false on non-bool pref");
  }

  {
    PrefService prefs;
    prefs.SetBoolean("browser.enable_spellchecking", true);
    prefs.SetBoolean(prefs::kHeliumServicesEnabled, true);
    prefs.SetBoolean(prefs::kHeliumServicesConsented, true);
    prefs.SetBoolean(prefs::kHeliumSpellcheckEnabled, true);

    ExpectBool(helium_before::ShouldAccessServices(prefs), false,
               "reverted ShouldAccessServices is false");
    ExpectEq(
        helium_before::GetSpellcheckURL(prefs).spec(),
        "https://services-disabled.qjz9zk",
        "reverted GetSpellcheckURL stays disabled even with Helium prefs true");
    ExpectBool(ardia_after::ShouldAccessServices(prefs), false,
               "patched ShouldAccessServices stays false");
    ExpectBool(ardia_after::ShouldAccessDictionaryService(prefs), true,
               "patched ShouldAccessDictionaryService is true when enabled");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;

    service_before::SpellcheckService service(&context);
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "reverted service attempts dummy download at disabled startup");
    ExpectEq(context.downloads[0],
             "https://services-disabled.qjz9zk/en-US-10-2.bdic",
             "reverted service hits dummy URL while disabled");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadFailure(), true,
               "reverted service marks dictionary failed while disabled");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "reverted service never retries when re-enabled with unchanged list");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), false,
               "reverted service leaves dictionary unavailable after re-enable");
    ExpectInt(service.last_ready_count(), 0,
              "reverted service initializes renderers with zero ready dictionaries");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;

    service_after::SpellcheckService service(&context);
    ExpectInt(static_cast<int>(context.downloads.size()), 0,
              "patched service skips downloads at disabled startup");
    ExpectInt(service.GetHunspellDictionaries()[0]->load_calls(), 0,
              "patched service defers Load while disabled");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadFailure(), false,
               "patched service does not mark dictionary failed while disabled");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "patched service downloads once when enabled with unchanged list");
    ExpectEq(context.downloads[0],
             "https://redirector.gvt1.com/edgedl/chrome/dict/en-US-10-2.bdic",
             "patched service fetches real Chromium dictionary URL on enable");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), true,
               "patched service marks dictionary ready after enable");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadFailure(), false,
               "patched service clears download failure after enable");
    ExpectInt(service.last_ready_count(), 1,
              "patched service delivers ready dictionary to renderers");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "toggling an already-ready dictionary does not re-download");
    ExpectInt(service.GetHunspellDictionaries()[0]->load_calls(), 1,
              "toggling an already-ready dictionary does not re-load");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries,
                  {"en-US", "pt-BR"});
    content::BrowserContext context;
    context.prefs = &prefs;
    context.disk_files.insert("en-US-10-2.bdic");

    service_after::SpellcheckService service(&context);
    ExpectInt(static_cast<int>(context.downloads.size()), 0,
              "multi-language disabled startup triggers no downloads");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "multi-language enable downloads only missing dictionary");
    ExpectEq(context.downloads[0],
             "https://redirector.gvt1.com/edgedl/chrome/dict/pt-BR-10-2.bdic",
             "multi-language enable downloads missing pt-BR dictionary");
    ExpectInt(service.last_ready_count(), 2,
              "multi-language enable delivers both dictionaries to renderers");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;
    context.online = false;

    service_after::SpellcheckService service(&context);
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "offline enabled startup attempts dictionary download");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadFailure(), true,
               "offline download marks dictionary failed");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    context.online = true;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(context.downloads.size()), 2,
              "re-enabling retries previously failed dictionary");
    ExpectInt(service.GetHunspellDictionaries()[0]->retry_calls(), 1,
              "re-enabling uses RetryDownloadDictionary for failed dictionary");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), true,
               "retried dictionary becomes ready once online");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;
    context.defer_disk_check = true;
    context.defer_downloads = true;

    service_before::SpellcheckService service(&context);
    ExpectInt(static_cast<int>(context.pending_disk_checks.size()), 1,
              "reverted service queues async disk check at enabled startup");
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    context.RunPendingDiskChecks();
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "reverted service starts dummy download when disk check finishes while disabled");
    ExpectEq(DownloadAt(context, 0),
             "https://services-disabled.qjz9zk/en-US-10-2.bdic",
             "reverted service hits dummy URL after disabling mid-disk-check");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadInProgress(), true,
               "reverted service leaves dummy download in progress");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    context.RunPendingDownloads();
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "reverted service does not retry when re-enabled before dummy failure");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), false,
               "reverted service leaves dictionary unavailable after mid-disk-check race");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadFailure(), true,
               "reverted service ends in download failure after mid-disk-check race");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;
    context.defer_disk_check = true;
    context.defer_downloads = true;

    service_after::SpellcheckService service(&context);
    ExpectInt(service.GetHunspellDictionaries()[0]->load_calls(), 1,
              "enabled startup calls Load once while disk check is in flight");
    ExpectInt(static_cast<int>(context.pending_disk_checks.size()), 1,
              "enabled startup queues deferred disk check");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    context.RunPendingDiskChecks();
    ExpectInt(static_cast<int>(context.downloads.size()), 0,
              "completing deferred disk check while disabled starts zero requests");
    ExpectInt(static_cast<int>(context.pending_downloads.size()), 0,
              "completing deferred disk check while disabled queues zero downloads");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadInProgress(), false,
               "deferred disk check completion while disabled leaves no download in progress");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadFailure(), false,
               "deferred disk check completion while disabled marks no failure");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(service.GetHunspellDictionaries()[0]->load_calls(), 1,
              "re-enabling after cancelling deferred disk check loads fresh dictionary once");
    context.RunPendingDiskChecks();
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "re-enabling after deferred disk check starts one real download");
    ExpectEq(DownloadAt(context, 0),
             "https://redirector.gvt1.com/edgedl/chrome/dict/en-US-10-2.bdic",
             "re-enabling after deferred disk check uses Chromium dictionary URL");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadInProgress(), true,
               "re-enabled download is in progress before completion");

    context.RunPendingDownloads();
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), true,
               "re-enabled dictionary becomes ready after download completes");
    ExpectInt(service.last_ready_count(), 1,
              "re-enabled dictionary is delivered to renderers");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;
    context.defer_disk_check = true;

    service_after::SpellcheckService service(&context);
    ExpectInt(service.GetHunspellDictionaries()[0]->load_calls(), 1,
              "enabled startup calls Load once before rapid toggle");
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(service.GetHunspellDictionaries()[0]->load_calls(), 1,
              "rapid toggle while disk check is in flight does not double-load");
    context.RunPendingDiskChecks();
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "rapid toggle cancels stale disk check so only one download runs");
    ExpectEq(DownloadAt(context, 0),
             "https://redirector.gvt1.com/edgedl/chrome/dict/en-US-10-2.bdic",
             "rapid toggle downloads from real Chromium dictionary URL");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), true,
               "rapid toggle completes with dictionary ready");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;
    context.defer_downloads = true;

    service_after::SpellcheckService service(&context);
    ExpectInt(static_cast<int>(context.downloads.size()), 1,
              "enabled startup starts async download");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadInProgress(), true,
               "download stays in progress before completion");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadInProgress(), false,
               "disabling cancels in-progress download");
    context.RunPendingDownloads();
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), false,
               "stale download callback after disable is ignored");

    context.defer_downloads = false;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(context.downloads.size()), 2,
              "re-enabling after cancelled in-progress download starts fresh download");
    ExpectEq(DownloadAt(context, 1),
             "https://redirector.gvt1.com/edgedl/chrome/dict/en-US-10-2.bdic",
             "fresh download after cancel uses real Chromium dictionary URL");
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), true,
               "dictionary becomes ready after re-enabling cancelled download");
    ExpectInt(service.last_ready_count(), 1,
              "renderers receive ready dictionary after cancelled download recovers");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;

    service_after::SpellcheckService service(&context);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US", "fr"});
    ExpectInt(static_cast<int>(context.downloads.size()), 0,
              "changing languages while disabled triggers no downloads");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(context.downloads.size()), 2,
              "enabling downloads all updated languages");
    ExpectInt(service.last_ready_count(), 2,
              "enabling marks all updated languages ready");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    content::BrowserContext context;
    context.prefs = &prefs;

    auto service = std::make_unique<service_after::SpellcheckService>(&context);
    ExpectBool(
        service_after::DeferredDictionaryLoadServices().contains(service.get()),
        true, "disabled service registers deferred dictionary load");
    const service_after::SpellcheckService* destroyed_ptr = service.get();
    service.reset();
    ExpectBool(
        service_after::DeferredDictionaryLoadServices().contains(destroyed_ptr),
        false, "destroying disabled service removes deferred load entry");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    delegate_common::EventRouter router;
    router.SetListener(
        delegate_common::language_settings_private::
            OnSpellcheckDictionariesChanged::kEventName,
        true);
    content::BrowserContext context;
    context.prefs = &prefs;
    context.event_router = &router;
    context.defer_disk_check = true;
    context.defer_downloads = true;
    context.online = false;

    service_after::SpellcheckService service(&context);
    delegate_before::LanguageSettingsPrivateDelegate delegate(&context);
    ExpectBool(delegate.listening_spellcheck(), true,
               "reverted delegate starts listening with active settings listener");
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckDictionaries,
                  &delegate.pref_change_registrar())),
              1, "reverted delegate observes kSpellCheckDictionaries");
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckEnable,
                  &delegate.pref_change_registrar())),
              0, "reverted delegate does not observe kSpellCheckEnable");
    ExpectBool(service.GetHunspellDictionaries()[0]->HasObserver(&delegate),
               true, "reverted delegate observes initial dictionary");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    context.RunPendingDiskChecks();
    ExpectBool(service.GetHunspellDictionaries()[0]->HasObserver(&delegate),
               false,
               "reverted delegate stays detached after LoadDictionaries recreates dictionary");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    context.RunPendingDiskChecks();
    ExpectInt(static_cast<int>(router.broadcasts().size()), 0,
              "reverted delegate misses download begin broadcast after re-enable");
    context.RunPendingDownloads();
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadFailure(), true,
               "reverted delegate scenario records offline failure on dictionary");
    ExpectInt(static_cast<int>(router.broadcasts().size()), 0,
              "reverted delegate misses download failure broadcast after re-enable");

    context.online = true;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    context.RunPendingDownloads();
    ExpectBool(service.GetHunspellDictionaries()[0]->IsReady(), true,
               "reverted delegate scenario dictionary becomes ready on retry");
    ExpectInt(static_cast<int>(router.broadcasts().size()), 0,
              "reverted delegate misses download success and initialized broadcasts");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    delegate_common::EventRouter router;
    router.SetListener(
        delegate_common::language_settings_private::
            OnSpellcheckDictionariesChanged::kEventName,
        true);
    content::BrowserContext context;
    context.prefs = &prefs;
    context.event_router = &router;
    context.defer_disk_check = true;
    context.defer_downloads = true;
    context.online = false;

    service_after::SpellcheckService service(&context);
    delegate_after::LanguageSettingsPrivateDelegate delegate(&context);
    ExpectBool(delegate.listening_spellcheck(), true,
               "patched delegate starts listening with active settings listener");
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckDictionaries,
                  &delegate.pref_change_registrar())),
              1, "patched delegate observes kSpellCheckDictionaries");
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckEnable,
                  &delegate.pref_change_registrar())),
              1, "patched delegate observes kSpellCheckEnable");
    ExpectBool(service.GetHunspellDictionaries()[0]->HasObserver(&delegate),
               true, "patched delegate observes initial dictionary");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    context.RunPendingDiskChecks();
    ExpectBool(service.GetHunspellDictionaries()[0]->HasObserver(&delegate),
               true,
               "patched delegate re-subscribes to recreated dictionary on disable");
    ExpectInt(static_cast<int>(router.broadcasts().size()), 1,
              "patched delegate broadcasts refreshed state on disable");
    ExpectBroadcastStatus(router, 0, "en-US", false, false, false,
                          "disable refresh broadcast shows idle dictionary");

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    const std::size_t after_enable = router.broadcasts().size();
    ExpectInt(static_cast<int>(after_enable), 2,
              "patched delegate broadcasts refreshed state on re-enable");
    context.RunPendingDiskChecks();
    ExpectInt(static_cast<int>(router.broadcasts().size()),
              static_cast<int>(after_enable + 1),
              "patched delegate delivers download begin broadcast after re-enable");
    ExpectBroadcastStatus(router, after_enable, "en-US", false, true, false,
                          "re-enabled download begin status");

    context.RunPendingDownloads();
    ExpectInt(static_cast<int>(router.broadcasts().size()),
              static_cast<int>(after_enable + 2),
              "patched delegate delivers download failure broadcast after re-enable");
    ExpectBroadcastStatus(router, after_enable + 1, "en-US", false, false, true,
                          "re-enabled download failure status");

    context.online = true;
    delegate.RetryDownloadHunspellDictionary("en-US");
    ExpectInt(static_cast<int>(router.broadcasts().size()),
              static_cast<int>(after_enable + 3),
              "patched delegate delivers download begin broadcast on retry");
    ExpectBroadcastStatus(router, after_enable + 2, "en-US", false, true, false,
                          "retry download begin status");

    context.RunPendingDownloads();
    ExpectInt(static_cast<int>(router.broadcasts().size()),
              static_cast<int>(after_enable + 5),
              "patched delegate delivers download success and initialized broadcasts");
    ExpectBroadcastStatus(router, after_enable + 3, "en-US", false, false,
                          false, "retry download success status");
    ExpectBroadcastStatus(router, after_enable + 4, "en-US", true, false, false,
                          "retry dictionary initialized status");

    router.SetListener(
        delegate_common::language_settings_private::
            OnSpellcheckDictionariesChanged::kEventName,
        false);
    delegate.OnSpellcheckListenerChanged();
    ExpectBool(delegate.listening_spellcheck(), false,
               "patched delegate stops listening when last listener detaches");
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckDictionaries,
                  &delegate.pref_change_registrar())),
              0, "detaching listener removes kSpellCheckDictionaries observer");
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckEnable,
                  &delegate.pref_change_registrar())),
              0, "detaching listener removes kSpellCheckEnable observer");
    ExpectBool(service.GetHunspellDictionaries()[0]->HasObserver(&delegate),
               false, "detaching listener removes dictionary observer");
    ExpectBool(service.GetCustomDictionary()->HasObserver(&delegate), false,
               "detaching listener removes custom dictionary observer");

    const std::size_t after_detach = router.broadcasts().size();
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(router.broadcasts().size()),
              static_cast<int>(after_detach),
              "toggling spellcheck after listener removal emits zero broadcasts");

    router.SetListener(
        delegate_common::language_settings_private::
            OnSpellcheckDictionariesChanged::kEventName,
        true);
    delegate.OnSpellcheckListenerChanged();
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckDictionaries,
                  &delegate.pref_change_registrar())),
              1, "re-attaching listener restores kSpellCheckDictionaries observer");
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckEnable,
                  &delegate.pref_change_registrar())),
              1, "re-attaching listener restores kSpellCheckEnable observer");
    router.SetListener(
        delegate_common::language_settings_private::
            OnSpellcheckDictionariesChanged::kEventName,
        false);
    delegate.OnSpellcheckListenerChanged();
    ExpectInt(static_cast<int>(prefs.ObserverCount(
                  spellcheck::prefs::kSpellCheckEnable,
                  &delegate.pref_change_registrar())),
              0, "detaching re-attached listener removes kSpellCheckEnable observer");
  }

  {
    PrefService prefs;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    prefs.SetList(spellcheck::prefs::kSpellCheckDictionaries, {"en-US"});
    delegate_common::EventRouter router;
    router.SetListener(
        delegate_common::language_settings_private::
            OnSpellcheckDictionariesChanged::kEventName,
        true);
    content::BrowserContext context;
    context.prefs = &prefs;
    context.event_router = &router;
    context.defer_disk_check = true;
    context.defer_downloads = true;
    context.online = false;

    service_after::SpellcheckService service(&context);
    delegate_after::LanguageSettingsPrivateDelegate delegate(&context);

    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    context.RunPendingDiskChecks();
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    context.RunPendingDiskChecks();
    context.RunPendingDownloads();
    ExpectBool(service.GetHunspellDictionaries()[0]->IsDownloadFailure(), true,
               "toggle-retry scenario reaches download failure");

    context.online = true;
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, false);
    const std::size_t before_reenable_retry = router.broadcasts().size();
    prefs.SetBoolean(spellcheck::prefs::kSpellCheckEnable, true);
    ExpectInt(static_cast<int>(router.broadcasts().size()),
              static_cast<int>(before_reenable_retry + 2),
              "re-enable retry emits download begin and refreshed pref broadcasts");
    ExpectBroadcastStatus(router, before_reenable_retry, "en-US", false, true,
                          false, "toggle-retry download begin status");
    context.RunPendingDownloads();
    ExpectInt(static_cast<int>(router.broadcasts().size()),
              static_cast<int>(before_reenable_retry + 4),
              "toggle-retry delivers download success and initialized broadcasts");
    ExpectBroadcastStatus(router, before_reenable_retry + 2, "en-US", false,
                          false, false, "toggle-retry download success status");
    ExpectBroadcastStatus(router, before_reenable_retry + 3, "en-US", true,
                          false, false, "toggle-retry initialized status");
  }

  std::printf("spellcheck dictionary: %d checks, %d failures\n", checks,
              failures);
  return failures == 0 ? 0 : 1;
}
