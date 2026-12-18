#include "chrome/browser/ardia/ac_cli_control_file_policy.h"

#include <cassert>
#include <iostream>

namespace {

using namespace ardia::cli_control_file;

const std::wstring kUser = L"S-1-5-21-1004336348-1177238915-682003330-1001";
const std::wstring kOtherUser = L"S-1-5-21-1004336348-1177238915-682003330-1002";
const std::wstring kSystem(kLocalSystem);
const std::wstring kAdmins(kAdministrators);
const std::wstring kUsers = L"S-1-5-32-545";
const std::wstring kEveryone = L"S-1-1-0";
const std::wstring kAuthenticatedUsers = L"S-1-5-11";
const std::wstring kCreatorOwner = L"S-1-3-0";
const std::wstring kFolderPath =
    L"\\\\?\\C:\\Users\\me\\AppData\\Local\\Ardia\\User Data";

constexpr uint32_t kFullControl = 0x1F01FF;
constexpr uint32_t kReadAndExecute = 0x1200A9;
constexpr uint8_t kObjectInherit = 0x1;
constexpr uint8_t kContainerInherit = 0x2;
constexpr uint8_t kAllowObjectAce = 5;
constexpr uint8_t kAllowCallbackAce = 9;
constexpr uint32_t kWriteBits[] = {
    kAddFile,         kAddSubfolder, kWriteExtendedAttributes, kDeleteChild,
    kWriteAttributes, kDelete,       kWriteDacl,               kWriteOwner,
    kGenericAll,      kGenericWrite};

const Identity kStandard{kUser, kUser};
const Identity kElevated{kUser, kAdmins};

Ace Allow(const std::wstring& sid, uint32_t mask, uint8_t flags = 0) {
  return {kAllowAce, flags, mask, sid};
}

Ace Deny(const std::wstring& sid, uint32_t mask) {
  return {kDenyAce, 0, mask, sid};
}

Entry Folder(std::vector<Ace> extra = {}) {
  Entry folder{kDirectoryAttribute, 1, kPersistentAcls, kFolderPath,
               {kUser, true, false,
                {Allow(kSystem, kFullControl), Allow(kAdmins, kFullControl),
                 Allow(kUser, kFullControl)}}};
  for (Ace& ace : extra) {
    folder.security.aces.push_back(std::move(ace));
  }
  return folder;
}

Entry File() {
  return {0x20, 1, kPersistentAcls, kFolderPath + L"\\.ArdiaControl.json.0f",
          {kUser, true, true, {Allow(kUser, kFileAllAccess)}}};
}

bool Refuses(const Entry& folder, const Identity& who, std::string_view why) {
  return UnsafeFolder(folder, who).find(why) != std::string_view::npos;
}

bool Accepts(const Entry& folder, const Identity& who = kStandard) {
  return UnsafeFolder(folder, who).empty();
}

void TestLocalDrivePaths() {
  assert(IsLocalDrivePath(kFolderPath));
  assert(IsLocalDrivePath(L"\\\\?\\d:\\Ardia"));
  assert(IsLocalDrivePath(L"\\\\?\\Z:\\"));
  assert(!IsLocalDrivePath(L"\\\\?\\UNC\\server\\share\\Ardia"));
  assert(!IsLocalDrivePath(L"\\\\server\\share\\Ardia"));
  assert(!IsLocalDrivePath(L"\\\\?\\Volume{4c1b02c1-d990-11dc-99ae-806e6f6e6963}\\Ardia"));
  assert(!IsLocalDrivePath(L"\\\\.\\C:\\Ardia"));
  assert(!IsLocalDrivePath(L"C:\\Ardia"));
  assert(!IsLocalDrivePath(L"\\\\?\\C:"));
  assert(!IsLocalDrivePath(L"\\\\?\\C:Ardia"));
  assert(!IsLocalDrivePath(L"\\\\?\\1:\\Ardia"));
  assert(!IsLocalDrivePath(L"\\\\?\\"));
  assert(!IsLocalDrivePath(L""));
}

void TestSids() {
  assert(ValidSid(kUser));
  assert(ValidSid(kLocalSystem));
  assert(ValidSid(kAdministrators));
  assert(ValidSid(kEveryone));
  assert(!ValidSid(L""));
  assert(!ValidSid(L"S-1-"));
  assert(!ValidSid(L"S-1-5"));
  assert(!ValidSid(L"S-1-5-"));
  assert(!ValidSid(L"S-1--5-18"));
  assert(!ValidSid(L"S-2-5-18"));
  assert(!ValidSid(L"s-1-5-18"));
  assert(!ValidSid(L"BA"));
  assert(!ValidSid(L"S-1-5-18)(A;;FA;;;WD"));
  assert(!ValidSid(L"S-1-5-18 "));
}

void TestOwnerOnlySddl() {
  assert(OwnerOnlySddl(kUser) ==
         L"D:P(A;;FA;;;S-1-5-21-1004336348-1177238915-682003330-1001)");
  assert(OwnerOnlySddl(L"").empty());
  assert(OwnerOnlySddl(L"WD").empty());
  assert(OwnerOnlySddl(L"S-1-5-18)(A;;FA;;;WD").empty());
}

void TestFolderShape() {
  assert(Accepts(Folder()));
  assert(Accepts(Folder(), kElevated));

  Entry file = Folder();
  file.attributes = 0x20;
  assert(Refuses(file, kStandard, "isn't a folder"));

  Entry link = Folder();
  link.attributes |= kReparseAttribute;
  assert(Refuses(link, kStandard, "is a link"));

  Entry share = Folder();
  share.final_path = L"\\\\?\\UNC\\server\\share\\Ardia\\User Data";
  assert(Refuses(share, kStandard, "isn't on a local drive"));

  Entry unresolved = Folder();
  unresolved.final_path.clear();
  assert(Refuses(unresolved, kStandard, "isn't on a local drive"));

  Entry fat = Folder();
  fat.volume_flags = 0x3;
  assert(Refuses(fat, kStandard, "doesn't keep permissions"));
}

void TestFolderOwner() {
  Entry folder = Folder();
  folder.security.owner = kAdmins;
  assert(Accepts(folder, kElevated));
  assert(Refuses(folder, kStandard, "belongs to another user"));

  folder.security.owner = kOtherUser;
  assert(Refuses(folder, kStandard, "belongs to another user"));
  assert(Refuses(folder, kElevated, "belongs to another user"));

  folder.security.owner = kSystem;
  assert(Refuses(folder, kStandard, "belongs to another user"));

  folder.security.owner.clear();
  assert(Refuses(folder, kStandard, "belongs to another user"));
  assert(Refuses(folder, Identity{}, "belongs to another user"));
}

void TestFolderAccessList() {
  Entry open = Folder();
  open.security.has_dacl = false;
  open.security.aces.clear();
  assert(Refuses(open, kStandard, "has no access list"));

  Entry closed = Folder();
  closed.security.aces.clear();
  assert(Accepts(closed));

  for (const std::wstring& outsider :
       {kUsers, kEveryone, kAuthenticatedUsers, kOtherUser, kCreatorOwner,
        std::wstring()}) {
    assert(Accepts(Folder({Allow(outsider, kReadAndExecute)})));
    assert(Accepts(Folder({Allow(outsider, kReadAndExecute,
                                 kObjectInherit | kContainerInherit)})));
    assert(Refuses(Folder({Allow(outsider, kFullControl)}), kStandard,
                   "lets someone else write"));
    for (const uint32_t bit : kWriteBits) {
      assert(Refuses(Folder({Allow(outsider, kReadAndExecute | bit)}), kStandard,
                     "lets someone else write"));
      assert(Refuses(Folder({Allow(outsider, bit, kContainerInherit)}),
                     kElevated, "lets someone else write"));
      assert(Refuses(Folder({Deny(outsider, bit), Allow(outsider, bit)}),
                     kStandard, "lets someone else write"));
      assert(Accepts(Folder({Deny(outsider, bit)})));
      assert(Accepts(Folder({Allow(outsider, bit, kInheritOnlyAce)})));
      assert(Accepts(Folder({Allow(
          outsider, bit, kInheritOnlyAce | kObjectInherit | kContainerInherit)})));
    }
  }

  for (const std::wstring& trusted : {kUser, kSystem, kAdmins}) {
    for (const uint32_t bit : kWriteBits) {
      assert(Accepts(Folder({Allow(trusted, bit)})));
      assert(Accepts(Folder({Allow(trusted, bit)}), kElevated));
    }
  }

  Entry admin_owned = Folder({Allow(kAdmins, kGenericAll)});
  admin_owned.security.owner = kAdmins;
  assert(Accepts(admin_owned, kElevated));

  assert(Accepts(Folder(), Identity{kOtherUser, kAdmins}) == false);
  assert(Refuses(Folder(), Identity{kOtherUser, kOtherUser},
                 "belongs to another user"));

  Entry other_owner_ace = Folder({Allow(kOtherUser, kAddFile)});
  other_owner_ace.security.owner = kAdmins;
  assert(Refuses(other_owner_ace, kElevated, "lets someone else write"));

  for (const uint8_t type : {kAllowObjectAce, kAllowCallbackAce}) {
    assert(Refuses(Folder({Ace{type, 0, 0, std::wstring()}}), kStandard,
                   "lets someone else write"));
    assert(Refuses(Folder({Ace{type, 0, kReadAndExecute, kUser}}), kStandard,
                   "lets someone else write"));
    assert(Accepts(Folder({Ace{type, kInheritOnlyAce, kFullControl, kUsers}})));
  }
}

void TestFileStaysOwnerOnly() {
  assert(OwnerOnlyFile(File(), kStandard));

  Entry elevated = File();
  elevated.security.owner = kAdmins;
  assert(OwnerOnlyFile(elevated, kElevated));
  assert(!OwnerOnlyFile(elevated, kStandard));

  Entry folder = File();
  folder.attributes = kDirectoryAttribute;
  assert(!OwnerOnlyFile(folder, kStandard));

  Entry link = File();
  link.attributes |= kReparseAttribute;
  assert(!OwnerOnlyFile(link, kStandard));

  for (const uint32_t links : {0u, 2u, 3u}) {
    Entry linked = File();
    linked.links = links;
    assert(!OwnerOnlyFile(linked, kStandard));
  }

  Entry other_owner = File();
  other_owner.security.owner = kOtherUser;
  assert(!OwnerOnlyFile(other_owner, kStandard));

  Entry open = File();
  open.security.has_dacl = false;
  open.security.aces.clear();
  assert(!OwnerOnlyFile(open, kStandard));

  Entry inheriting = File();
  inheriting.security.dacl_protected = false;
  assert(!OwnerOnlyFile(inheriting, kStandard));

  Entry empty = File();
  empty.security.aces.clear();
  assert(!OwnerOnlyFile(empty, kStandard));

  for (const std::wstring& principal :
       {kSystem, kAdmins, kUsers, kEveryone, kOtherUser, std::wstring()}) {
    Entry granted = File();
    granted.security.aces = {Allow(principal, kFileAllAccess)};
    assert(!OwnerOnlyFile(granted, kStandard));
    assert(!OwnerOnlyFile(granted, kElevated));

    Entry shared = File();
    shared.security.aces.push_back(Allow(principal, kReadAndExecute));
    assert(!OwnerOnlyFile(shared, kStandard));

    Entry denied = File();
    denied.security.aces.insert(denied.security.aces.begin(),
                                Deny(principal, kFullControl));
    assert(!OwnerOnlyFile(denied, kStandard));
  }

  Entry admin_ace = File();
  admin_ace.security.owner = kAdmins;
  admin_ace.security.aces = {Allow(kAdmins, kFileAllAccess)};
  assert(!OwnerOnlyFile(admin_ace, kElevated));

  Entry narrowed = File();
  narrowed.security.aces = {Allow(kUser, kReadAndExecute)};
  assert(!OwnerOnlyFile(narrowed, kStandard));

  Entry flagged = File();
  flagged.security.aces = {Allow(kUser, kFileAllAccess, kInheritOnlyAce)};
  assert(!OwnerOnlyFile(flagged, kStandard));

  Entry refused = File();
  refused.security.aces = {Deny(kUser, kFileAllAccess)};
  assert(!OwnerOnlyFile(refused, kStandard));

  Entry unnamed = File();
  unnamed.security.owner.clear();
  unnamed.security.aces = {Allow(std::wstring(), kFileAllAccess)};
  assert(!OwnerOnlyFile(unnamed, Identity{}));
}

void TestGenerations() {
  assert(Publishes(7, 7));
  assert(!Publishes(0, 7));
  assert(!Publishes(8, 7));
  assert(!Publishes(7, 0));
}

}

int main() {
  TestLocalDrivePaths();
  TestSids();
  TestOwnerOnlySddl();
  TestFolderShape();
  TestFolderOwner();
  TestFolderAccessList();
  TestFileStaysOwnerOnly();
  TestGenerations();
  std::cout << "cli_control_file_policy_test: all assertions passed\n";
  return 0;
}
