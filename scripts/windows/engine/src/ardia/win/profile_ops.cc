#include "ardia/win/profile_ops.h"

#include <windows.h>

#include <optional>
#include <string>
#include <string_view>
#include <utility>

#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_profile_ops.h"
#include "ardia/win/profile_op_policy.h"
#include "ardia/win/profiles.h"
#include "base/base_paths.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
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

bool SupportedProfileOp(std::string_view op) {
  return op == "loadComponentExtension" || op == "load" || op == "info" ||
         op == "setFlag" || op == "warmSpareRenderer" || op == "fetchIcon";
}

}

void RunProfileOp(base::DictValue args, Reply reply) {
  const std::string* op = args.FindString("op");
  if (!op || !SupportedProfileOp(*op)) {
    std::move(reply).Run(ardia::desktop::ErrorDict("unsupported"));
    return;
  }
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
  options.is_shutting_down =
      base::BindRepeating(&browser_shutdown::HasShutdownStarted);
  ardia::desktop::DispatchDesktopProfileOp(args, std::move(reply),
                                           std::move(options));
}

}
