#include "ardia/desktop/ac_desktop_profile_ops.h"

#include <cstdint>
#include <iterator>
#include <memory>
#include <string>
#include <utility>

#include "ardia/desktop/ac_desktop_paths.h"
#include "ardia/desktop/ac_desktop_engine_api.h"
#include "base/base_paths.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/logging.h"
#include "base/one_shot_event.h"
#include "base/path_service.h"
#include "base/strings/string_number_conversions.h"
#include "base/supports_user_data.h"
#include "base/task/single_thread_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/extensions/component_loader.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/profiles/profile_destroyer.h"
#include "components/crx_file/id_util.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_system.h"
#include "extensions/common/extension.h"
#include "extensions/common/mojom/manifest.mojom-shared.h"

namespace ardia::desktop {

namespace {

constexpr base::TimeDelta kEndingLimit = base::Seconds(15);

int g_next_session_number = 1;

constexpr size_t kManifestLimit = 1024 * 1024;

std::optional<base::DictValue> ManifestWithUsableKey(
    const base::FilePath& manifest) {
  std::string text;
  if (!base::ReadFileToStringWithMaxSize(manifest, &text, kManifestLimit)) {
    return std::nullopt;
  }
  std::optional<base::DictValue> parsed = base::JSONReader::ReadDict(
      text, base::JSON_PARSE_CHROMIUM_EXTENSIONS);
  if (!parsed) {
    return std::nullopt;
  }
  const std::string* key = parsed->FindString("key");
  std::string raw_key;
  if (!key || key->empty() ||
      !extensions::Extension::ParsePEMKeyBytes(*key, &raw_key) ||
      raw_key.empty()) {
    return std::nullopt;
  }
  if (!crx_file::id_util::IdIsValid(crx_file::id_util::GenerateId(raw_key))) {
    return std::nullopt;
  }
  return parsed;
}

bool SameExtensionPath(const base::FilePath& a,
                       const base::FilePath& b,
                       const PathMatchFn& same_path) {
  return same_path ? same_path.Run(a, b) : a == b;
}

void FinishLoadDesktopComponentExtension(
    CheckedDesktopComponentExtension checked,
    base::OnceCallback<void(base::DictValue)> done,
    base::RepeatingCallback<bool()> is_shutting_down,
    PathMatchFn same_path,
    base::WeakPtr<Profile> weak_profile) {
  if (is_shutting_down && is_shutting_down.Run()) {
    std::move(done).Run(ErrorDict("Ardia is quitting"));
    return;
  }
  Profile* profile = weak_profile.get();
  if (!profile || profile->ShutdownStarted()) {
    std::move(done).Run(ErrorDict("the profile did not load"));
    return;
  }
  extensions::ExtensionRegistry* registry =
      extensions::ExtensionRegistry::Get(profile);
  extensions::ComponentLoader* loader =
      extensions::ComponentLoader::Get(profile);
  if (!registry || !loader) {
    std::move(done).Run(ErrorDict("the profile has no extensions"));
    return;
  }
  for (const auto& extension : registry->enabled_extensions()) {
    if (extension->location() ==
            extensions::mojom::ManifestLocation::kComponent &&
        SameExtensionPath(extension->path(), checked.root, same_path)) {
      base::DictValue result;
      result.Set("id", extension->id());
      std::move(done).Run(std::move(result));
      return;
    }
  }
  std::u16string invalid;
  scoped_refptr<const extensions::Extension> candidate =
      extensions::Extension::Create(
          checked.root, extensions::mojom::ManifestLocation::kComponent,
          checked.manifest, extensions::Extension::REQUIRE_KEY, &invalid);
  if (!candidate) {
    std::move(done).Run(ErrorDict("the extension's manifest is not valid"));
    return;
  }
  const std::string id =
      loader->AddOrReplace(std::move(checked.manifest), checked.root);
  const extensions::Extension* enabled =
      id.empty() ? nullptr : registry->enabled_extensions().GetByID(id);
  if (id != candidate->id() || !enabled ||
      !SameExtensionPath(enabled->path(), checked.root, same_path)) {
    if (!id.empty()) {
      loader->Remove(id);
    }
    std::move(done).Run(ErrorDict("the extension did not load"));
    return;
  }
  base::DictValue result;
  result.Set("id", id);
  std::move(done).Run(std::move(result));
}

}

bool SafeProfileDirectoryComponent(std::string_view name) {
  return !name.empty() && name != "." && name != ".." &&
         name.find('/') == std::string_view::npos &&
         name.find('\\') == std::string_view::npos &&
         name.find('\0') == std::string_view::npos;
}

std::optional<ParsedDesktopProfile> ParseDesktopProfile(
    std::string_view name,
    ProfileDirectoryFn directory) {
  ParsedDesktopProfile parsed;
  std::string_view original = name;
  if (const size_t at = name.find('@'); at != std::string_view::npos) {
    parsed.off_the_record = true;
    original = name.substr(at + 1);
  }
  if (directory) {
    std::optional<std::string> component = directory.Run(original);
    if (!component || (!component->empty() &&
                       !SafeProfileDirectoryComponent(*component))) {
      return std::nullopt;
    }
    parsed.directory = std::move(*component);
    return parsed;
  }
  if (original.empty() || original == "Default") {
    parsed.directory = "Default";
    return parsed;
  }
  if (original.starts_with("Profile ")) {
    if (!SafeProfileDirectoryComponent(original)) {
      return std::nullopt;
    }
    parsed.directory = std::string(original);
    return parsed;
  }
  if (!SafeProfileDirectoryComponent(original)) {
    return std::nullopt;
  }
  parsed.directory = "Profile " + std::string(original);
  return parsed;
}

std::string DesktopNameOfProfilePath(const base::FilePath& path,
                                     ProfileDisplayNameFn display_name) {
  const std::string base_name =
      ardia::desktop_paths::Text(path.BaseName());
  if (base_name.empty() || base_name == "Default") {
    return std::string();
  }
  if (display_name) {
    return display_name.Run(base_name);
  }
  constexpr std::string_view kProfilePrefix = "Profile ";
  if (base_name.starts_with(kProfilePrefix)) {
    return base_name.substr(kProfilePrefix.size());
  }
  return base_name;
}

std::string DesktopNameOfProfile(Profile* profile,
                                 ProfileDisplayNameFn display_name,
                                 std::string_view private_prefix) {
  if (!profile) {
    return std::string();
  }
  const std::string original = DesktopNameOfProfilePath(
      profile->GetOriginalProfile()->GetPath(), std::move(display_name));
  return profile->IsOffTheRecord() ? std::string(private_prefix) + original
                                   : original;
}

base::FilePath DesktopProfilePath(ProfileManager* manager,
                                  const ParsedDesktopProfile& parsed) {
  return parsed.directory.empty() || parsed.directory == "Default"
             ? manager->user_data_dir().Append(
                   ProfileManager::GetInitialProfileDir())
             : manager->user_data_dir().Append(
                   ardia::desktop_paths::FromText<base::FilePath>(
                       parsed.directory));
}

void ResolveDesktopProfile(std::string_view name,
                           bool create_otr_if_needed,
                           DesktopProfileCallback done,
                           ProfileDirectoryFn directory,
                           std::string session_name) {
  ProfileManager* manager =
      g_browser_process ? g_browser_process->profile_manager() : nullptr;
  if (!manager) {
    std::move(done).Run(nullptr);
    return;
  }
  std::optional<ParsedDesktopProfile> parsed =
      ParseDesktopProfile(name, std::move(directory));
  if (!parsed) {
    std::move(done).Run(nullptr);
    return;
  }
  const base::FilePath path = DesktopProfilePath(manager, *parsed);
  if (parsed->off_the_record && !create_otr_if_needed) {
    const std::string_view session_key =
        session_name.empty() ? name : std::string_view(session_name);
    if (DesktopPrivateSessions::Get()->IsReleased(session_key)) {
      std::move(done).Run(nullptr);
      return;
    }
    Profile* loaded = manager->GetProfileByPath(path);
    Profile* otr = loaded ? loaded->GetPrimaryOTRProfile(false) : nullptr;
    if (otr && DesktopPrivateSessions::Get()->IsEnding(otr)) {
      otr = nullptr;
    }
    std::move(done).Run(otr);
    return;
  }
  auto finish = base::BindOnce(
      [](std::string name, bool off_the_record, bool create_otr,
         DesktopProfileCallback callback, Profile* profile) {
        if (!profile || !off_the_record) {
          std::move(callback).Run(profile);
          return;
        }
        if (create_otr) {
          DesktopPrivateSessions::Get()->Open(name, profile,
                                               std::move(callback));
          return;
        }
        std::move(callback).Run(profile->GetPrimaryOTRProfile(false));
      },
      session_name.empty() ? std::string(name) : std::move(session_name),
      parsed->off_the_record, create_otr_if_needed, std::move(done));
  if (Profile* loaded = manager->GetProfileByPath(path)) {
    std::move(finish).Run(loaded);
    return;
  }
  manager->CreateProfileAsync(path, std::move(finish));
}

void WithDesktopProfile(std::string_view name,
                        DesktopProfileCallback done,
                        ProfileDirectoryFn directory,
                        std::string session_name) {
  ResolveDesktopProfile(name, true, std::move(done), std::move(directory),
                        std::move(session_name));
}

std::optional<CheckedDesktopComponentExtension> BundledComponentExtension(
    std::string requested,
    BundledFolderFn bundled_folder,
    CanonicalPathFn canonical_path,
    PathMatchFn inside_folder,
    PathMatchFn is_manifest_of) {
  if (!bundled_folder || !canonical_path) {
    return std::nullopt;
  }
  const base::FilePath path =
      ardia::desktop_paths::FromText<base::FilePath>(requested);
  if (!path.IsAbsolute() || path.ReferencesParent()) {
    return std::nullopt;
  }
  std::optional<base::FilePath> resolved_folder =
      std::move(bundled_folder).Run();
  if (!resolved_folder || resolved_folder->empty()) {
    return std::nullopt;
  }
  std::optional<base::FilePath> folder = canonical_path.Run(*resolved_folder);
  std::optional<base::FilePath> root = canonical_path.Run(path);
  const bool in_folder =
      folder && root &&
      (inside_folder ? inside_folder.Run(*folder, *root)
                     : folder->IsParent(*root));
  if (!in_folder || !base::DirectoryExists(*root)) {
    return std::nullopt;
  }
  const base::FilePath manifest_path = root->AppendASCII("manifest.json");
  std::optional<base::FilePath> manifest = canonical_path.Run(manifest_path);
  const bool valid_manifest =
      manifest && (is_manifest_of ? is_manifest_of.Run(*root, *manifest)
                                  : *manifest == manifest_path);
  if (!valid_manifest || base::DirectoryExists(*manifest)) {
    return std::nullopt;
  }
  std::optional<base::DictValue> parsed = ManifestWithUsableKey(*manifest);
  if (!parsed) {
    return std::nullopt;
  }
  return CheckedDesktopComponentExtension{std::move(*root),
                                           std::move(*parsed)};
}

void LoadDesktopComponentExtension(
    CheckedDesktopComponentExtension checked,
    base::OnceCallback<void(base::DictValue)> done,
    Profile* profile,
    base::RepeatingCallback<bool()> is_shutting_down,
    PathMatchFn same_path) {
  if (!profile || profile->IsOffTheRecord() || profile->ShutdownStarted()) {
    std::move(done).Run(ErrorDict("the profile did not load"));
    return;
  }
  extensions::ExtensionSystem* extension_system =
      extensions::ExtensionSystem::Get(profile);
  if (!extension_system) {
    std::move(done).Run(ErrorDict("the profile has no extensions"));
    return;
  }
  extension_system->ready().Post(
      FROM_HERE,
      base::BindOnce(&FinishLoadDesktopComponentExtension,
                     std::move(checked), std::move(done),
                     std::move(is_shutting_down), std::move(same_path),
                     profile->GetWeakPtr()));
}

namespace {

void FinishDesktopProfileOpLoad(
    CheckedDesktopComponentExtension checked,
    DesktopProfileOpReply done,
    base::RepeatingCallback<bool()> is_shutting_down,
    PathMatchFn same_path,
    Profile* profile) {
  if (is_shutting_down && is_shutting_down.Run()) {
    std::move(done).Run(ErrorDict("Ardia is quitting"));
    return;
  }
  LoadDesktopComponentExtension(std::move(checked), std::move(done), profile,
                                std::move(is_shutting_down),
                                std::move(same_path));
}

void LoadDesktopProfileOp(
    std::string profile_name,
    DesktopProfileOpReply done,
    ProfileDirectoryFn profile_directory,
    base::RepeatingCallback<bool()> is_shutting_down,
    PathMatchFn same_path,
    std::optional<CheckedDesktopComponentExtension> checked) {
  if (is_shutting_down && is_shutting_down.Run()) {
    std::move(done).Run(ErrorDict("Ardia is quitting"));
    return;
  }
  if (!checked) {
    std::move(done).Run(ErrorDict("not a bundled extension"));
    return;
  }
  ResolveDesktopProfile(
      profile_name, false,
      base::BindOnce(&FinishDesktopProfileOpLoad, std::move(*checked),
                     std::move(done), std::move(is_shutting_down),
                     std::move(same_path)),
      std::move(profile_directory));
}

void RunDesktopProfileService(
    std::string service,
    bool off_the_record,
    ardia::Secret args,
    DesktopProfileOpReply done,
    DesktopProfileServiceCall service_call,
    Profile* profile) {
  if (!service_call) {
    std::move(done).Run(ErrorDict("unsupported"));
    return;
  }
  auto pending = std::make_shared<DesktopProfileOpReply>(std::move(done));
  RunEngineServiceCall(
      service, off_the_record, std::move(args), profile,
      base::BindOnce(
          [](std::shared_ptr<DesktopProfileOpReply> pending,
             DesktopProfileServiceCall service_call, std::string_view name,
             const std::string& directory, const std::string& arguments) {
            pending->Reset();
            service_call.Run(name, directory, arguments);
          },
          pending, std::move(service_call)),
      base::BindOnce(
          [](std::shared_ptr<DesktopProfileOpReply> pending,
             std::string_view message) {
            if (*pending) {
              std::move(*pending).Run(ErrorDict(message));
            }
          },
          pending));
}

std::optional<uint64_t> IssuedPrivateToken(std::string_view name) {
  constexpr std::string_view kPrefix = "private-";
  if (!name.starts_with(kPrefix)) {
    return std::nullopt;
  }
  const size_t at = name.find('@', kPrefix.size());
  if (at == std::string_view::npos || at == kPrefix.size()) {
    return std::nullopt;
  }
  uint64_t token = 0;
  if (!base::StringToUint64(name.substr(kPrefix.size(), at - kPrefix.size()),
                            &token) ||
      token == 0) {
    return std::nullopt;
  }
  return token;
}

}

void DispatchDesktopProfileOp(const base::DictValue& args,
                              DesktopProfileOpReply done,
                              DesktopProfileOpOptions options) {
  const std::string op = StringArg(args, "op");
  const std::string profile = StringArg(args, "profile");
  if (op == "clearBrowsingData" || op == "container_clear" ||
      op == "container_delete") {
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile, options.profile_directory);
    if (!parsed) {
      std::move(done).Run(ErrorDict("bad arguments"));
      return;
    }
    const std::string service =
        op == "clearBrowsingData"
            ? "ac_browsing_data_clear"
            : op == "container_clear" ? "ac_container_clear"
                                       : "ac_container_delete";
    ResolveDesktopProfile(
        profile, false,
        base::BindOnce(&RunDesktopProfileService, service,
                       parsed->off_the_record,
                       ardia::Secret(SerializeJson(args)), std::move(done),
                       std::move(options.service_call)),
        std::move(options.profile_directory));
    return;
  }
  if (op == "release") {
    if (options.release_session) {
      options.release_session.Run(profile);
    } else {
      DesktopPrivateSessions::Get()->Release(
          profile, false, std::move(options.profile_directory));
    }
    std::move(done).Run(OkDict());
    return;
  }
  if (op == "offTheRecord") {
    if (DesktopPrivateSessions::IsPrivateName(profile)) {
      std::move(done).Run(ErrorDict("already private"));
      return;
    }
    base::DictValue result;
    result.Set("profile", DesktopPrivateSessions::Get()->IssueName(profile));
    std::move(done).Run(std::move(result));
    return;
  }
  if (op == "loadComponentExtension") {
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE,
        {base::MayBlock(), base::TaskPriority::USER_VISIBLE,
         base::TaskShutdownBehavior::SKIP_ON_SHUTDOWN},
        base::BindOnce(&BundledComponentExtension, StringArg(args, "path"),
                       std::move(options.bundled_folder),
                       std::move(options.canonical_path),
                       std::move(options.inside_folder),
                       std::move(options.is_manifest_of)),
        base::BindOnce(&LoadDesktopProfileOp, profile, std::move(done),
                       std::move(options.profile_directory),
                       std::move(options.is_shutting_down),
                       std::move(options.same_path)));
    return;
  }
  std::move(done).Run(ErrorDict("unsupported"));
}

class DesktopPrivateSessions::Session : public base::SupportsUserData::Data {
 public:
  static Session* Of(Profile* profile) {
    return profile ? static_cast<Session*>(profile->GetUserData(Key()))
                   : nullptr;
  }

  static Session* For(Profile* profile) {
    if (Session* existing = Of(profile)) {
      return existing;
    }
    auto owned = std::make_unique<Session>(profile);
    Session* session = owned.get();
    profile->SetUserData(Key(), std::move(owned));
    return session;
  }

  explicit Session(Profile* profile)
      : number_(g_next_session_number++),
        identity_(reinterpret_cast<uintptr_t>(profile)),
        profile_(profile->GetWeakPtr()) {
    DesktopPrivateSessions::Get()->sessions_.insert(this);
  }

  ~Session() override {
    DesktopPrivateSessions::Get()->SessionGone(this, std::move(waiting));
  }

  int number() const { return number_; }
  Profile* identity() const { return reinterpret_cast<Profile*>(identity_); }
  Profile* profile() const { return profile_.get(); }

  std::set<std::string> names;
  std::vector<Waiting> waiting;
  bool ending = false;
  bool overdue = false;

 private:
  static const void* Key() {
    static const int key = 0;
    return &key;
  }

  const int number_;
  const uintptr_t identity_;
  base::WeakPtr<Profile> profile_;
};

DesktopPrivateSessions::Waiting::Waiting(std::string name,
                                  base::WeakPtr<Profile> original,
                                  Opened opened)
    : name(std::move(name)),
      original(std::move(original)),
      opened(std::move(opened)) {}

DesktopPrivateSessions::Waiting::Waiting(Waiting&&) = default;

DesktopPrivateSessions::Waiting& DesktopPrivateSessions::Waiting::operator=(Waiting&&) =
    default;

DesktopPrivateSessions::Waiting::~Waiting() = default;

DesktopPrivateSessions::DesktopPrivateSessions() = default;

DesktopPrivateSessions::~DesktopPrivateSessions() = default;

DesktopPrivateSessions* DesktopPrivateSessions::Get() {
  static base::NoDestructor<DesktopPrivateSessions> sessions;
  return sessions.get();
}

bool DesktopPrivateSessions::IsPrivateName(std::string_view name) {
  return name.find('@') != std::string_view::npos;
}

void DesktopPrivateSessions::SetHooks(DesktopPrivateSessionHooks hooks) {
  hooks_ = std::move(hooks);
}

std::string DesktopPrivateSessions::IssueName(std::string_view profile) {
  const uint64_t token = next_token_++;
  std::string name =
      "private-" + base::NumberToString(token) + "@" + std::string(profile);
  active_names_.insert(name);
  return name;
}

bool DesktopPrivateSessions::IsReleased(std::string_view name) const {
  if (std::optional<uint64_t> token = IssuedPrivateToken(name);
      token && *token < next_token_) {
    return !active_names_.contains(name);
  }
  return released_.contains(std::string(name));
}

std::optional<std::string> DesktopPrivateSessions::NameForOffer(
    Profile* profile,
    std::string preferred) const {
  Session* session = Session::Of(profile);
  if (!session) {
    return preferred;
  }
  if (session->ending || session->names.empty()) {
    return std::nullopt;
  }
  if (session->names.contains(preferred)) {
    return preferred;
  }
  return *session->names.begin();
}

bool DesktopPrivateSessions::IsEnding(Profile* profile) const {
  if (!profile) {
    return false;
  }
  if (profile->ShutdownStarted()) {
    return true;
  }
  Session* session = Session::Of(profile);
  return session && session->ending;
}

void DesktopPrivateSessions::Open(const std::string& name,
                           Profile* original,
                           Opened opened) {
  if (!original || original->IsOffTheRecord() || IsReleased(name)) {
    std::move(opened).Run(nullptr);
    return;
  }
  if (Profile* current = original->GetPrimaryOTRProfile(false)) {
    Session* session = Session::For(current);
    if (session->ending || current->ShutdownStarted()) {
      if (!session->ending) {
        session->ending = true;
        base::SingleThreadTaskRunner::GetCurrentDefault()
            ->PostNonNestableDelayedTask(
                FROM_HERE,
                base::BindOnce(&DesktopPrivateSessions::Overdue,
                               weak_factory_.GetWeakPtr(),
                               current->GetWeakPtr()),
                kEndingLimit);
      }
      if (session->overdue) {
        std::move(opened).Run(nullptr);
        return;
      }
      session->waiting.emplace_back(name, original->GetWeakPtr(),
                                    std::move(opened));
      return;
    }
    session->names.insert(name);
    std::move(opened).Run(current);
    return;
  }
  Profile* fresh = original->GetPrimaryOTRProfile(true);
  if (!fresh) {
    std::move(opened).Run(nullptr);
    return;
  }
  Session::For(fresh)->names.insert(name);
  std::move(opened).Run(fresh);
}

void DesktopPrivateSessions::Release(const std::string& name,
                                     bool close_unowned_bare,
                                     ProfileDirectoryFn directory) {
  const size_t at = name.find('@');
  if (at == std::string::npos) {
    return;
  }
  if (std::optional<uint64_t> token = IssuedPrivateToken(name);
      token && *token < next_token_) {
    if (!active_names_.erase(name)) {
      return;
    }
  } else if (!close_unowned_bare || at > 0) {
    released_.insert(name);
  }
  std::vector<Waiting> refused;
  Session* ended = nullptr;
  bool matched = false;
  for (Session* session : sessions_) {
    for (auto entry = session->waiting.begin();
         entry != session->waiting.end();) {
      if (entry->name == name) {
        matched = true;
        refused.push_back(std::move(*entry));
        entry = session->waiting.erase(entry);
      } else {
        ++entry;
      }
    }
    if (session->names.erase(name)) {
      matched = true;
      if (session->names.empty() && !session->ending) {
        ended = session;
      }
    }
  }
  for (auto entry = resuming_.begin(); entry != resuming_.end();) {
    if (entry->name == name) {
      matched = true;
      refused.push_back(std::move(*entry));
      entry = resuming_.erase(entry);
    } else {
      ++entry;
    }
  }
  if (ended) {
    End(ended);
  } else if (close_unowned_bare && at == 0 && !matched) {
    if (ProfileManager* manager =
            g_browser_process ? g_browser_process->profile_manager()
                              : nullptr) {
      if (const std::optional<ParsedDesktopProfile> parsed =
              ParseDesktopProfile(name, std::move(directory));
          parsed && parsed->off_the_record) {
        Profile* original =
            manager->GetProfileByPath(DesktopProfilePath(manager, *parsed));
        Profile* otr =
            original ? original->GetPrimaryOTRProfile(false) : nullptr;
        Session* owner = otr ? Session::Of(otr) : nullptr;
        if (otr && !otr->ShutdownStarted() &&
            (!owner || (owner->names.empty() && !owner->ending))) {
          base::WeakPtr<Profile> weak_otr = otr->GetWeakPtr();
          const bool browser_owned =
              ardia::UsesBrowserOwnedPrivateProfileLifetime(otr);
          if (hooks_.close_browsers) {
            hooks_.close_browsers.Run(otr);
          }
          if (weak_otr && !weak_otr->ShutdownStarted() && !browser_owned) {
            ProfileDestroyer::DestroyOTRProfileWhenAppropriate(weak_otr.get());
          }
        }
      }
    }
  }
  Refuse(std::move(refused));
}

int DesktopPrivateSessions::SessionNumber(Profile* profile) const {
  if (!profile || !profile->IsOffTheRecord()) {
    return 0;
  }
  Session* session = Session::Of(profile);
  return session ? session->number() : 0;
}

int DesktopPrivateSessions::LiveSessions() const {
  return static_cast<int>(sessions_.size());
}

void DesktopPrivateSessions::SessionGone(Session* session,
                                  std::vector<Waiting> waiting) {
  sessions_.erase(session);
  if (hooks_.forget_profile) {
    hooks_.forget_profile.Run(session->identity());
  }
  if (waiting.empty()) {
    return;
  }
  resuming_.insert(resuming_.end(), std::make_move_iterator(waiting.begin()),
                   std::make_move_iterator(waiting.end()));
  if (!resume_posted_) {
    resume_posted_ = true;
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&DesktopPrivateSessions::Resume,
                                  weak_factory_.GetWeakPtr()));
  }
}

void DesktopPrivateSessions::End(Session* session) {
  Profile* profile = session->profile();
  if (!profile) {
    return;
  }
  session->ending = true;
  base::WeakPtr<Profile> weak = profile->GetWeakPtr();
  auto runner = base::SingleThreadTaskRunner::GetCurrentDefault();
  runner->PostNonNestableDelayedTask(
      FROM_HERE,
      base::BindOnce(&DesktopPrivateSessions::Overdue, weak_factory_.GetWeakPtr(),
                     weak),
      kEndingLimit);
  runner->PostNonNestableTask(
      FROM_HERE,
      base::BindOnce(
          [](base::WeakPtr<DesktopPrivateSessions> sessions,
             base::WeakPtr<Profile> profile) {
            if (!profile || profile->ShutdownStarted()) {
              return;
            }
            if (ardia::UsesBrowserOwnedPrivateProfileLifetime(profile.get())) {
              if (sessions && sessions->hooks_.close_browsers) {
                sessions->hooks_.close_browsers.Run(profile.get());
              }
            } else {
              ProfileDestroyer::DestroyOTRProfileWhenAppropriate(profile.get());
            }
          },
          weak_factory_.GetWeakPtr(), weak));
}

void DesktopPrivateSessions::Resume() {
  resume_posted_ = false;
  while (!resume_posted_ && !resuming_.empty()) {
    Waiting entry = std::move(resuming_.front());
    resuming_.pop_front();
    Open(entry.name, entry.original.get(), std::move(entry.opened));
  }
}

void DesktopPrivateSessions::Overdue(base::WeakPtr<Profile> profile) {
  Session* session = profile ? Session::Of(profile.get()) : nullptr;
  if (!session || !session->ending || session->overdue) {
    return;
  }
  session->overdue = true;
  LOG(ERROR) << "Ardia: a private session has not ended "
             << kEndingLimit.InSeconds()
             << " s after its last release; private windows of its profile "
                "are refused until it does";
  std::vector<Waiting> waiting = std::move(session->waiting);
  session->waiting.clear();
  Refuse(std::move(waiting));
}

void DesktopPrivateSessions::Refuse(std::vector<Waiting> waiting) {
  for (Waiting& entry : waiting) {
    std::move(entry.opened).Run(nullptr);
  }
}

}
