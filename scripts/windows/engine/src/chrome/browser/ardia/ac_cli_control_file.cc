// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_control_file.h"

#include <windows.h>

#include <aclapi.h>
#include <sddl.h>
#include <winternl.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

#include "base/logging.h"
#include "base/no_destructor.h"
#include "base/path_service.h"
#include "base/rand_util.h"
#include "base/strings/strcat.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/synchronization/lock.h"
#include "base/win/scoped_handle.h"
#include "chrome/browser/ardia/ac_cli_control_file_policy.h"
#include "chrome/common/chrome_paths.h"
#include "content/public/browser/devtools_socket_factory.h"
#include "net/base/net_errors.h"
#include "net/log/net_log_source.h"
#include "net/socket/tcp_server_socket.h"

namespace ardia {
namespace {

namespace policy = cli_control_file;

static_assert(policy::kDirectoryAttribute == FILE_ATTRIBUTE_DIRECTORY &&
              policy::kReparseAttribute == FILE_ATTRIBUTE_REPARSE_POINT &&
              policy::kPersistentAcls == FILE_PERSISTENT_ACLS &&
              policy::kAllowAce == ACCESS_ALLOWED_ACE_TYPE &&
              policy::kDenyAce == ACCESS_DENIED_ACE_TYPE &&
              policy::kInheritOnlyAce == INHERIT_ONLY_ACE &&
              policy::kFileAllAccess == FILE_ALL_ACCESS);
static_assert(policy::kFolderWriteAccess ==
              (FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY | FILE_WRITE_EA |
               FILE_DELETE_CHILD | FILE_WRITE_ATTRIBUTES | DELETE | WRITE_DAC |
               WRITE_OWNER | GENERIC_ALL | GENERIC_WRITE));

constexpr DWORD kShareAll =
    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

struct LocalFreer {
  void operator()(void* block) const { ::LocalFree(block); }
};
using Local = std::unique_ptr<void, LocalFreer>;

struct RenameInfo {
  ULONG flags;
  HANDLE root;
  ULONG name_bytes;
  std::array<wchar_t, MAX_PATH> name;
};
static_assert(offsetof(RenameInfo, root) == sizeof(void*));
static_assert(offsetof(RenameInfo, name) == sizeof(void*) * 2 + sizeof(ULONG));

base::Lock& FolderLock() {
  static base::NoDestructor<base::Lock> lock;
  return *lock;
}

std::atomic<uint64_t> g_live_generation{0};

base::win::ScopedHandle& PublishedFolder() {
  static base::NoDestructor<base::win::ScopedHandle> folder;
  return *folder;
}

std::string LastErrorText() {
  return logging::SystemErrorCodeToString(::GetLastError());
}

template <typename Call>
Call NtCall(const char* name) {
  HMODULE ntdll = ::GetModuleHandleW(L"ntdll.dll");
  return ntdll ? reinterpret_cast<Call>(::GetProcAddress(ntdll, name))
               : nullptr;
}

bool NtSucceeded(LONG status) {
  if (status >= 0) {
    return true;
  }
  const auto win32 = NtCall<ULONG(NTAPI*)(LONG)>("RtlNtStatusToDosError");
  ::SetLastError(win32 ? win32(status) : ERROR_GEN_FAILURE);
  return false;
}

std::wstring SidText(PSID sid) {
  wchar_t* raw = nullptr;
  if (!sid || !::ConvertSidToStringSidW(sid, &raw)) {
    return std::wstring();
  }
  const Local text(raw);
  return raw;
}

std::wstring TokenSid(HANDLE token, TOKEN_INFORMATION_CLASS what) {
  union {
    TOKEN_USER user;
    TOKEN_OWNER owner;
    std::array<char, sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE> room;
  } info;
  DWORD size = 0;
  if (!::GetTokenInformation(token, what, &info, sizeof(info), &size)) {
    return std::wstring();
  }
  return SidText(what == TokenUser ? info.user.User.Sid : info.owner.Owner);
}

std::optional<policy::Identity> ProcessIdentity() {
  static base::NoDestructor<base::Lock> lock;
  static base::NoDestructor<std::optional<policy::Identity>> cached;
  base::AutoLock hold(*lock);
  if (!cached->has_value()) {
    HANDLE raw = nullptr;
    if (!::OpenProcessToken(::GetCurrentProcess(), TOKEN_QUERY, &raw)) {
      return std::nullopt;
    }
    const base::win::ScopedHandle token(raw);
    policy::Identity who{TokenSid(token.get(), TokenUser),
                         TokenSid(token.get(), TokenOwner)};
    if (!policy::ValidSid(who.user) || !policy::ValidSid(who.owner)) {
      return std::nullopt;
    }
    *cached = std::move(who);
  }
  return *cached;
}

std::optional<policy::Security> SecurityOf(HANDLE handle) {
  PSID owner = nullptr;
  PACL dacl = nullptr;
  PSECURITY_DESCRIPTOR raw = nullptr;
  SECURITY_DESCRIPTOR_CONTROL control = 0;
  DWORD revision = 0;
  const DWORD failed = ::GetSecurityInfo(
      handle, SE_FILE_OBJECT,
      OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, &owner, nullptr,
      &dacl, nullptr, &raw);
  const Local descriptor(raw);
  if (failed != ERROR_SUCCESS) {
    ::SetLastError(failed);
    return std::nullopt;
  }
  if (!::GetSecurityDescriptorControl(raw, &control, &revision)) {
    return std::nullopt;
  }
  policy::Security security{SidText(owner), dacl != nullptr,
                            (control & SE_DACL_PROTECTED) != 0, {}};
  for (DWORD index = 0; dacl && index < dacl->AceCount; ++index) {
    void* found = nullptr;
    if (!::GetAce(dacl, index, &found)) {
      return std::nullopt;
    }
    auto* ace = static_cast<ACCESS_ALLOWED_ACE*>(found);
    const BYTE type = ace->Header.AceType;
    const bool has_sid =
        type == ACCESS_ALLOWED_ACE_TYPE || type == ACCESS_DENIED_ACE_TYPE;
    security.aces.push_back(
        {type, ace->Header.AceFlags, has_sid ? ace->Mask : 0,
         has_sid ? SidText(&ace->SidStart) : std::wstring()});
  }
  return security;
}

std::optional<policy::Entry> EntryOf(HANDLE handle) {
  BY_HANDLE_FILE_INFORMATION info{};
  DWORD volume_flags = 0;
  if (!::GetFileInformationByHandle(handle, &info) ||
      !::GetVolumeInformationByHandleW(handle, nullptr, 0, nullptr, nullptr,
                                       &volume_flags, nullptr, 0)) {
    return std::nullopt;
  }
  std::array<wchar_t, 512> stack_path{};
  constexpr DWORD kPathFlags = VOLUME_NAME_DOS | FILE_NAME_NORMALIZED;
  DWORD length = ::GetFinalPathNameByHandleW(
      handle, stack_path.data(), static_cast<DWORD>(stack_path.size()),
      kPathFlags);
  if (length == 0) {
    return std::nullopt;
  }
  std::wstring final_path;
  if (length < stack_path.size()) {
    final_path.assign(stack_path.data(), length);
  } else {
    if (length > 32768) {
      ::SetLastError(ERROR_BUFFER_OVERFLOW);
      return std::nullopt;
    }
    final_path.resize(length);
    const DWORD written = ::GetFinalPathNameByHandleW(
        handle, final_path.data(), static_cast<DWORD>(final_path.size()),
        kPathFlags);
    if (written == 0 || written >= final_path.size()) {
      if (written >= final_path.size()) {
        ::SetLastError(ERROR_BUFFER_OVERFLOW);
      }
      return std::nullopt;
    }
    final_path.resize(written);
  }
  std::optional<policy::Security> security = SecurityOf(handle);
  if (!security) {
    return std::nullopt;
  }
  return policy::Entry{info.dwFileAttributes, info.nNumberOfLinks, volume_flags,
                       std::move(final_path), std::move(*security)};
}

bool WriteAll(HANDLE file, std::string_view rest) {
  while (!rest.empty()) {
    DWORD stored = 0;
    if (!::WriteFile(file, rest.data(),
                     static_cast<DWORD>(std::min<size_t>(rest.size(), 65536)),
                     &stored, nullptr) ||
        stored == 0) {
      return false;
    }
    rest.remove_prefix(stored);
  }
  return ::FlushFileBuffers(file) != FALSE;
}

bool Dispose(HANDLE file) {
  constexpr ULONG kFileDispositionInformationEx = 64;
  constexpr ULONG kFileDispositionDelete = 0x1;
  constexpr ULONG kFileDispositionPosixSemantics = 0x2;
  static const auto set = NtCall<LONG(NTAPI*)(HANDLE, IO_STATUS_BLOCK*, void*,
                                              ULONG, ULONG)>(
      "NtSetInformationFile");
  if (set) {
    ULONG flags = kFileDispositionDelete | kFileDispositionPosixSemantics;
    IO_STATUS_BLOCK io{};
    if (set(file, &io, &flags, sizeof(flags), kFileDispositionInformationEx) >=
        0) {
      return true;
    }
  }
  FILE_DISPOSITION_INFO disposition{};
  disposition.DeleteFile = TRUE;
  return ::SetFileInformationByHandle(file, FileDispositionInfo, &disposition,
                                      sizeof(disposition)) != FALSE;
}

bool RenameInto(HANDLE folder, HANDLE file, const std::wstring& name) {
  constexpr ULONG kFileRenameInformation = 10;
  constexpr ULONG kFileRenameInformationEx = 65;
  constexpr ULONG kReplaceIfExists = 0x1;
  constexpr ULONG kPosixSemantics = 0x2;
  static const auto set = NtCall<LONG(NTAPI*)(HANDLE, IO_STATUS_BLOCK*, void*,
                                              ULONG, ULONG)>(
      "NtSetInformationFile");
  RenameInfo info{kReplaceIfExists | kPosixSemantics, folder,
                  static_cast<ULONG>(name.size() * sizeof(wchar_t)), {}};
  if (!set || name.empty() || name.size() > info.name.size()) {
    ::SetLastError(ERROR_INVALID_NAME);
    return false;
  }
  name.copy(info.name.data(), info.name.size());
  IO_STATUS_BLOCK io{};
  if (set(file, &io, &info, sizeof(info), kFileRenameInformationEx) >= 0) {
    return true;
  }
  info.flags = kReplaceIfExists;
  return NtSucceeded(
      set(file, &io, &info, sizeof(info), kFileRenameInformation));
}

constexpr ULONG kObjCaseInsensitive = 0x00000040;
constexpr ULONG kFileCreate = 0x00000002;
constexpr ULONG kFileNonDirectoryFile = 0x00000040;
constexpr ULONG kFileSynchronousIoNonalert = 0x00000020;
constexpr ULONG kFileOpenReparsePoint = 0x00200000;

base::win::ScopedHandle CreateChild(HANDLE folder,
                                    std::wstring name,
                                    PSECURITY_DESCRIPTOR security) {
  static const auto create = NtCall<LONG(NTAPI*)(
      HANDLE*, ACCESS_MASK, OBJECT_ATTRIBUTES*, IO_STATUS_BLOCK*,
      LARGE_INTEGER*, ULONG, ULONG, ULONG, ULONG, void*, ULONG)>(
      "NtCreateFile");
  if (!create || name.empty() || name.size() > MAX_PATH ||
      name.find_first_of(L"\\/") != std::wstring::npos) {
    ::SetLastError(ERROR_INVALID_NAME);
    return base::win::ScopedHandle();
  }
  const USHORT bytes = static_cast<USHORT>(name.size() * sizeof(wchar_t));
  UNICODE_STRING leaf{bytes, bytes, name.data()};
  OBJECT_ATTRIBUTES attributes;
  InitializeObjectAttributes(&attributes, &leaf, kObjCaseInsensitive, folder,
                             security);
  IO_STATUS_BLOCK io{};
  HANDLE file = nullptr;
  if (!NtSucceeded(create(
          &file,
          FILE_GENERIC_WRITE | DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES |
              SYNCHRONIZE,
          &attributes, &io, nullptr, FILE_ATTRIBUTE_NORMAL, 0, kFileCreate,
          kFileOpenReparsePoint | kFileNonDirectoryFile |
              kFileSynchronousIoNonalert,
          nullptr, 0))) {
    return base::win::ScopedHandle();
  }
  return base::win::ScopedHandle(file);
}

base::win::ScopedHandle OpenChild(HANDLE folder, std::wstring name) {
  static const auto open =
      NtCall<LONG(NTAPI*)(HANDLE*, ACCESS_MASK, OBJECT_ATTRIBUTES*,
                          IO_STATUS_BLOCK*, ULONG, ULONG)>("NtOpenFile");
  if (!open || name.empty() || name.size() > MAX_PATH ||
      name.find_first_of(L"\\/") != std::wstring::npos) {
    ::SetLastError(ERROR_INVALID_NAME);
    return base::win::ScopedHandle();
  }
  const USHORT bytes = static_cast<USHORT>(name.size() * sizeof(wchar_t));
  UNICODE_STRING leaf{bytes, bytes, name.data()};
  OBJECT_ATTRIBUTES attributes;
  InitializeObjectAttributes(&attributes, &leaf, kObjCaseInsensitive, folder,
                             nullptr);
  IO_STATUS_BLOCK io{};
  HANDLE file = nullptr;
  if (!NtSucceeded(open(&file, DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                        &attributes, &io, kShareAll,
                        kFileOpenReparsePoint | kFileNonDirectoryFile |
                            kFileSynchronousIoNonalert))) {
    return base::win::ScopedHandle();
  }
  return base::win::ScopedHandle(file);
}

void DeleteRegular(const base::win::ScopedHandle& file,
                   const base::FilePath& path) {
  BY_HANDLE_FILE_INFORMATION info{};
  const bool settled =
      file.is_valid() && ::GetFileInformationByHandle(file.get(), &info) &&
      ((info.dwFileAttributes &
        (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0 ||
       Dispose(file.get()));
  const DWORD error = ::GetLastError();
  if (!settled && error != ERROR_FILE_NOT_FOUND &&
      error != ERROR_PATH_NOT_FOUND && error != ERROR_ACCESS_DENIED &&
      error != ERROR_DIRECTORY) {
    PLOG(ERROR) << "[ardia] can't delete " << path;
  }
}

}

base::FilePath ControlFilePath() {
  base::FilePath dir;
  if (!base::PathService::Get(chrome::DIR_USER_DATA, &dir)) {
    return base::FilePath();
  }
  return dir.Append(FILE_PATH_LITERAL("ArdiaControl.json"));
}

void SetLiveGeneration(uint64_t generation) {
  g_live_generation.store(generation, std::memory_order_seq_cst);
}

std::string WriteControlFile(const base::FilePath& path,
                             const std::string& contents,
                             uint64_t generation) {
  if (path.empty()) {
    return "Ardia has no data folder.";
  }
  const base::FilePath dir_path = path.DirName();
  const std::string shown_dir = base::WideToUTF8(dir_path.value());
  const std::string failed =
      base::StrCat({"Couldn't write ", base::WideToUTF8(path.value()), ": "});
  const std::optional<policy::Identity> who = ProcessIdentity();
  if (!who) {
    return failed + "Ardia couldn't read which Windows account runs it";
  }
  base::win::ScopedHandle dir(::CreateFileW(
      dir_path.value().c_str(),
      FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_ADD_FILE | READ_CONTROL,
      kShareAll, nullptr, OPEN_EXISTING,
      FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr));
  if (!dir.is_valid()) {
    return base::StrCat({"Couldn't open ", shown_dir, ": ", LastErrorText()});
  }
  const std::optional<policy::Entry> folder = EntryOf(dir.get());
  if (!folder) {
    return base::StrCat({"Couldn't read ", shown_dir, ": ", LastErrorText()});
  }
  if (const std::string_view unsafe = policy::UnsafeFolder(*folder, *who);
      !unsafe.empty()) {
    return base::StrCat({shown_dir, unsafe});
  }
  PSECURITY_DESCRIPTOR raw = nullptr;
  if (!::ConvertStringSecurityDescriptorToSecurityDescriptorW(
          policy::OwnerOnlySddl(who->user).c_str(), SDDL_REVISION_1, &raw,
          nullptr)) {
    return failed + LastErrorText();
  }
  const Local owner_only(raw);
  const std::wstring name = path.BaseName().value();
  const std::wstring temp =
      L"." + name + L"." +
      base::ASCIIToWide(base::HexEncode(base::RandBytesAsVector(8)));
  const base::win::ScopedHandle file = CreateChild(dir.get(), temp, raw);
  if (!file.is_valid()) {
    return failed + LastErrorText();
  }
  const std::optional<policy::Entry> made =
      ::GetFileType(file.get()) == FILE_TYPE_DISK ? EntryOf(file.get())
                                                  : std::nullopt;
  std::string error;
  if (!made || !policy::OwnerOnlyFile(*made, *who)) {
    error = "it couldn't be made readable only by you";
  } else if (!WriteAll(file.get(), contents)) {
    error = LastErrorText();
  } else if (!policy::Publishes(
                 g_live_generation.load(std::memory_order_seq_cst),
                 generation)) {
    Dispose(file.get());
    return "The control server stopped.";
  } else if (!RenameInto(dir.get(), file.get(), name)) {
    error = LastErrorText();
  } else if (!policy::Publishes(
                 g_live_generation.load(std::memory_order_seq_cst),
                 generation)) {
    if (!Dispose(file.get())) {
      base::AutoLock hold(FolderLock());
      PublishedFolder() = std::move(dir);
    }
    return "The control server stopped.";
  } else {
    base::AutoLock hold(FolderLock());
    PublishedFolder() = std::move(dir);
    return std::string();
  }
  Dispose(file.get());
  return failed + error;
}

void DeleteStaleControlFile(const base::FilePath& path) {
  if (path.empty()) {
    return;
  }
  DeleteRegular(base::win::ScopedHandle(::CreateFileW(
                    path.value().c_str(), DELETE | FILE_READ_ATTRIBUTES,
                    kShareAll, nullptr, OPEN_EXISTING,
                    FILE_FLAG_OPEN_REPARSE_POINT, nullptr)),
                path);
}

void DeleteControlFile(const base::FilePath& path) {
  base::win::ScopedHandle published;
  {
    base::AutoLock hold(FolderLock());
    published = std::move(PublishedFolder());
  }
  if (path.empty() || !published.is_valid()) {
    return;
  }
  DeleteRegular(OpenChild(published.get(), path.BaseName().value()), path);
}

namespace {

constexpr int kLoopbackBacklog = 10;

class LoopbackSocketFactory : public content::DevToolsSocketFactory {
 public:
  std::unique_ptr<net::ServerSocket> CreateForHttpServer() override {
    auto socket =
        std::make_unique<net::TCPServerSocket>(nullptr, net::NetLogSource());
    if (socket->ListenWithAddressAndPort("127.0.0.1", 0, kLoopbackBacklog) !=
        net::OK) {
      return nullptr;
    }
    return socket;
  }

  std::unique_ptr<net::ServerSocket> CreateForTethering(
      std::string*) override {
    return nullptr;
  }
};

}

std::unique_ptr<content::DevToolsSocketFactory> MakeLoopbackSocketFactory() {
  return std::make_unique<LoopbackSocketFactory>();
}

}
