#include <cstdio>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/ardia/ac_container_partitions.h"
#include "chrome/browser/ardia/ac_storage_clears.h"
#include "site_storage_tasks.h"

namespace {
std::vector<std::string> swept_container_sites;
bool container_clears_succeed = true;
}

namespace ardia {
void ClearContainerPartitions(Profile*, uint64_t, base::Time,
                              const std::string& domain, base::OnceClosure done) {
  swept_container_sites.push_back(domain);
  std::move(done).Run();
}
void ClearContainerPartitionsWithOutcome(Profile*, uint64_t, base::Time, const std::string&,
                                         base::OnceCallback<void(bool)> done) {
  std::move(done).Run(container_clears_succeed);
}
}

void ac_local_storage_write(ardia::Call& call);
void ac_browsing_data_clear(ardia::Call& call);
void ac_site_data_clear(ardia::Call& call);
void ac_registrable_domains(ardia::Call& call);

namespace {

int failures = 0;

void Expect(bool ok, const std::string& scenario, const std::string& what) {
  if (!ok) {
    ++failures;
    std::printf("FAIL %s: %s\n", scenario.c_str(), what.c_str());
  }
}

base::ListValue Pairs(int count, const std::string& prefix) {
  base::ListValue set;
  for (int i = 0; i < count; ++i) {
    set.Append(base::ListValue().Append(prefix + std::to_string(i)).Append(std::string("v")));
  }
  return set;
}

blink::mojom::StorageArea& AreaOf(Profile& profile, const std::string& origin) {
  auto& area = profile.partition.local_storage.areas[origin];
  if (!area) area = std::make_shared<blink::mojom::StorageArea>();
  return *area;
}

void Write(Profile& profile, const std::string& origin, base::ListValue set, ardia::Outcome* outcome) {
  ardia::Call call(&profile, base::DictValue().Set("origin", origin).Set("set", std::move(set)), outcome);
  ac_local_storage_write(call);
}

void ClearBrowsingData(Profile& profile, const char* type, ardia::Outcome* outcome) {
  ardia::Call call(&profile, base::DictValue().Set("types", base::ListValue().Append(std::string(type))), outcome);
  ac_browsing_data_clear(call);
}

void ClearSiteData(Profile& profile, const std::string& origin, ardia::Outcome* outcome) {
  ardia::Call call(&profile, base::DictValue().Set("origin", origin), outcome);
  ac_site_data_clear(call);
}

bool Stopped(const ardia::Outcome& outcome) {
  return outcome.ok && outcome.result.FindBool("stoppedByClear") == true;
}

bool Whole(const ardia::Outcome& outcome, int count) {
  return outcome.ok && outcome.result.FindInt("written") == count && !outcome.result.FindBool("stoppedByClear");
}

void AWriteWithNoClearLandsWhole() {
  const std::string scenario = "a carry with no clear";
  Profile profile;
  ardia::Outcome outcome;
  Write(profile, "https://example.com", Pairs(5, "k"), &outcome);
  test::RunAll();
  Expect(Whole(outcome, 5), scenario, "all five written");
  Expect(AreaOf(profile, "https://example.com").items.size() == 5, scenario, "five items stored");
}

void ClearBrowsingDataStopsARunningWrite() {
  const std::string scenario = "Clear Browsing Data while a carry is writing";
  Profile profile;
  blink::mojom::StorageArea& area = AreaOf(profile, "https://example.com");
  ardia::Outcome cleared;
  area.after_put = [&] {
    if (area.puts == 2) ClearBrowsingData(profile, "siteData", &cleared);
  };
  ardia::Outcome outcome;
  Write(profile, "https://example.com", Pairs(6, "k"), &outcome);
  test::RunAll();
  Expect(cleared.ok, scenario, "the clear finished");
  Expect(Stopped(outcome), scenario, "the write says a clear stopped it");
  Expect(outcome.result.FindInt("written") == 2, scenario,
         "only the writes that landed before the clear count, counted " +
             std::to_string(outcome.result.FindInt("written").value_or(-1)));
  Expect(area.items.empty(), scenario,
         "nothing the carry wrote outlives the clear, " + std::to_string(area.items.size()) + " left");
  Expect(area.puts == 2, scenario, "no put after the clear, " + std::to_string(area.puts) + " puts");
}

void APutAlreadySentWhenTheClearRunsIsTheLast() {
  const std::string scenario = "a put already on its way when Clear Browsing Data runs";
  Profile profile;
  blink::mojom::StorageArea& area = AreaOf(profile, "https://example.com");
  ardia::Outcome cleared;
  area.after_put = [&] {
    if (area.puts == 1) test::Post([&] { ClearBrowsingData(profile, "siteData", &cleared); });
  };
  ardia::Outcome outcome;
  Write(profile, "https://example.com", Pairs(5, "k"), &outcome);
  test::RunAll();
  Expect(cleared.ok, scenario, "the clear finished");
  Expect(area.puts == 2, scenario, "the put on its way lands, nothing after it, " + std::to_string(area.puts));
  Expect(area.items.empty(), scenario,
         "even the in-flight put is wiped before the clear completes, " + std::to_string(area.items.size()) + " left");
  Expect(Stopped(outcome), scenario, "the write says a clear stopped it");
}

void APutAlreadySentWhenClearSiteDataRunsIsRemovedByTheClear() {
  const std::string scenario = "a put already queued on StorageArea when Clear Site Data runs";
  Profile profile;
  blink::mojom::StorageArea& area = AreaOf(profile, "https://app.example.com");
  ardia::Outcome cleared;
  area.after_put = [&] {
    if (area.puts == 1) test::Post([&] { ClearSiteData(profile, "https://app.example.com", &cleared); });
  };
  ardia::Outcome outcome;
  Write(profile, "https://app.example.com", Pairs(5, "k"), &outcome);
  test::RunAll();
  Expect(cleared.ok && cleared.result.FindBool("storage") == true, scenario, "the site clear finished");
  Expect(area.puts == 2, scenario, "only the already-queued put ran, " + std::to_string(area.puts));
  Expect(area.items.empty(), scenario,
         "the already-queued put does not survive Clear Site Data, " + std::to_string(area.items.size()) + " left");
  Expect(Stopped(outcome), scenario, "the carry write reports stoppedByClear");
}

void APageWriteAfterTheClearIsKept() {
  const std::string scenario = "a page saves a value after the clear, while a stopped carry winds down";
  Profile profile;
  blink::mojom::StorageArea& area = AreaOf(profile, "https://example.com");
  ardia::Outcome cleared;
  area.after_put = [&] {
    if (area.puts == 1) {
      ClearBrowsingData(profile, "siteData", &cleared);
      test::Post([&] { test::Post([&] { area.items[{1, 'k', '0'}] = {1, 'p'}; }); });
    }
  };
  ardia::Outcome outcome;
  Write(profile, "https://example.com", Pairs(3, "k"), &outcome);
  test::RunAll();
  auto kept = area.items.find({1, 'k', '0'});
  Expect(kept != area.items.end() && kept->second == std::vector<uint8_t>{1, 'p'}, scenario,
         "the page's value is still there");
}

void ClearingOnlyHistoryLeavesAWriteRunning() {
  const std::string scenario = "clearing only history while a carry is writing";
  Profile profile;
  blink::mojom::StorageArea& area = AreaOf(profile, "https://example.com");
  ardia::Outcome cleared;
  area.after_put = [&] {
    if (area.puts == 2) ClearBrowsingData(profile, "history", &cleared);
  };
  ardia::Outcome outcome;
  Write(profile, "https://example.com", Pairs(4, "k"), &outcome);
  test::RunAll();
  Expect(Whole(outcome, 4), scenario, "all four written");
  Expect(area.items.size() == 4, scenario, "four items stored");
}

void ClearSiteDataStopsEveryOriginOfThatSiteOnly() {
  const std::string scenario = "Clear Site Data while carries for two origins of it, another site and another profile run";
  Profile profile;
  Profile other_profile;
  blink::mojom::StorageArea& app = AreaOf(profile, "https://app.example.com");
  blink::mojom::StorageArea& login = AreaOf(profile, "https://login.example.com");
  blink::mojom::StorageArea& other_site = AreaOf(profile, "https://other.net");
  blink::mojom::StorageArea& other_profiles = AreaOf(other_profile, "https://app.example.com");
  ardia::Outcome cleared;
  app.after_put = [&] {
    if (app.puts == 1) ClearSiteData(profile, "https://app.example.com", &cleared);
  };
  ardia::Outcome app_write;
  ardia::Outcome login_write;
  ardia::Outcome other_site_write;
  ardia::Outcome other_profile_write;
  Write(profile, "https://app.example.com", Pairs(3, "k"), &app_write);
  Write(profile, "https://login.example.com", Pairs(3, "k"), &login_write);
  Write(profile, "https://other.net", Pairs(3, "k"), &other_site_write);
  Write(other_profile, "https://app.example.com", Pairs(3, "k"), &other_profile_write);
  test::RunAll();
  Expect(cleared.ok && cleared.result.FindBool("storage") == true, scenario, "the clear finished");
  Expect(Stopped(app_write), scenario, "the origin being cleared stops");
  Expect(Stopped(login_write), scenario, "the other origin of the cleared site stops too");
  Expect(app.items.empty() && login.items.empty(), scenario,
         "the cleared site keeps nothing, app " + std::to_string(app.items.size()) + ", login " +
             std::to_string(login.items.size()));
  Expect(Whole(other_site_write, 3) && other_site.items.size() == 3, scenario, "another site's carry finishes");
  Expect(Whole(other_profile_write, 3) && other_profiles.items.size() == 3, scenario,
         "the same site in another profile finishes");
}

void AWriteStartedWhileASiteClearsIsStopped() {
  const std::string scenario = "a carry that starts while Clear Site Data is still running";
  Profile profile;
  ardia::Outcome cleared;
  ClearSiteData(profile, "https://example.com", &cleared);
  ardia::Outcome outcome;
  Write(profile, "https://www.example.com", Pairs(2, "k"), &outcome);
  test::RunAll();
  Expect(cleared.ok, scenario, "the clear finished");
  Expect(Stopped(outcome) && outcome.result.FindInt("written") == 0, scenario, "it writes nothing");
  Expect(AreaOf(profile, "https://www.example.com").items.empty(), scenario, "nothing stored");
}

void AWriteStartedWhileEverySiteClearsIsStopped() {
  const std::string scenario = "a carry that starts while Clear Browsing Data is still running";
  Profile profile;
  ardia::Outcome cleared;
  ClearBrowsingData(profile, "siteData", &cleared);
  ardia::Outcome outcome;
  Write(profile, "https://example.com", Pairs(2, "k"), &outcome);
  test::RunAll();
  Expect(Stopped(outcome) && outcome.result.FindInt("written") == 0, scenario, "it writes nothing");
}

void ClearBrowsingDataIsOkOnlyWhenEveryContainerClears() {
  const std::string scenario = "Clear Browsing Data and its container clears";
  Profile profile;
  ardia::Outcome cleared;
  ClearBrowsingData(profile, "cache", &cleared);
  test::RunAll();
  Expect(cleared.ok && cleared.result.FindBool("ok") == true, scenario,
         "it reports success when every container clears");
  container_clears_succeed = false;
  ardia::Outcome failed;
  ClearBrowsingData(profile, "cache", &failed);
  test::RunAll();
  container_clears_succeed = true;
  Expect(failed.replies == 1 && failed.result.FindBool("ok") == false, scenario,
         "it answers once and reports failure when a container clear fails");
}

void AWriteAfterAClearIsNotStopped() {
  const std::string scenario = "a carry that starts after a clear finished";
  Profile profile;
  ardia::Outcome cleared;
  ClearBrowsingData(profile, "siteData", &cleared);
  ardia::Outcome site_cleared;
  ClearSiteData(profile, "https://example.com", &site_cleared);
  test::RunAll();
  ardia::Outcome outcome;
  Write(profile, "https://example.com", Pairs(2, "k"), &outcome);
  test::RunAll();
  Expect(Whole(outcome, 2), scenario, "it writes everything");
}

void AClosedProfileEndsTheWriteAsClosed() {
  const std::string scenario = "the profile closes while a carry writes";
  ardia::Outcome outcome;
  auto profile = std::make_unique<Profile>();
  std::shared_ptr<blink::mojom::StorageArea> area = profile->partition.local_storage.areas["https://example.com"] =
      std::make_shared<blink::mojom::StorageArea>();
  area->after_put = [&] {
    if (area->puts == 1) test::Post([&] { profile.reset(); });
  };
  Write(*profile, "https://example.com", Pairs(4, "k"), &outcome);
  test::RunAll();
  Expect(outcome.replies == 1, scenario, "the write answers once");
  Expect(!outcome.ok && outcome.error == "profile closed", scenario,
         "it says the profile closed, not that a clear stopped it, got " + outcome.error);
  Expect(area->puts < 4, scenario, "it stops writing, " + std::to_string(area->puts) + " puts");
}

std::string DomainOf(const std::string& host) {
  Profile profile;
  ardia::Outcome outcome;
  ardia::Call call(&profile, base::DictValue().Set("hosts", base::ListValue().Append(host)), &outcome);
  ac_registrable_domains(call);
  const base::ListValue* domains = outcome.result.FindList("domains");
  if (!domains || domains->size() != 1 || !(*domains)[0].is_string()) return "<no answer>";
  return (*domains)[0].GetString();
}

void ClearSiteDataDeletesFirstPartyAndPartitionedCookiesOnly() {
  const std::string scenario = "Clear Site Data deletes first-party and embedded cookies under the site only";
  Profile profile;
  profile.partition.cookie_manager.cookies = {
      {"own", "app.example.com", ""},
      {"own_embed", "app.example.com", "https://example.com"},
      {"embed", "other.net", "https://example.com"},
      {"other", "other.net", ""},
      {"other_embed", "other.net", "https://other.net"},
      {"own_under_other", "app.example.com", "https://other.net"},
  };
  ardia::Outcome cleared;
  ClearSiteData(profile, "https://app.example.com", &cleared);
  test::RunAll();
  Expect(cleared.ok && cleared.result.FindInt("cookies") == 3, scenario,
         "first-party and partitioned cookies count as deleted, got " +
             std::to_string(cleared.result.FindInt("cookies").value_or(-1)));
  const std::string* domain = cleared.result.FindString("domain");
  Expect(domain && *domain == "example.com", scenario,
         "reply includes the authoritative registrable domain");
  const auto& left = profile.partition.cookie_manager.cookies;
  Expect(left.size() == 3 && left[0].name == "other" && left[1].name == "other_embed" &&
             left[2].name == "own_under_other",
         scenario, "only unrelated cookies survive");
}

void RegistrableDomainsCanonicalizeHosts() {
  const std::string scenario = "registrable domains of hosts in any spelling";
  for (const auto& [host, want] : std::vector<std::pair<std::string, std::string>>{
           {"www.example.com", "example.com"},
           {"Example.COM", "example.com"},
           {"App.Example.co.UK", "example.co.uk"},
           {"WWW.B\xc3\x9c" "CHER.DE", "xn--bcher-kva.de"},
           {"www.b\xc3\xbc" "cher.de", "xn--bcher-kva.de"},
           {"www.xn--bcher-kva.de", "xn--bcher-kva.de"},
           {"bad host", "bad host"},
           {"example.com:8080", "example.com:8080"},
           {"example.com/path", "example.com/path"},
           {"user@example.com", "user@example.com"},
           {"", ""}}) {
    Expect(DomainOf(host) == want, scenario, host + " gives " + want + ", got " + DomainOf(host));
  }
}

}

void ASiteClearSweepsContainersOnlyWhenAsked() {
  const std::string scenario = "a site clear and container partitions";
  swept_container_sites.clear();
  Profile profile;
  ardia::Outcome plain;
  ClearSiteData(profile, "https://www.example.com/page", &plain);
  test::RunAll();
  Expect(plain.ok, scenario, "a plain site clear answers");
  Expect(swept_container_sites.empty(), scenario, "a tab's site clear leaves containers alone");
  ardia::Outcome everywhere;
  ardia::Call call(&profile,
                   base::DictValue().Set("origin", std::string("https://www.example.com/page")).Set("containers", true),
                   &everywhere);
  ac_site_data_clear(call);
  test::RunAll();
  Expect(everywhere.ok, scenario, "a profile-wide site clear answers");
  Expect(swept_container_sites == std::vector<std::string>{"example.com"}, scenario,
         "a profile-wide site clear sweeps the site's registrable domain in every container");
}

int main() {
  AWriteWithNoClearLandsWhole();
  ASiteClearSweepsContainersOnlyWhenAsked();
  ClearBrowsingDataStopsARunningWrite();
  APutAlreadySentWhenTheClearRunsIsTheLast();
  APutAlreadySentWhenClearSiteDataRunsIsRemovedByTheClear();
  APageWriteAfterTheClearIsKept();
  ClearingOnlyHistoryLeavesAWriteRunning();
  ClearSiteDataStopsEveryOriginOfThatSiteOnly();
  AWriteStartedWhileASiteClearsIsStopped();
  AWriteStartedWhileEverySiteClearsIsStopped();
  ClearBrowsingDataIsOkOnlyWhenEveryContainerClears();
  AWriteAfterAClearIsNotStopped();
  AClosedProfileEndsTheWriteAsClosed();
  ClearSiteDataDeletesFirstPartyAndPartitionedCookiesOnly();
  RegistrableDomainsCanonicalizeHosts();
  if (failures) {
    std::printf("%d failures\n", failures);
    return 1;
  }
  std::puts("site storage scenarios passed");
  return 0;
}
