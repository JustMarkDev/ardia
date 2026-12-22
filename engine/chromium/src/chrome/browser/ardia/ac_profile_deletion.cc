// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_profile_deletion.h"

#include <algorithm>
#include <map>
#include <memory>
#include <set>
#include <utility>
#include <vector>

#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/json/values_util.h"
#include "base/no_destructor.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/profiles/delete_profile_helper.h"
#include "chrome/browser/profiles/nuke_profile_directory_utils.h"
#include "chrome/browser/profiles/profile_attributes_entry.h"
#include "chrome/browser/profiles/profile_attributes_storage.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/profiles/profile_metrics.h"
#include "chrome/browser/profiles/profiles_state.h"
#include "chrome/browser/web_applications/os_integration/web_app_shortcut.h"
#include "chrome/common/chrome_paths_internal.h"
#include "chrome/common/pref_names.h"
#include "components/prefs/pref_service.h"
#include "components/prefs/scoped_user_pref_update.h"

namespace ardia {
namespace {

constexpr int kRounds = 5;
constexpr base::TaskTraits kDiskTask = {
    base::MayBlock(), base::TaskPriority::USER_VISIBLE,
    base::TaskShutdownBehavior::SKIP_ON_SHUTDOWN};

enum class ProfileDeletion { kGone, kLeftForNextLaunch, kRefused };

using ProfileDeletionDone = base::OnceCallback<void(ProfileDeletion)>;

struct Deletions {
  std::unique_ptr<ProfileDeletionHost> host;
  std::set<base::FilePath> pending;
  std::map<base::FilePath, std::vector<ProfileDeletionDone>> running;
  std::map<base::FilePath, std::vector<base::OnceClosure>> loading;
};

Deletions& State() {
  static base::NoDestructor<Deletions> state;
  return *state;
}

ProfileManager* Manager() {
  return g_browser_process ? g_browser_process->profile_manager() : nullptr;
}

bool IsPlainFolder(const base::FilePath& folder) {
  return !folder.empty() && !folder.IsAbsolute() &&
         !folder.ReferencesParent() && folder.BaseName() == folder &&
         folder != base::FilePath(base::FilePath::kCurrentDirectory);
}

bool MayDelete(const ProfileManager& manager, const base::FilePath& path) {
  return manager.IsAllowedProfilePath(path) && IsPlainFolder(path.BaseName()) &&
         path.BaseName() != ProfileManager::GetInitialProfileDir();
}

base::FilePath RecordedPath(ProfileManager& manager,
                            const base::FilePath& folder) {
  for (const ProfileAttributesEntry* entry :
       manager.GetProfileAttributesStorage().GetAllProfilesAttributes()) {
    if (entry->GetPath().BaseName() == folder) {
      return entry->GetPath();
    }
  }
  return base::FilePath();
}

bool IsListed(const base::FilePath& path) {
  const base::ListValue& listed =
      g_browser_process->local_state()->GetList(prefs::kProfilesDeleted);
  return std::ranges::count(listed, base::FilePathToValue(path.BaseName())) > 0;
}

void List(const base::FilePath& path) {
  if (!IsListed(path)) {
    ScopedListPrefUpdate(g_browser_process->local_state(),
                         prefs::kProfilesDeleted)
        ->Append(base::FilePathToValue(path.BaseName()));
  }
}

void Forget(const base::FilePath& path) {
  State().pending.erase(path);
  ScopedListPrefUpdate(g_browser_process->local_state(),
                       prefs::kProfilesDeleted)
      ->EraseValue(base::FilePathToValue(path.BaseName()));
}

void RemoveAppShortcuts(const base::FilePath& path) {
  web_app::internals::GetShortcutIOTaskRunner()->PostTask(
      FROM_HERE,
      base::BindOnce(&web_app::internals::DeleteAllShortcutsForProfile, path));
}

base::FilePath CacheOf(const base::FilePath& path) {
  base::FilePath cache;
  chrome::GetUserCacheDirectory(path, &cache);
  return cache;
}

bool IsGone(const base::FilePath& path) {
  return !base::PathExists(path) && !base::PathExists(CacheOf(path));
}

void AnswerIfGone(const base::FilePath& path,
                  ProfileDeletion otherwise,
                  ProfileDeletionDone done) {
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, kDiskTask, base::BindOnce(&IsGone, path),
      base::BindOnce(
          [](ProfileDeletion otherwise, ProfileDeletionDone done, bool gone) {
            std::move(done).Run(gone ? ProfileDeletion::kGone : otherwise);
          },
          otherwise, std::move(done)));
}

void Answer(const base::FilePath& path, ProfileDeletion result) {
  auto request = State().running.extract(path);
  for (ProfileDeletionDone& done : request.mapped()) {
    std::move(done).Run(result);
  }
}

bool RemoveFolders(const base::FilePath& path, bool last) {
  const bool was_gone = IsGone(path);
  const bool folder_removed = base::DeletePathRecursively(path);
  const bool removed =
      base::DeletePathRecursively(CacheOf(path)) && folder_removed;
  return removed && (was_gone || (last && IsGone(path)));
}

void RemoveUntilGone(base::FilePath path, int round, bool was_gone);

void FinishRound(base::FilePath path, int round, bool was_gone, bool gone) {
  const bool last = round + 1 == kRounds;
  if (last || (gone && was_gone)) {
    Answer(path, gone ? ProfileDeletion::kGone
                      : ProfileDeletion::kLeftForNextLaunch);
    return;
  }
  base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE,
      base::BindOnce(&RemoveUntilGone, std::move(path), round + 1, gone),
      base::Seconds(1 << round));
}

void RemoveUntilGone(base::FilePath path, int round, bool was_gone) {
  if (!Manager() || Manager()->GetProfileByPath(path)) {
    FinishRound(std::move(path), round, false, false);
    return;
  }
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, kDiskTask,
      base::BindOnce(&RemoveFolders, path, round + 1 == kRounds),
      base::BindOnce(&FinishRound, path, round, was_gone));
}

void DeleteSaved(base::FilePath path) {
  ProfileManager* manager = Manager();
  if (!manager || !State().host) {
    Answer(path, ProfileDeletion::kLeftForNextLaunch);
    return;
  }
  ProfileAttributesStorage& storage = manager->GetProfileAttributesStorage();
  if (Profile* loaded = manager->GetProfileByPath(path)) {
    State().host->ReleaseProfile(loaded);
  }
  if (manager->GetProfileByPath(path)) {
    manager->GetDeleteProfileHelper().MaybeScheduleProfileForDeletion(
        path, base::DoNothing(), ProfileMetrics::DELETE_PROFILE_SETTINGS);
  } else if (storage.GetProfileAttributesWithPath(path) &&
             ScheduleProfileDirectoryForDeletion(path)) {
    MarkProfileDirectoryForDeletion(path);
    RemoveAppShortcuts(path);
    storage.RemoveProfile(path);
  }
  RemoveUntilGone(std::move(path), 0, false);
}

void SaveUnlessLink(base::FilePath path, bool link) {
  if (link || !Manager()) {
    Answer(path, ProfileDeletion::kRefused);
    return;
  }
  State().pending.insert(path);
  PrefService* local_state = g_browser_process->local_state();
  List(path);
  if (local_state->GetFilePath(prefs::kProfileLastUsed) == path.BaseName()) {
    profiles::SetLastUsedProfile(ProfileManager::GetInitialProfileDir());
  }
  local_state->CommitPendingWrite(
      base::BindOnce(&DeleteSaved, std::move(path)));
}

void FinishLoading(base::FilePath path,
                   base::OnceCallback<void(Profile*)> done,
                   Profile* profile) {
  auto load = State().loading.extract(path);
  std::move(done).Run(profile);
  if (!load.empty()) {
    for (base::OnceClosure& waiting : load.mapped()) {
      std::move(waiting).Run();
    }
  }
}

void ForgetIfGone(const base::FilePath& path, bool gone) {
  if (gone && g_browser_process) {
    Forget(path);
  }
}

void KeepUntilGone() {
  const std::set<base::FilePath> pending = State().pending;
  for (const base::FilePath& path : pending) {
    if (!IsListed(path)) {
      List(path);
      base::ThreadPool::PostTaskAndReplyWithResult(
          FROM_HERE, kDiskTask, base::BindOnce(&IsGone, path),
          base::BindOnce(&ForgetIfGone, path));
    }
  }
}

void DeleteProfileData(const base::FilePath& folder, ProfileDeletionDone done) {
  ProfileManager* manager = Manager();
  if (!manager || !IsPlainFolder(folder)) {
    std::move(done).Run(ProfileDeletion::kRefused);
    return;
  }
  const base::FilePath asked = manager->user_data_dir().Append(folder);
  if (auto load = State().loading.find(asked); load != State().loading.end()) {
    load->second.push_back(
        base::BindOnce(&DeleteProfileData, folder, std::move(done)));
    return;
  }
  if (auto same = State().running.find(asked); same != State().running.end()) {
    same->second.push_back(std::move(done));
    return;
  }
  if (State().pending.contains(asked)) {
    AnswerIfGone(asked, ProfileDeletion::kLeftForNextLaunch, std::move(done));
    return;
  }
  const base::FilePath path = RecordedPath(*manager, folder);
  if (path.empty() || !MayDelete(*manager, path)) {
    AnswerIfGone(asked, ProfileDeletion::kRefused, std::move(done));
    return;
  }
  State().running[path].push_back(std::move(done));
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, kDiskTask, base::BindOnce(&base::IsLink, path),
      base::BindOnce(&SaveUnlessLink, path));
}

}

bool IsProfileDeletionPending(const base::FilePath& path) {
  return State().running.contains(path) || State().pending.contains(path) ||
         IsProfileDirectoryMarkedForDeletion(path);
}

void LoadProfileUnlessDeleted(const base::FilePath& path,
                              base::OnceCallback<void(Profile*)> done) {
  if (IsProfileDeletionPending(path)) {
    std::move(done).Run(nullptr);
    return;
  }
  State().loading.try_emplace(path);
  Manager()->CreateProfileAsync(
      path, base::BindOnce(&FinishLoading, path, std::move(done)));
}

ProfileDeletionParts::ProfileDeletionParts(
    std::unique_ptr<ProfileDeletionHost> host) {
  State().host = std::move(host);
}

ProfileDeletionParts::~ProfileDeletionParts() = default;

void ProfileDeletionParts::PreProfileInit() {
  ProfileManager* manager = Manager();
  PrefService* local_state = g_browser_process->local_state();
  ProfileAttributesStorage& storage = manager->GetProfileAttributesStorage();
  for (const base::Value& listed :
       local_state->GetList(prefs::kProfilesDeleted)) {
    const std::optional<base::FilePath> folder = base::ValueToFilePath(listed);
    if (!folder || !IsPlainFolder(*folder)) {
      continue;
    }
    const base::FilePath path = manager->user_data_dir().Append(*folder);
    if (!MayDelete(*manager, path)) {
      continue;
    }
    State().pending.insert(path);
    RemoveAppShortcuts(path);
    if (storage.GetProfileAttributesWithPath(path)) {
      storage.RemoveProfile(path);
    }
  }
  deleted_profiles_.Init(local_state);
  deleted_profiles_.Add(prefs::kProfilesDeleted,
                        base::BindRepeating(&KeepUntilGone));
}

void ProfileDeletionParts::PostMainMessageLoopRun() {
  deleted_profiles_.Reset();
  State().host.reset();
}

}

AC_ARGS_CALL(ac_profile_data_delete) {
  const auto& host = ardia::State().host;
  const std::optional<std::string> folder =
      host ? host->FolderOnDisk(call.String("folder")) : std::nullopt;
  ardia::DeleteProfileData(
      ardia::PathFromUTF8(folder.value_or("")),
      base::BindOnce(
          [](ardia::Reply reply, ardia::ProfileDeletion result) {
            if (result == ardia::ProfileDeletion::kRefused) {
              reply.Error("this profile's data can't be deleted");
              return;
            }
            reply.Send(base::DictValue().Set(
                "deleted", result == ardia::ProfileDeletion::kGone));
          },
          call.TakeReply()));
}
