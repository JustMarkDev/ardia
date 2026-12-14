#include <cstdio>
#include <cstdlib>
#include <set>
#include <string>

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

}

int main() {
  EveryFirstPageStartsInItsContainer();
  RestoredPagesKeepTheirContainer();
  ContainersNeverShareAPartition();
  PrivateAndBadContainersOpenNothing();
  if (failures) {
    std::printf("%d container partition scenario(s) failed\n", failures);
    return EXIT_FAILURE;
  }
  std::printf("container partition scenarios passed\n");
  return EXIT_SUCCESS;
}
