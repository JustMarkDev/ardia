#include <cstdio>
#include <cstdlib>
#include <optional>
#include <set>
#include <string>
#include <string_view>

#include "chrome/browser/ardia/ac_container_partitions.h"

namespace {

int failures = 0;

void Expect(bool ok, const std::string& scenario, const std::string& what) {
  if (!ok) {
    ++failures;
    std::printf("FAIL %s: %s\n", scenario.c_str(), what.c_str());
  }
}

std::string PartitionOf(Profile& profile, content::WebContents* contents) {
  content::StoragePartition* partition =
      profile.GetStoragePartition(contents->GetSiteInstance(), false);
  return partition ? partition->GetConfig().partition_domain() : "(unloaded)";
}

void EveryFirstPageStartsInItsContainer() {
  const char* kFirstPages[] = {
      "about:blank",          "about:blank#top",  "about:blank?x=1",
      "https://example.com/", "chrome://newtab/", "",
  };
  for (const char* spec : kFirstPages) {
    const std::string scenario =
        std::string("a container tab opening '") + spec + "'";
    Profile profile;
    const GURL first(spec);
    std::unique_ptr<content::WebContents> contents =
        ardia::NewContainerContents(&profile, "work", first);
    Expect(contents != nullptr, scenario, "the container tab opens");
    if (!contents) {
      continue;
    }
    const std::string expected = ardia::ContainerPartitionDomain("work");
    Expect(PartitionOf(profile, contents.get()) == expected, scenario,
           "its first page runs in the container's partition, not the "
           "profile's, got '" +
               PartitionOf(profile, contents.get()) + "'");
    Expect(ardia::IsInRequestedPartition(&profile, "work", contents.get()),
           scenario, "the engine sees it in the container it asked for");
    Expect(!ardia::IsInRequestedPartition(&profile, "", contents.get()),
           scenario, "the engine never takes it for a default-storage tab");
    Expect(!ardia::IsInRequestedPartition(&profile, "personal", contents.get()),
           scenario, "the engine never takes it for another container's tab");
    Expect(content::SiteInstance::ShouldAssignSiteForURL(
               contents->GetSiteInstance()->created_for()),
           scenario,
           "its site instance is made for a URL that gives it a site");
    if (first == GURL("about:blank")) {
      Expect(contents->GetController().loaded.empty(), scenario,
             "bare about:blank stays on its initial empty document, so it "
             "never commits in a site instance that reports the default "
             "partition");
    } else {
      Expect(contents->GetController().loaded.size() == 1 &&
                 contents->GetController().loaded[0] == first,
             scenario,
             "it still loads the page it was asked for, keeping any query or "
             "fragment on about:blank");
    }
  }
}

void RestoredPagesKeepTheirContainer() {
  const std::string scenario = "a restored container page";
  Profile profile;
  for (const char* spec : {"about:blank", "https://example.com/a"}) {
    scoped_refptr<content::SiteInstance> site =
        ardia::ContainerSiteInstance(&profile, "work", GURL(spec));
    Expect(static_cast<bool>(site), scenario, "a site instance is made");
    Expect(site && site->GetStoragePartitionConfig().partition_domain() ==
                       ardia::ContainerPartitionDomain("work"),
           scenario,
           std::string("restoring '") + spec +
               "' keeps the container's partition");
  }
}

void ContainersNeverShareAPartition() {
  const std::string scenario = "two containers and the default storage";
  Profile profile;
  std::set<std::string> seen;
  for (const char* container : {"work", "personal", "banking"}) {
    std::unique_ptr<content::WebContents> contents =
        ardia::NewContainerContents(&profile, container, GURL("about:blank"));
    const std::string partition =
        contents ? PartitionOf(profile, contents.get()) : "";
    Expect(ardia::IsContainerPartitionDomain(partition), scenario,
           std::string(container) + " gets a container partition");
    Expect(seen.insert(partition).second, scenario,
           std::string(container) + " gets its own partition");
  }
  Expect(!seen.contains(std::string()), scenario,
         "no container uses the default storage");
}

void PrivateAndBadContainersOpenNothing() {
  const std::string scenario = "a private profile or a bad container id";
  Profile otr;
  otr.off_the_record = true;
  Expect(!ardia::NewContainerContents(&otr, "work", GURL("about:blank")),
         scenario, "a private profile never opens a container tab");
  Profile profile;
  Expect(!ardia::NewContainerContents(&profile, "", GURL("about:blank")),
         scenario, "an empty container id opens nothing");
  Expect(!ardia::NewContainerContents(
             &profile, std::string(ardia::kMaxContainerIdBytes + 1, 'x'),
             GURL("about:blank")),
         scenario, "an over-long container id opens nothing");
}

bool IsLoaded(Profile& profile, std::string_view container) {
  return profile.GetStoragePartition(
             *ardia::ContainerPartitionConfig(&profile, container), false) !=
         nullptr;
}

void ClearsSkipAContainerWhoseFolderIsBeingDeleted() {
  for (const bool site_clear : {false, true}) {
    const std::string scenario =
        std::string(site_clear ? "a site clear" : "a profile-wide clear") +
        " while a deleted container's folder is still being deleted";
    fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work"),
                                      ardia::ContainerPartitionDomain("home")};
    Profile profile;
    std::optional<bool> deleted;
    ardia::DeleteContainerPartition(&profile, "work",
                                    [&deleted](bool ok) { deleted = ok; });
    bool cleared = false;
    ardia::ClearContainerPartitions(
        &profile, content::BrowsingDataRemover::DATA_TYPE_COOKIES,
        base::Time(), site_clear ? "example.com" : "",
        [&cleared] { cleared = true; });
    Expect(cleared, scenario, "the clear finishes");
    Expect(!IsLoaded(profile, "work"), scenario,
           "the clear never loads the container being deleted");
    Expect(IsLoaded(profile, "home"), scenario,
           "the clear still reaches every other container on disk");
    profile.RunQueuedFolderDeletes();
    Expect(deleted == true, scenario, "the deletion finishes");
    Expect(profile.folders_deleted_under_a_live_partition.empty(), scenario,
           "no folder is deleted under a loaded partition");
    Expect(!fake::ContainerFoldersOnDisk().contains(
               ardia::ContainerPartitionDomain("work")),
           scenario, "the deleted container's folder is gone");
  }
}

void ClearsReachAContainerAgainOnceItsDeletionFinished() {
  const std::string scenario = "a clear after a container deletion finished";
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  Profile profile;
  ardia::DeleteContainerPartition(&profile, "work", [](bool) {});
  profile.RunQueuedFolderDeletes();
  fake::ContainerFoldersOnDisk().insert(ardia::ContainerPartitionDomain("work"));
  ardia::ClearContainerPartitions(
      &profile, content::BrowsingDataRemover::DATA_TYPE_COOKIES, base::Time(),
      "", [] {});
  Expect(IsLoaded(profile, "work"), scenario,
         "a folder that is not being deleted is cleared as before");
}

void ADroppedCacheReplyFailsTheDeletionButStillFinishesIt() {
  const std::string scenario =
      "deleting a loaded container while the network service drops replies";
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  Profile profile;
  profile.GetStoragePartition(
      *ardia::ContainerPartitionConfig(&profile, "work"));
  fake::NetworkServiceDropsReplies() = true;
  std::optional<bool> deleted;
  ardia::DeleteContainerPartition(&profile, "work",
                                  [&deleted](bool ok) { deleted = ok; });
  Expect(!deleted.has_value(), scenario, "deletion waits for folder cleanup");
  profile.RunQueuedFolderDeletes();
  fake::NetworkServiceDropsReplies() = false;
  Expect(deleted == false, scenario,
         "the deletion finishes and reports that the cache was not cleared");
  Profile same_profile_path;
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  ardia::ClearContainerPartitions(
      &same_profile_path, content::BrowsingDataRemover::DATA_TYPE_COOKIES,
      base::Time(), "", [] {});
  Expect(IsLoaded(same_profile_path, "work"), scenario,
         "a later clear reaches the container again");
}

void ADroppedCacheReplyFailsAContainerClear() {
  const std::string scenario =
      "clearing a container's cache while the network service drops replies";
  fake::ContainerFoldersOnDisk().clear();
  Profile profile;
  ardia::ContainerClearRequest request;
  request.mask = content::StoragePartition::REMOVE_DATA_MASK_COOKIES;
  request.cache = true;
  fake::NetworkServiceDropsReplies() = true;
  std::optional<bool> cleared;
  ardia::ClearContainer(&profile, "work", request,
                        [&cleared](bool ok) { cleared = ok; });
  fake::NetworkServiceDropsReplies() = false;
  Expect(cleared == false, scenario,
         "the clear finishes and reports that the cache was not cleared");
  ardia::ClearContainer(&profile, "work", request,
                        [&cleared](bool ok) { cleared = ok; });
  Expect(cleared == true, scenario,
         "a clear whose replies all arrive reports success");
}

void ADroppedCacheReplyFailsAProfileWideClear() {
  const std::string scenario =
      "a profile-wide cache clear while the network service drops replies";
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work"),
                                    ardia::ContainerPartitionDomain("home")};
  Profile profile;
  const uint64_t cookies_and_cache =
      content::BrowsingDataRemover::DATA_TYPE_COOKIES |
      content::BrowsingDataRemover::DATA_TYPE_CACHE;
  fake::NetworkServiceDropsReplies() = true;
  std::optional<bool> cleared;
  ardia::ClearContainerPartitionsWithOutcome(
      &profile, cookies_and_cache, base::Time(), "",
      [&cleared](bool ok) { cleared = ok; });
  fake::NetworkServiceDropsReplies() = false;
  Expect(cleared == false, scenario,
         "the clear finishes and reports that the cache was not cleared");
  bool site_clear_finished = false;
  fake::NetworkServiceDropsReplies() = true;
  ardia::ClearContainerPartitions(&profile, cookies_and_cache, base::Time(),
                                  "example.com",
                                  [&site_clear_finished] {
                                    site_clear_finished = true;
                                  });
  fake::NetworkServiceDropsReplies() = false;
  Expect(site_clear_finished, scenario, "a site clear still finishes");
  ardia::ClearContainerPartitionsWithOutcome(
      &profile, cookies_and_cache, base::Time(), "",
      [&cleared](bool ok) { cleared = ok; });
  Expect(cleared == true, scenario,
         "a clear whose replies all arrive reports success");
  fake::ContainerFoldersOnDisk().clear();
  Profile empty;
  cleared.reset();
  ardia::ClearContainerPartitionsWithOutcome(
      &empty, cookies_and_cache, base::Time(), "",
      [&cleared](bool ok) { cleared = ok; });
  Expect(cleared == true, scenario,
         "a clear with no containers to reach reports success");
}

}

int main() {
  EveryFirstPageStartsInItsContainer();
  RestoredPagesKeepTheirContainer();
  ContainersNeverShareAPartition();
  PrivateAndBadContainersOpenNothing();
  ClearsSkipAContainerWhoseFolderIsBeingDeleted();
  ClearsReachAContainerAgainOnceItsDeletionFinished();
  ADroppedCacheReplyFailsTheDeletionButStillFinishesIt();
  ADroppedCacheReplyFailsAContainerClear();
  ADroppedCacheReplyFailsAProfileWideClear();
  if (failures) {
    std::printf("%d container partition scenario(s) failed\n", failures);
    return EXIT_FAILURE;
  }
  std::printf("container partition scenarios passed\n");
  return EXIT_SUCCESS;
}
