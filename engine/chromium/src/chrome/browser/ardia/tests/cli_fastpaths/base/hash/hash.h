#pragma once
#include <cstddef>
#include <cstdint>
#include "base/containers/span.h"
#include "base/strings/string_util.h"

namespace base {

inline size_t FastHash(span<const uint8_t> data) {
  uint64_t h = 14695981039346656037ULL;
  for (size_t i = 0; i < data.size(); ++i) {
    h ^= static_cast<uint64_t>(data.data()[i]);
    h *= 1099511628211ULL;
  }
  h ^= h >> 33;
  h *= 0xff51afd7ed558ccdULL;
  h ^= h >> 33;
  return static_cast<size_t>(h);
}

}
