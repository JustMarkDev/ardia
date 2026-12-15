// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CONTAINER_PARTITIONS_H_
#define CHROME_BROWSER_ARDIA_AC_CONTAINER_PARTITIONS_H_

#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <string_view>

#include "base/functional/callback_forward.h"
#include "base/memory/scoped_refptr.h"
#include "base/time/time.h"
#include "base/values.h"
#include "url/gurl.h"

class Profile;
namespace content {
class SiteInstance;
class StoragePartitionConfig;
class WebContents;
}

namespace ardia {

inline constexpr std::string_view kContainerPartitionPrefix =
    "ardia-container-";
inline constexpr size_t kMaxContainerIdBytes = 128;

std::string ContainerPartitionDomain(std::string_view container);

bool IsContainerPartitionDomain(std::string_view domain);

std::optional<content::StoragePartitionConfig> ContainerPartitionConfig(
    Profile* profile,
    std::string_view container);

scoped_refptr<content::SiteInstance> ContainerSiteInstance(
    Profile* profile,
    std::string_view container,
    const GURL& url);

std::unique_ptr<content::WebContents> NewContainerContents(
    Profile* profile,
    std::string_view container,
    const GURL& url);

bool IsInRequestedPartition(Profile* profile,
                            std::string_view container,
                            content::WebContents* contents);

struct ContainerClearRequest {
  uint32_t mask = 0;
  bool cache = false;
  base::Time begin;
  base::Time end = base::Time::Max();
  std::string domain;
};

std::optional<ContainerClearRequest> ContainerClearRequestFrom(
    const base::ListValue& types,
    double since_ms,
    double until_ms,
    std::string_view origin);

void ClearContainer(Profile* profile,
                    std::string_view container,
                    const ContainerClearRequest& request,
                    base::OnceCallback<void(bool)> done);

void ClearContainerPartitionsWithOutcome(
    Profile* profile,
    uint64_t remover_mask,
    base::Time begin,
    const std::string& domain,
    base::OnceCallback<void(bool)> done);

void ClearContainerPartitions(Profile* profile,
                              uint64_t remover_mask,
                              base::Time begin,
                              const std::string& domain,
                              base::OnceClosure done);

void DeleteContainerPartition(Profile* profile,
                              std::string_view container,
                              base::OnceCallback<void(bool)> done);

}

#endif
