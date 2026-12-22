#include "ardia/desktop/ac_desktop_profile_ops.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <iterator>
#include <limits>
#include <memory>
#include <string>
#include <utility>

#include "ardia/desktop/ac_desktop_paths.h"
#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_ruleset_hold.h"
#include "base/base64.h"
#include "base/base_paths.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/logging.h"
#include "base/memory/weak_ptr.h"
#include "base/one_shot_event.h"
#include "base/path_service.h"
#include "base/scoped_observation.h"
#include "base/strings/string_number_conversions.h"
#include "base/supports_user_data.h"
#include "base/task/single_thread_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/ardia/ac_profile_deletion.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/extensions/component_loader.h"
#include "chrome/browser/image_fetcher/image_decoder_impl.h"
#include "chrome/browser/preloading/preloading_prefs.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/profiles/profile_destroyer.h"
#include "chrome/browser/profiles/profile_observer.h"
#include "components/autofill/core/common/autofill_prefs.h"
#include "components/crx_file/id_util.h"
#include "components/password_manager/core/common/password_manager_pref_names.h"
#include "components/prefs/pref_service.h"
#include "content/public/browser/spare_render_process_host_manager.h"
#include "content/public/browser/storage_partition.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_system.h"
#include "extensions/common/extension.h"
#include "extensions/common/mojom/manifest.mojom-shared.h"
#include "net/base/load_flags.h"
#include "net/base/mime_sniffer.h"
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "net/traffic_annotation/network_traffic_annotation.h"
#include "services/network/public/cpp/resource_request.h"
#include "services/network/public/cpp/shared_url_loader_factory.h"
#include "services/network/public/cpp/simple_url_loader.h"
#include "services/network/public/mojom/url_response_head.mojom.h"
#include "skia/ext/image_operations.h"
#include "third_party/blink/public/common/mime_util/mime_util.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/codec/png_codec.h"
#include "ui/gfx/geometry/size.h"
#include "ui/gfx/image/image.h"
#include "url/gurl.h"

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
  if (ardia::IsProfileDeletionPending(path)) {
    std::move(done).Run(nullptr);
    return;
  }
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
  ardia::LoadProfileUnlessDeleted(path, std::move(finish));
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

bool BoolPref(Profile* profile, const char* name) {
  const PrefService* prefs = profile ? profile->GetPrefs() : nullptr;
  const PrefService::Preference* pref =
      prefs ? prefs->FindPreference(name) : nullptr;
  return !pref || !pref->GetValue()->is_bool() || pref->GetValue()->GetBool();
}

void SetBoolPref(Profile* profile, const char* name, bool value) {
  PrefService* prefs = profile ? profile->GetPrefs() : nullptr;
  if (prefs && prefs->FindPreference(name)) {
    prefs->SetBoolean(name, value);
  }
}

bool PreloadPagesPref(Profile* profile) {
  const PrefService* prefs = profile ? profile->GetPrefs() : nullptr;
  return prefs && prefetch::GetPreloadPagesState(*prefs) !=
                      prefetch::PreloadPagesState::kNoPreloading;
}

void SetPreloadPagesPref(Profile* profile, bool preload) {
  PrefService* prefs = profile ? profile->GetPrefs() : nullptr;
  if (prefs) {
    prefetch::SetPreloadPagesState(
        prefs, preload ? prefetch::PreloadPagesState::kStandardPreloading
                       : prefetch::PreloadPagesState::kNoPreloading);
  }
}

bool IsKnownDesktopProfileFlag(std::string_view flag) {
  return flag == "passwordsOffered" || flag == "addressesAutofilled" ||
         flag == "cardsAutofilled" || flag == "preloadPages";
}

bool ApplyDesktopProfileFlag(Profile* profile,
                             std::string_view flag,
                             bool on) {
  if (flag == "passwordsOffered") {
    SetBoolPref(profile, password_manager::prefs::kCredentialsEnableService,
                on);
    return true;
  }
  if (flag == "addressesAutofilled") {
    SetBoolPref(profile, autofill::prefs::kAutofillProfileEnabled, on);
    return true;
  }
  if (flag == "cardsAutofilled") {
    SetBoolPref(profile, autofill::prefs::kAutofillCreditCardEnabled, on);
    return true;
  }
  if (flag == "preloadPages") {
    SetPreloadPagesPref(profile, on);
    return true;
  }
  return false;
}

base::DictValue DesktopProfileInfoDict(Profile* profile,
                                       const base::FilePath& fallback_path,
                                       bool off_the_record,
                                       bool destroyed) {
  Profile* live = (!profile || destroyed) ? nullptr : profile;
  base::DictValue result;
  result.Set(
      "name",
      ardia::desktop_paths::Text(profile ? profile->GetBaseName()
                                         : fallback_path.BaseName()));
  result.Set(
      "path",
      ardia::desktop_paths::Text(profile ? profile->GetPath() : fallback_path));
  result.Set("offTheRecord", off_the_record);
  result.Set("destroyed", destroyed);
  result.Set(
      "passwordsOffered",
      BoolPref(live, password_manager::prefs::kCredentialsEnableService));
  result.Set("addressesAutofilled",
             BoolPref(live, autofill::prefs::kAutofillProfileEnabled));
  result.Set("cardsAutofilled",
             BoolPref(live, autofill::prefs::kAutofillCreditCardEnabled));
  result.Set("preloadPages", PreloadPagesPref(live));
  return result;
}

Profile* LoadedDesktopProfile(std::string_view name,
                              const ParsedDesktopProfile& parsed,
                              ProfileManager* manager) {
  if (!manager) {
    return nullptr;
  }
  const base::FilePath path = DesktopProfilePath(manager, parsed);
  if (parsed.off_the_record) {
    if (DesktopPrivateSessions::Get()->IsReleased(name)) {
      return nullptr;
    }
    Profile* loaded = manager->GetProfileByPath(path);
    Profile* otr = loaded ? loaded->GetPrimaryOTRProfile(false) : nullptr;
    if (otr && DesktopPrivateSessions::Get()->IsEnding(otr)) {
      return nullptr;
    }
    return otr;
  }
  return manager->GetProfileByPath(path);
}

void FinishDesktopProfileLoad(
    DesktopProfileOpReply done,
    base::RepeatingCallback<bool()> is_shutting_down,
    Profile* profile) {
  if (is_shutting_down && is_shutting_down.Run()) {
    std::move(done).Run(ErrorDict("Ardia is quitting"));
    return;
  }
  if (!profile || profile->ShutdownStarted()) {
    std::move(done).Run(ErrorDict("the profile did not load"));
    return;
  }
  std::move(done).Run(OkDict());
}

constexpr base::TimeDelta kIconFetchTimeout = base::Seconds(30);
constexpr uint64_t kMaxIconBytesArg = 1ULL << 40;
constexpr int kMaxDecodedIconSide = 4096;

constexpr net::NetworkTrafficAnnotationTag kIconFetchTrafficAnnotation =
    net::DefineNetworkTrafficAnnotation("ardia_icon_fetch", R"(
      semantics {
        sender: "Ardia favicons"
        description:
          "Downloads an icon for a tab, bookmark or history entry."
        trigger: "An icon is missing or a live page updates its favicon."
        data: "None: no cookies or credentials are sent."
        destination: WEBSITE
      }
      policy {
        cookies_allowed: NO
        setting: "None."
        policy_exception_justification: "Not implemented."
      })");

base::DictValue NoIconDict() {
  base::DictValue result;
  result.Set("bytes", false);
  return result;
}

std::optional<size_t> OptionalMaxBytesArg(const base::DictValue& args) {
  if (std::optional<int> value = args.FindInt("maxBytes")) {
    if (*value < 0) {
      return std::nullopt;
    }
    return static_cast<size_t>(*value);
  }
  if (std::optional<double> value = args.FindDouble("maxBytes")) {
    if (!std::isfinite(*value) || *value < 0.0 ||
        std::trunc(*value) != *value ||
        *value > static_cast<double>(kMaxIconBytesArg)) {
      return std::nullopt;
    }
    const uint64_t whole = static_cast<uint64_t>(*value);
    return static_cast<size_t>(
        std::min<uint64_t>(whole, std::numeric_limits<size_t>::max()));
  }
  return std::nullopt;
}

bool IsAvif(std::string_view body) {
  if (body.size() < 16 || body.substr(4, 4) != "ftyp") {
    return false;
  }
  const size_t box = std::min<size_t>(
      body.size(), (size_t{static_cast<uint8_t>(body[0])} << 24) |
                       (size_t{static_cast<uint8_t>(body[1])} << 16) |
                       (size_t{static_cast<uint8_t>(body[2])} << 8) |
                       size_t{static_cast<uint8_t>(body[3])});
  for (size_t at = 8; at + 4 <= box; at += at == 8 ? 8 : 4) {
    const std::string_view brand = body.substr(at, 4);
    if (brand == "avif" || brand == "avis") {
      return true;
    }
  }
  return false;
}

bool IsSvgSpace(char c) {
  return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\f';
}

bool DecodeUtf8CodePoint(std::string_view text, size_t* index, uint32_t* cp) {
  if (*index >= text.size()) {
    return false;
  }
  const unsigned char b0 = static_cast<unsigned char>(text[*index]);
  if (b0 < 0x80) {
    *cp = b0;
    ++(*index);
    return true;
  }
  if ((b0 & 0xE0) == 0xC0) {
    if (*index + 1 >= text.size()) {
      return false;
    }
    const unsigned char b1 = static_cast<unsigned char>(text[*index + 1]);
    if ((b1 & 0xC0) != 0x80) {
      return false;
    }
    const uint32_t value = ((b0 & 0x1Fu) << 6) | (b1 & 0x3Fu);
    if (value < 0x80) {
      return false;
    }
    *cp = value;
    *index += 2;
    return true;
  }
  if ((b0 & 0xF0) == 0xE0) {
    if (*index + 2 >= text.size()) {
      return false;
    }
    const unsigned char b1 = static_cast<unsigned char>(text[*index + 1]);
    const unsigned char b2 = static_cast<unsigned char>(text[*index + 2]);
    if ((b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80) {
      return false;
    }
    const uint32_t value =
        ((b0 & 0x0Fu) << 12) | ((b1 & 0x3Fu) << 6) | (b2 & 0x3Fu);
    if (value < 0x800 || (value >= 0xD800 && value <= 0xDFFF)) {
      return false;
    }
    *cp = value;
    *index += 3;
    return true;
  }
  if ((b0 & 0xF8) == 0xF0) {
    if (*index + 3 >= text.size()) {
      return false;
    }
    const unsigned char b1 = static_cast<unsigned char>(text[*index + 1]);
    const unsigned char b2 = static_cast<unsigned char>(text[*index + 2]);
    const unsigned char b3 = static_cast<unsigned char>(text[*index + 3]);
    if ((b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80 || (b3 & 0xC0) != 0x80) {
      return false;
    }
    const uint32_t value = ((b0 & 0x07u) << 18) | ((b1 & 0x3Fu) << 12) |
                           ((b2 & 0x3Fu) << 6) | (b3 & 0x3Fu);
    if (value < 0x10000 || value > 0x10FFFF) {
      return false;
    }
    *cp = value;
    *index += 4;
    return true;
  }
  return false;
}

bool IsXmlNcNameStartChar(uint32_t cp) {
  return (cp >= 'A' && cp <= 'Z') || cp == '_' || (cp >= 'a' && cp <= 'z') ||
         (cp >= 0xC0 && cp <= 0xD6) || (cp >= 0xD8 && cp <= 0xF6) ||
         (cp >= 0xF8 && cp <= 0x2FF) || (cp >= 0x370 && cp <= 0x37D) ||
         (cp >= 0x37F && cp <= 0x1FFF) || (cp >= 0x200C && cp <= 0x200D) ||
         (cp >= 0x2070 && cp <= 0x218F) || (cp >= 0x2C00 && cp <= 0x2FEF) ||
         (cp >= 0x3001 && cp <= 0xD7FF) || (cp >= 0xF900 && cp <= 0xFDCF) ||
         (cp >= 0xFDF0 && cp <= 0xFFFD) || (cp >= 0x10000 && cp <= 0xEFFFF);
}

bool IsXmlNcNameChar(uint32_t cp) {
  return IsXmlNcNameStartChar(cp) || cp == '-' || cp == '.' ||
         (cp >= '0' && cp <= '9') || cp == 0xB7 ||
         (cp >= 0x0300 && cp <= 0x036F) || (cp >= 0x203F && cp <= 0x2040);
}

bool IsXmlNcName(std::string_view text) {
  if (text.empty()) {
    return false;
  }
  size_t index = 0;
  uint32_t cp = 0;
  if (!DecodeUtf8CodePoint(text, &index, &cp) || !IsXmlNcNameStartChar(cp)) {
    return false;
  }
  while (index < text.size()) {
    if (!DecodeUtf8CodePoint(text, &index, &cp) || !IsXmlNcNameChar(cp)) {
      return false;
    }
  }
  return true;
}

char AsciiLower(char c) {
  return (c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : c;
}

bool StartsWithAsciiIgnoreCase(std::string_view text, std::string_view prefix) {
  if (text.size() < prefix.size()) {
    return false;
  }
  for (size_t i = 0; i < prefix.size(); ++i) {
    if (AsciiLower(text[i]) != AsciiLower(prefix[i])) {
      return false;
    }
  }
  return true;
}

bool EqualsAsciiIgnoreCase(std::string_view text, std::string_view expected) {
  return text.size() == expected.size() &&
         StartsWithAsciiIgnoreCase(text, expected);
}

bool SkipSvgDoctype(std::string_view body, size_t* pos) {
  size_t i = *pos + 9;
  char quote = '\0';
  int brackets = 0;
  for (; i < body.size(); ++i) {
    const char c = body[i];
    if (quote != '\0') {
      if (c == quote) {
        quote = '\0';
      }
      continue;
    }
    if (brackets > 0) {
      const std::string_view sub = body.substr(i);
      if (sub.starts_with("<!--")) {
        const size_t end = body.find("-->", i + 4);
        if (end == std::string_view::npos) {
          return false;
        }
        i = end + 2;
        continue;
      }
      if (sub.starts_with("<?")) {
        const size_t end = body.find("?>", i + 2);
        if (end == std::string_view::npos) {
          return false;
        }
        i = end + 1;
        continue;
      }
    }
    if (c == '\'' || c == '"') {
      quote = c;
    } else if (c == '[') {
      ++brackets;
    } else if (c == ']' && brackets > 0) {
      --brackets;
    } else if (c == '>' && brackets == 0) {
      *pos = i + 1;
      return true;
    }
  }
  return false;
}

bool HasClosedSvgStartTag(std::string_view rest, size_t after_name) {
  if (after_name >= rest.size()) {
    return false;
  }
  const char boundary = rest[after_name];
  if (boundary == '>') {
    return true;
  }
  if (boundary == '/') {
    return after_name + 1 < rest.size() && rest[after_name + 1] == '>';
  }
  if (!IsSvgSpace(boundary)) {
    return false;
  }
  char quote = '\0';
  for (size_t i = after_name + 1; i < rest.size(); ++i) {
    const char c = rest[i];
    if (quote != '\0') {
      if (c == quote) {
        quote = '\0';
      }
      continue;
    }
    if (c == '\'' || c == '"') {
      quote = c;
    } else if (c == '>') {
      return true;
    } else if (c == '<') {
      return false;
    }
  }
  return false;
}

bool IsSvg(std::string_view body) {
  size_t pos = 0;
  if (body.size() >= 3 && body.starts_with("\xEF\xBB\xBF")) {
    pos = 3;
  }
  while (pos < body.size()) {
    while (pos < body.size() && IsSvgSpace(body[pos])) {
      ++pos;
    }
    const std::string_view rest = body.substr(pos);
    if (rest.starts_with("<!--")) {
      const size_t end = body.find("-->", pos + 4);
      if (end == std::string_view::npos) {
        return false;
      }
      pos = end + 3;
      continue;
    }
    if (rest.starts_with("<?")) {
      const size_t end = body.find("?>", pos + 2);
      if (end == std::string_view::npos) {
        return false;
      }
      pos = end + 2;
      continue;
    }
    if (StartsWithAsciiIgnoreCase(rest, "<!doctype") && rest.size() > 9 &&
        (IsSvgSpace(rest[9]) || rest[9] == '[' || rest[9] == '>')) {
      if (!SkipSvgDoctype(body, &pos)) {
        return false;
      }
      continue;
    }
    break;
  }
  const std::string_view rest = body.substr(pos);
  if (rest.size() < 5 || rest[0] != '<') {
    return false;
  }
  size_t name_end = 1;
  while (name_end < rest.size() && !IsSvgSpace(rest[name_end]) &&
         rest[name_end] != '>' && rest[name_end] != '/') {
    ++name_end;
  }
  const std::string_view tag_name = rest.substr(1, name_end - 1);
  const size_t colon = tag_name.find(':');
  if (colon == std::string_view::npos) {
    if (!EqualsAsciiIgnoreCase(tag_name, "svg")) {
      return false;
    }
  } else {
    const std::string_view prefix = tag_name.substr(0, colon);
    const std::string_view local = tag_name.substr(colon + 1);
    if (!IsXmlNcName(prefix) || !EqualsAsciiIgnoreCase(local, "svg")) {
      return false;
    }
  }
  return HasClosedSvgStartTag(rest, name_end);
}

bool IsIconBody(std::string_view body, const std::string& mime_type) {
  if (body.empty()) {
    return false;
  }
  if (mime_type == "image/svg+xml" && IsSvg(body)) {
    return true;
  }
  if (IsAvif(body)) {
    return blink::IsSupportedImageMimeType("image/avif");
  }
  if (body.starts_with(std::string_view("\x00\x00\x02\x00", 4))) {
    return true;
  }
  std::string sniffed;
  return net::SniffMimeTypeFromLocalData(body, &sniffed) &&
         (sniffed == "image/png" || sniffed == "image/jpeg" ||
          sniffed == "image/gif" || sniffed == "image/webp" ||
          sniffed == "image/x-icon" || sniffed == "image/bmp");
}

class DesktopIconFetch : public ProfileObserver {
 public:
  static void Start(Profile* profile,
                    const GURL& url,
                    size_t max_bytes,
                    DesktopProfileOpReply done,
                    base::RepeatingCallback<bool()> is_shutting_down) {
    (new DesktopIconFetch(profile, max_bytes, std::move(done),
                          std::move(is_shutting_down)))
        ->Load(profile, url);
  }

  DesktopIconFetch(const DesktopIconFetch&) = delete;
  DesktopIconFetch& operator=(const DesktopIconFetch&) = delete;
  ~DesktopIconFetch() override = default;

 private:
  DesktopIconFetch(Profile* profile,
                   size_t max_bytes,
                   DesktopProfileOpReply done,
                   base::RepeatingCallback<bool()> is_shutting_down)
      : max_bytes_(max_bytes),
        done_(std::move(done)),
        is_shutting_down_(std::move(is_shutting_down)) {
    observation_.Observe(profile);
  }

  void Load(Profile* profile, const GURL& url) {
    content::StoragePartition* partition = profile->GetDefaultStoragePartition();
    scoped_refptr<network::SharedURLLoaderFactory> factory =
        partition ? partition->GetURLLoaderFactoryForBrowserProcess() : nullptr;
    if (!factory) {
      Finish(NoIconDict());
      return;
    }
    auto request = std::make_unique<network::ResourceRequest>();
    request->url = url;
    request->method = "GET";
    request->load_flags = net::LOAD_VALIDATE_CACHE;
    request->credentials_mode = network::mojom::CredentialsMode::kOmit;
    request->destination = network::mojom::RequestDestination::kImage;
    loader_ = network::SimpleURLLoader::Create(std::move(request),
                                               kIconFetchTrafficAnnotation);
    loader_->SetTimeoutDuration(kIconFetchTimeout);
    loader_->DownloadToString(
        factory.get(),
        base::BindOnce(&DesktopIconFetch::OnLoaded, base::Unretained(this)),
        max_bytes_);
  }

  void OnLoaded(std::optional<std::string> body) {
    const network::mojom::URLResponseHead* head =
        loader_ ? loader_->ResponseInfo() : nullptr;
    const bool ok = !(is_shutting_down_ && is_shutting_down_.Run()) &&
                    loader_ && loader_->NetError() == net::OK && body && head &&
                    head->headers && head->headers->response_code() == 200 &&
                    IsIconBody(*body, head->mime_type);
    loader_.reset();
    if (!ok) {
      Finish(NoIconDict());
      return;
    }
    if (NeedsTranscode(*body)) {
      decoder_.DecodeImage(
          *body, gfx::Size(), nullptr,
          base::BindOnce(&DesktopIconFetch::OnDecoded, base::Unretained(this)));
      return;
    }
    base::DictValue result;
    result.Set("bytes", true);
    result.Set("data", base::Base64Encode(*body));
    Finish(std::move(result));
  }

  static bool NeedsTranscode(std::string_view body) {
    if (IsAvif(body)) {
      return true;
    }
    return body.size() >= 12 && body.starts_with("RIFF") &&
           body.substr(8, 4) == "WEBP";
  }

  static base::DictValue EncodeDecodedBitmap(SkBitmap bitmap,
                                             size_t max_bytes) {
    constexpr int kMaxTranscodedIconSide = 512;
    SkBitmap target = std::move(bitmap);
    if (target.width() > kMaxTranscodedIconSide ||
        target.height() > kMaxTranscodedIconSide) {
      const double scale =
          static_cast<double>(kMaxTranscodedIconSide) /
          static_cast<double>(std::max(target.width(), target.height()));
      const int scaled_width = std::max(
          1, static_cast<int>(std::lround(target.width() * scale)));
      const int scaled_height = std::max(
          1, static_cast<int>(std::lround(target.height() * scale)));
      target = skia::ImageOperations::Resize(
          target, skia::ImageOperations::RESIZE_BEST, scaled_width,
          scaled_height);
      if (target.isNull() || target.empty() || target.drawsNothing()) {
        return NoIconDict();
      }
    }
    const std::optional<std::vector<uint8_t>> png =
        gfx::PNGCodec::EncodeBGRASkBitmap(target, false);
    if (!png || png->empty() || png->size() > max_bytes) {
      return NoIconDict();
    }
    base::DictValue result;
    result.Set("bytes", true);
    result.Set("data", base::Base64Encode(*png));
    return result;
  }

  void OnDecoded(const gfx::Image& image) {
    if ((is_shutting_down_ && is_shutting_down_.Run()) || image.IsEmpty()) {
      FinishDeferred(NoIconDict());
      return;
    }
    SkBitmap bitmap = image.AsBitmap();
    if (bitmap.isNull() || bitmap.empty() || bitmap.drawsNothing() ||
        bitmap.width() <= 0 || bitmap.height() <= 0 ||
        bitmap.width() > kMaxDecodedIconSide ||
        bitmap.height() > kMaxDecodedIconSide) {
      FinishDeferred(NoIconDict());
      return;
    }
    bitmap.setImmutable();
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, {base::TaskPriority::USER_VISIBLE},
        base::BindOnce(&DesktopIconFetch::EncodeDecodedBitmap,
                       std::move(bitmap), max_bytes_),
        base::BindOnce(&DesktopIconFetch::OnEncoded,
                       weak_factory_.GetWeakPtr()));
  }

  void OnEncoded(base::DictValue result) {
    if (is_shutting_down_ && is_shutting_down_.Run()) {
      Finish(NoIconDict());
      return;
    }
    Finish(std::move(result));
  }

  void FinishDeferred(base::DictValue result) {
    observation_.Reset();
    weak_factory_.InvalidateWeakPtrs();
    DesktopProfileOpReply done = std::move(done_);
    base::SingleThreadTaskRunner::GetCurrentDefault()->DeleteSoon(FROM_HERE,
                                                                  this);
    if (done) {
      std::move(done).Run(std::move(result));
    }
  }

  void OnProfileWillBeDestroyed(Profile*) override {
    Finish(NoIconDict());
  }

  void Finish(base::DictValue result) {
    observation_.Reset();
    weak_factory_.InvalidateWeakPtrs();
    DesktopProfileOpReply done = std::move(done_);
    delete this;
    if (done) {
      std::move(done).Run(std::move(result));
    }
  }

  const size_t max_bytes_;
  DesktopProfileOpReply done_;
  base::RepeatingCallback<bool()> is_shutting_down_;
  std::unique_ptr<network::SimpleURLLoader> loader_;
  ImageDecoderImpl decoder_;
  base::ScopedObservation<Profile, ProfileObserver> observation_{this};
  base::WeakPtrFactory<DesktopIconFetch> weak_factory_{this};
};

void StartDesktopIconFetch(GURL target,
                           size_t max_bytes,
                           DesktopProfileOpReply done,
                           base::RepeatingCallback<bool()> is_shutting_down,
                           Profile* profile) {
  if ((is_shutting_down && is_shutting_down.Run()) || !profile ||
      profile->ShutdownStarted()) {
    std::move(done).Run(NoIconDict());
    return;
  }
  DesktopIconFetch::Start(profile, target, max_bytes, std::move(done),
                          std::move(is_shutting_down));
}

}

void DispatchDesktopProfileOp(const base::DictValue& args,
                              DesktopProfileOpReply done,
                              DesktopProfileOpOptions options) {
  const std::string op = StringArg(args, "op");
  const std::string profile = StringArg(args, "profile");
  if (op == "load") {
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile, options.profile_directory);
    if (!parsed || parsed->off_the_record) {
      std::move(done).Run(ErrorDict("bad arguments"));
      return;
    }
    ResolveDesktopProfile(
        profile, false,
        base::BindOnce(&FinishDesktopProfileLoad, std::move(done),
                       std::move(options.is_shutting_down)),
        std::move(options.profile_directory));
    return;
  }
  if (op == "info") {
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile, options.profile_directory);
    if (!parsed) {
      std::move(done).Run(ErrorDict("bad arguments"));
      return;
    }
    ProfileManager* manager =
        g_browser_process ? g_browser_process->profile_manager() : nullptr;
    if (!manager) {
      std::move(done).Run(ErrorDict("profile not loaded"));
      return;
    }
    const base::FilePath path = DesktopProfilePath(manager, *parsed);
    if (parsed->off_the_record) {
      if (DesktopPrivateSessions::Get()->IsReleased(profile)) {
        std::move(done).Run(DesktopProfileInfoDict(nullptr, path, true, true));
        return;
      }
      Profile* original = manager->GetProfileByPath(path);
      if (!original) {
        std::move(done).Run(ErrorDict("profile not loaded"));
        return;
      }
      Profile* otr = original->GetPrimaryOTRProfile(false);
      if (otr && DesktopPrivateSessions::Get()->IsEnding(otr)) {
        std::move(done).Run(DesktopProfileInfoDict(otr, path, true, true));
        return;
      }
      Profile* active = otr ? otr : original;
      std::move(done).Run(DesktopProfileInfoDict(
          active, path, true, active->ShutdownStarted()));
      return;
    }
    Profile* loaded = manager->GetProfileByPath(path);
    if (!loaded) {
      std::move(done).Run(ErrorDict("profile not loaded"));
      return;
    }
    std::move(done).Run(DesktopProfileInfoDict(loaded, path, false,
                                               loaded->ShutdownStarted()));
    return;
  }
  if (op == "setFlag") {
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile, options.profile_directory);
    const std::string* flag = args.FindString("flag");
    const std::optional<bool> on = args.FindBool("on");
    if (!parsed || !flag || !IsKnownDesktopProfileFlag(*flag) || !on) {
      std::move(done).Run(ErrorDict("bad arguments"));
      return;
    }
    ProfileManager* manager =
        g_browser_process ? g_browser_process->profile_manager() : nullptr;
    Profile* target = LoadedDesktopProfile(profile, *parsed, manager);
    if (!target || target->ShutdownStarted()) {
      std::move(done).Run(ErrorDict("profile not loaded"));
      return;
    }
    ApplyDesktopProfileFlag(target, *flag, *on);
    std::move(done).Run(OkDict());
    return;
  }
  if (op == "warmSpareRenderer") {
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile, options.profile_directory);
    if (!parsed) {
      std::move(done).Run(ErrorDict("bad arguments"));
      return;
    }
    ProfileManager* manager =
        g_browser_process ? g_browser_process->profile_manager() : nullptr;
    Profile* target = LoadedDesktopProfile(profile, *parsed, manager);
    if (!target || target->ShutdownStarted()) {
      std::move(done).Run(ErrorDict("profile not loaded"));
      return;
    }
    content::SpareRenderProcessHostManager::Get().WarmupSpare(target);
    std::move(done).Run(OkDict());
    return;
  }
  if (op == "holdNavigationsUntilRulesetsOf" ||
      op == "releaseNavigationHold" || op == "releaseNavigationHoldReady") {
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile, options.profile_directory);
    const std::string extension_id = StringArg(args, "extensionId");
    if (!parsed || (op == "holdNavigationsUntilRulesetsOf" &&
                    !crx_file::id_util::IdIsValid(extension_id))) {
      std::move(done).Run(ErrorDict("bad arguments"));
      return;
    }
    ProfileManager* manager =
        g_browser_process ? g_browser_process->profile_manager() : nullptr;
    Profile* target = LoadedDesktopProfile(profile, *parsed, manager);
    if (op == "holdNavigationsUntilRulesetsOf") {
      if (!target || target->ShutdownStarted()) {
        std::move(done).Run(ErrorDict("profile not loaded"));
        return;
      }
      HoldDesktopNavigationsForRulesets(target, extension_id);
    } else if (op == "releaseNavigationHold") {
      ReleaseDesktopNavigationHold(target, StringArg(args, "reason"));
    } else {
      ReleaseDesktopNavigationHoldReady(target);
    }
    std::move(done).Run(OkDict());
    return;
  }
  if (op == "fetchIcon") {
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile, options.profile_directory);
    const std::optional<size_t> max_bytes = OptionalMaxBytesArg(args);
    if (!parsed || !max_bytes) {
      std::move(done).Run(ErrorDict("bad arguments"));
      return;
    }
    const GURL target(StringArg(args, "url"));
    if (!target.SchemeIsHTTPOrHTTPS() || *max_bytes == 0) {
      std::move(done).Run(NoIconDict());
      return;
    }
    const size_t limit = std::min<size_t>(
        *max_bytes, network::SimpleURLLoader::kMaxBoundedStringDownloadSize);
    ResolveDesktopProfile(
        profile, false,
        base::BindOnce(&StartDesktopIconFetch, target, limit, std::move(done),
                       std::move(options.is_shutting_down)),
        std::move(options.profile_directory));
    return;
  }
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
