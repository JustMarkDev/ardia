#include "ardia/win/profile_ops.h"

#include <windows.h>

#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_profile_ops.h"
#include "ardia/win/ac_calls.h"
#include "ardia/win/private_sessions.h"
#include "ardia/win/profile_op_policy.h"
#include "ardia/win/profiles.h"
#include "base/base_paths.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/path_service.h"
#include "base/win/scoped_handle.h"
#include "chrome/browser/lifetime/browser_shutdown.h"

namespace ardia_win {

namespace {

std::optional<std::wstring> FinalPath(const base::FilePath& path) {
  base::win::ScopedHandle handle(::CreateFileW(
      path.value().c_str(), FILE_READ_ATTRIBUTES,
      FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr,
      OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, nullptr));
  if (!handle.is_valid()) {
    return std::nullopt;
  }
  std::wstring buffer(MAX_PATH, L'\0');
  for (int attempt = 0; attempt < 2; ++attempt) {
    const DWORD length = ::GetFinalPathNameByHandleW(
        handle.get(), buffer.data(), static_cast<DWORD>(buffer.size()),
        FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
    if (length == 0) {
      return std::nullopt;
    }
    if (length < buffer.size()) {
      buffer.resize(length);
      return profile_op::WithoutLongPrefix(buffer);
    }
    buffer.assign(length + 1, L'\0');
  }
  return std::nullopt;
}

std::optional<base::FilePath> CanonicalPath(const base::FilePath& path) {
  std::optional<std::wstring> final = FinalPath(path);
  return final ? std::optional<base::FilePath>(base::FilePath(*final))
               : std::nullopt;
}

std::optional<base::FilePath> BundledExtensionsFolder() {
  base::FilePath launcher;
  if (!base::PathService::Get(base::FILE_EXE, &launcher)) {
    return std::nullopt;
  }
  return CanonicalPath(
      launcher.DirName().Append(L"Resources").Append(L"Extensions"));
}

void ProfileServiceReplied(void* context, const char* json) {
  std::unique_ptr<Reply> reply(static_cast<Reply*>(context));
  if (!reply || !*reply) {
    return;
  }
  std::optional<base::DictValue> result = base::JSONReader::ReadDict(
      json && *json ? json : "{}", base::JSON_PARSE_RFC);
  std::move(*reply).Run(result ? std::move(*result) : Error("bad reply"));
}

}

void RunProfileOp(base::DictValue args, Reply reply) {
  PrivateSessions::Get();
  auto shared_reply = std::make_shared<Reply>(std::move(reply));
  ardia::desktop::DesktopProfileOpOptions options;
  options.bundled_folder = base::BindOnce(&BundledExtensionsFolder);
  options.canonical_path = base::BindRepeating(&CanonicalPath);
  options.inside_folder = base::BindRepeating(
      [](const base::FilePath& folder, const base::FilePath& root) {
        return profile_op::InsideFolder(folder.value(), root.value());
      });
  options.is_manifest_of = base::BindRepeating(
      [](const base::FilePath& root, const base::FilePath& manifest) {
        return profile_op::IsManifestOf(root.value(), manifest.value());
      });
  options.same_path = base::BindRepeating(
      [](const base::FilePath& a, const base::FilePath& b) {
        return base::FilePath::CompareEqualIgnoreCase(a.value(), b.value());
      });
  options.profile_directory = ProfileDirectoryMapping();
  options.release_session = base::BindRepeating([](std::string_view profile) {
    PrivateSessions::Get()->Release(std::string(profile), true,
                                    ProfileDirectoryMapping());
  });
  options.service_call = base::BindRepeating(
      [](std::shared_ptr<Reply> shared_reply, std::string_view service,
         const std::string& directory, const std::string& arguments) {
        ac_engine_call_t call = FindEngineCall(service);
        if (!call) {
          if (*shared_reply) {
            std::move(*shared_reply).Run(Error("unknown call"));
          }
          return;
        }
        if (!*shared_reply) {
          return;
        }
        call(directory.c_str(), arguments.c_str(), &ProfileServiceReplied,
             new Reply(std::move(*shared_reply)));
      },
      shared_reply);
  options.is_shutting_down =
      base::BindRepeating(&browser_shutdown::HasShutdownStarted);
  ardia::desktop::DispatchDesktopProfileOp(
      args,
      base::BindOnce(
          [](std::shared_ptr<Reply> shared_reply, base::DictValue result) {
            if (*shared_reply) {
              std::move(*shared_reply).Run(std::move(result));
            }
          },
          shared_reply),
      std::move(options));
}

}
