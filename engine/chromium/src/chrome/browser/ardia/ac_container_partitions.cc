// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_container_partitions.h"

#include <algorithm>
#include <cmath>
#include <memory>
#include <set>
#include <utility>
#include <vector>

#include "base/barrier_callback.h"
#include "base/containers/span.h"
#include "base/files/file_enumerator.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/functional/callback.h"
#include "base/functional/callback_helpers.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/string_util.h"
#include "base/task/thread_pool.h"
#include "chrome/browser/ardia/ac_storage_clears.h"
#include "chrome/browser/profiles/profile.h"
#include "content/public/browser/browsing_data_filter_builder.h"
#include "content/public/browser/browsing_data_remover.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/site_instance.h"
#include "content/public/browser/storage_partition.h"
#include "content/public/browser/storage_partition_config.h"
#include "content/public/browser/web_contents.h"
#include "crypto/hash.h"
#include "mojo/public/cpp/bindings/callback_helpers.h"
#include "services/network/public/mojom/clear_data_filter.mojom.h"
#include "services/network/public/mojom/cookie_manager.mojom.h"
#include "services/network/public/mojom/network_context.mojom.h"
#include "ui/base/page_transition_types.h"

namespace ardia {
namespace {

constexpr size_t kPartitionHashBytes = 16;

constexpr uint32_t kContainerSiteData =
    content::StoragePartition::REMOVE_DATA_MASK_COOKIES |
    content::StoragePartition::REMOVE_DATA_MASK_LOCAL_STORAGE |
    content::StoragePartition::REMOVE_DATA_MASK_INDEXEDDB |
    content::StoragePartition::REMOVE_DATA_MASK_FILE_SYSTEMS |
    content::StoragePartition::REMOVE_DATA_MASK_SERVICE_WORKERS |
    content::StoragePartition::REMOVE_DATA_MASK_CACHE_STORAGE |
    content::StoragePartition::REMOVE_DATA_MASK_BACKGROUND_FETCH |
    content::StoragePartition::REMOVE_DATA_MASK_MEDIA_LICENSES |
    content::StoragePartition::REMOVE_DATA_MASK_INTEREST_GROUPS |
    content::StoragePartition::REMOVE_DATA_MASK_DEVICE_BOUND_SESSIONS;

uint32_t PartitionMaskFor(uint64_t remover_mask) {
  using Remover = content::BrowsingDataRemover;
  using Partition = content::StoragePartition;
  constexpr std::pair<uint64_t, uint32_t> kTypes[] = {
      {Remover::DATA_TYPE_COOKIES, Partition::REMOVE_DATA_MASK_COOKIES},
      {Remover::DATA_TYPE_LOCAL_STORAGE,
       Partition::REMOVE_DATA_MASK_LOCAL_STORAGE},
      {Remover::DATA_TYPE_INDEXED_DB, Partition::REMOVE_DATA_MASK_INDEXEDDB},
      {Remover::DATA_TYPE_FILE_SYSTEMS,
       Partition::REMOVE_DATA_MASK_FILE_SYSTEMS},
      {Remover::DATA_TYPE_SERVICE_WORKERS,
       Partition::REMOVE_DATA_MASK_SERVICE_WORKERS},
      {Remover::DATA_TYPE_CACHE_STORAGE,
       Partition::REMOVE_DATA_MASK_CACHE_STORAGE},
      {Remover::DATA_TYPE_BACKGROUND_FETCH,
       Partition::REMOVE_DATA_MASK_BACKGROUND_FETCH},
      {Remover::DATA_TYPE_MEDIA_LICENSES,
       Partition::REMOVE_DATA_MASK_MEDIA_LICENSES},
      {Remover::DATA_TYPE_INTEREST_GROUPS,
       Partition::REMOVE_DATA_MASK_INTEREST_GROUPS},
      {Remover::DATA_TYPE_DEVICE_BOUND_SESSIONS,
       Partition::REMOVE_DATA_MASK_DEVICE_BOUND_SESSIONS},
  };
  uint32_t mask = 0;
  for (const auto& [remover, partition] : kTypes) {
    if (remover_mask & remover) {
      mask |= partition;
    }
  }
  return mask;
}

content::StoragePartitionConfig DomainConfig(Profile* profile,
                                             const std::string& domain) {
  return content::StoragePartitionConfig::Create(profile, domain,
                                                 std::string(), false);
}

std::unique_ptr<content::BrowsingDataFilterBuilder> SiteFilter(
    const std::string& domain) {
  if (domain.empty()) {
    return nullptr;
  }
  auto filter = content::BrowsingDataFilterBuilder::Create(
      content::BrowsingDataFilterBuilder::Mode::kDelete);
  filter->AddRegisterableDomain(domain);
  return filter;
}

void ReportAllSucceeded(base::OnceCallback<void(bool)> done,
                        std::vector<bool> outcomes) {
  std::move(done).Run(std::ranges::find(outcomes, false) == outcomes.end());
}

void IgnoreOutcome(base::OnceClosure done, bool) {
  std::move(done).Run();
}

void ClearPartition(content::StoragePartition* partition,
                    uint32_t mask,
                    bool cache,
                    base::Time begin,
                    base::Time end,
                    const std::string& domain,
                    base::OnceCallback<void(bool)> done) {
  const std::unique_ptr<content::BrowsingDataFilterBuilder> filter =
      SiteFilter(domain);
  base::RepeatingCallback<void(bool)> barrier = base::BarrierCallback<bool>(
      (mask ? 1 : 0) + (cache ? 2 : 0),
      base::BindOnce(&ReportAllSucceeded, std::move(done)));
  if (mask) {
    partition->ClearData(mask, filter.get(), {},
                         filter ? filter->BuildCookieDeletionFilter()
                                : network::mojom::CookieDeletionFilter::New(),
                         false, begin, end, base::BindOnce(barrier, true));
  }
  if (cache) {
    partition->GetNetworkContext()->ClearHttpCache(
        begin, end, filter ? filter->BuildNetworkServiceFilter() : nullptr,
        mojo::WrapCallbackWithDropHandler(base::BindOnce(barrier, true),
                                          base::BindOnce(barrier, false)));
    partition->ClearCodeCaches(
        begin, end,
        filter ? filter->BuildUrlFilter()
               : base::RepeatingCallback<bool(const GURL&)>(),
        base::BindOnce(barrier, true));
  }
}

using ObliteratingPartition = std::pair<base::FilePath, std::string>;

std::multiset<ObliteratingPartition>& ObliteratingPartitions() {
  static base::NoDestructor<std::multiset<ObliteratingPartition>> obliterating;
  return *obliterating;
}

bool IsObliterating(Profile* profile, const std::string& domain) {
  return ObliteratingPartitions().contains({profile->GetPath(), domain});
}

void FinishObliterating(ObliteratingPartition obliterated,
                        base::OnceCallback<void(bool)> done,
                        std::vector<bool> outcomes) {
  std::multiset<ObliteratingPartition>& obliterating = ObliteratingPartitions();
  obliterating.erase(obliterating.find(obliterated));
  ReportAllSucceeded(std::move(done), std::move(outcomes));
}

std::vector<std::string> ContainerDomainsOnDisk(base::FilePath root) {
  std::vector<std::string> domains;
  base::FileEnumerator listed(root, false, base::FileEnumerator::DIRECTORIES);
  for (base::FilePath path = listed.Next(); !path.empty();
       path = listed.Next()) {
    const std::string name = path.BaseName().MaybeAsASCII();
    if (IsContainerPartitionDomain(name)) {
      domains.push_back(name);
    }
  }
  return domains;
}

void ClearContainerDomains(base::WeakPtr<Profile> profile,
                           uint32_t mask,
                           bool clear_cache,
                           base::Time begin,
                           std::string site_domain,
                           base::OnceCallback<void(bool)> done,
                           std::vector<std::string> on_disk) {
  if (!profile) {
    std::move(done).Run(false);
    return;
  }
  std::set<std::string> domains(on_disk.begin(), on_disk.end());
  profile->ForEachLoadedStoragePartition(
      [&domains](content::StoragePartition* partition) {
        const std::string& domain = partition->GetConfig().partition_domain();
        if (IsContainerPartitionDomain(domain)) {
          domains.insert(domain);
        }
      });
  std::erase_if(domains, [&profile](const std::string& domain) {
    return IsObliterating(profile.get(), domain);
  });
  if (domains.empty()) {
    std::move(done).Run(true);
    return;
  }
  base::RepeatingCallback<void(bool)> barrier = base::BarrierCallback<bool>(
      domains.size(), base::BindOnce(&ReportAllSucceeded, std::move(done)));
  for (const std::string& domain : domains) {
    content::StoragePartition* partition =
        profile->GetStoragePartition(DomainConfig(profile.get(), domain));
    if (!partition) {
      barrier.Run(false);
      continue;
    }
    ClearPartition(partition, mask, clear_cache, begin, base::Time::Max(),
                   site_domain, barrier);
  }
}

bool IsBareAboutBlank(const GURL& url) {
  return url.IsAboutBlank() && !url.has_query() && !url.has_ref();
}

}

std::string ContainerPartitionDomain(std::string_view container) {
  if (container.empty() || container.size() > kMaxContainerIdBytes) {
    return std::string();
  }
  const auto digest = crypto::hash::Sha256(container);
  return std::string(kContainerPartitionPrefix) +
         base::HexEncode(base::span(digest).first<kPartitionHashBytes>());
}

bool IsContainerPartitionDomain(std::string_view domain) {
  if (!domain.starts_with(kContainerPartitionPrefix) ||
      domain.size() !=
          kContainerPartitionPrefix.size() + kPartitionHashBytes * 2) {
    return false;
  }
  for (char c : domain.substr(kContainerPartitionPrefix.size())) {
    if (!base::IsHexDigit(c)) {
      return false;
    }
  }
  return true;
}

std::optional<content::StoragePartitionConfig> ContainerPartitionConfig(
    Profile* profile,
    std::string_view container) {
  const std::string domain = ContainerPartitionDomain(container);
  if (!profile || domain.empty() || profile->IsOffTheRecord()) {
    return std::nullopt;
  }
  return DomainConfig(profile, domain);
}

scoped_refptr<content::SiteInstance> ContainerSiteInstance(
    Profile* profile,
    std::string_view container,
    const GURL& url) {
  const std::optional<content::StoragePartitionConfig> config =
      ContainerPartitionConfig(profile, container);
  if (!config) {
    return nullptr;
  }
  return content::SiteInstance::CreateForFixedStoragePartition(
      profile,
      content::SiteInstance::ShouldAssignSiteForURL(url) ? url : GURL(),
      *config);
}

std::unique_ptr<content::WebContents> NewContainerContents(
    Profile* profile,
    std::string_view container,
    const GURL& url) {
  scoped_refptr<content::SiteInstance> site_instance =
      ContainerSiteInstance(profile, container, url);
  if (!site_instance) {
    return nullptr;
  }
  std::unique_ptr<content::WebContents> contents = content::WebContents::Create(
      content::WebContents::CreateParams(profile, site_instance.get()));
  if (IsBareAboutBlank(url)) {
    return contents;
  }
  content::NavigationController::LoadURLParams load(url);
  load.transition_type = ui::PAGE_TRANSITION_TYPED;
  contents->GetController().LoadURLWithParams(load);
  return contents;
}

bool IsInRequestedPartition(Profile* profile,
                            std::string_view container,
                            content::WebContents* contents) {
  if (!contents || !profile || contents->GetBrowserContext() != profile) {
    return false;
  }
  const std::optional<content::StoragePartitionConfig> expected =
      container.empty()
          ? std::optional(
                content::StoragePartitionConfig::CreateDefault(profile))
          : ContainerPartitionConfig(profile, container);
  if (!expected) {
    return false;
  }
  content::StoragePartition* actual =
      profile->GetStoragePartition(contents->GetSiteInstance(), false);
  return actual && actual->GetConfig() == *expected;
}

std::optional<ContainerClearRequest> ContainerClearRequestFrom(
    const base::ListValue& types,
    double since_ms,
    double until_ms,
    std::string_view origin) {
  ContainerClearRequest request;
  for (const base::Value& type : types) {
    if (!type.is_string()) {
      return std::nullopt;
    }
    if (type.GetString() == "siteData") {
      request.mask |= kContainerSiteData;
    } else if (type.GetString() == "cache") {
      request.cache = true;
    } else {
      return std::nullopt;
    }
  }
  if (!request.mask && !request.cache) {
    return std::nullopt;
  }
  if (std::isfinite(since_ms) && since_ms > 0) {
    request.begin = base::Time::FromMillisecondsSinceUnixEpoch(since_ms);
  }
  if (std::isfinite(until_ms) && until_ms > 0) {
    request.end = base::Time::FromMillisecondsSinceUnixEpoch(until_ms);
  }
  if (request.begin > request.end) {
    return std::nullopt;
  }
  if (!origin.empty()) {
    const GURL site = SiteOf(origin);
    if (!site.is_valid()) {
      return std::nullopt;
    }
    request.domain = RegistrableDomainOf(site);
    if (request.domain.empty()) {
      return std::nullopt;
    }
  }
  return request;
}

void ClearContainer(Profile* profile,
                    std::string_view container,
                    const ContainerClearRequest& request,
                    base::OnceCallback<void(bool)> done) {
  const std::optional<content::StoragePartitionConfig> config =
      ContainerPartitionConfig(profile, container);
  if (!config) {
    std::move(done).Run(false);
    return;
  }
  content::StoragePartition* partition = profile->GetStoragePartition(*config);
  if (!partition) {
    std::move(done).Run(false);
    return;
  }
  ClearPartition(partition, request.mask, request.cache, request.begin,
                 request.end, request.domain, std::move(done));
}

void ClearContainerPartitionsWithOutcome(
    Profile* profile,
    uint64_t remover_mask,
    base::Time begin,
    const std::string& domain,
    base::OnceCallback<void(bool)> done) {
  const uint32_t mask = PartitionMaskFor(remover_mask);
  const bool clear_cache =
      (remover_mask & content::BrowsingDataRemover::DATA_TYPE_CACHE) != 0;
  if (!profile || profile->IsOffTheRecord() || (!mask && !clear_cache)) {
    std::move(done).Run(true);
    return;
  }
  const base::FilePath root =
      profile->GetPath().AppendASCII("Storage").AppendASCII("ext");
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
      base::BindOnce(&ContainerDomainsOnDisk, root),
      base::BindOnce(&ClearContainerDomains, profile->GetWeakPtr(), mask,
                     clear_cache, begin, domain, std::move(done)));
}

void ClearContainerPartitions(Profile* profile,
                              uint64_t remover_mask,
                              base::Time begin,
                              const std::string& domain,
                              base::OnceClosure done) {
  ClearContainerPartitionsWithOutcome(
      profile, remover_mask, begin, domain,
      base::BindOnce(&IgnoreOutcome, std::move(done)));
}

void DeleteContainerPartition(Profile* profile,
                              std::string_view container,
                              base::OnceCallback<void(bool)> done) {
  const std::optional<content::StoragePartitionConfig> config =
      ContainerPartitionConfig(profile, container);
  if (!config) {
    std::move(done).Run(false);
    return;
  }
  ObliteratingPartition obliterating(profile->GetPath(),
                                     config->partition_domain());
  ObliteratingPartitions().insert(obliterating);
  base::RepeatingCallback<void(bool)> finished = base::BarrierCallback<bool>(
      2, base::BindOnce(&FinishObliterating, std::move(obliterating),
                        std::move(done)));
  content::StoragePartition* loaded =
      profile->GetStoragePartition(*config, false);
  if (loaded) {
    ClearPartition(loaded, 0, true, base::Time(), base::Time::Max(),
                   std::string(), finished);
  } else {
    finished.Run(true);
  }
  profile->AsyncObliterateStoragePartition(
      config->partition_domain(), base::DoNothing(),
      base::BindOnce(finished, true));
}

}
