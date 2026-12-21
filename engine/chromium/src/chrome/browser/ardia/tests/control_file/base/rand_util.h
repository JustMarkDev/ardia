#pragma once
#include <cstdint>
#include <random>
#include <vector>

namespace base {
inline std::vector<uint8_t> RandBytesAsVector(size_t count) {
  std::random_device random;
  std::vector<uint8_t> bytes(count);
  for (uint8_t& byte : bytes) byte = static_cast<uint8_t>(random());
  return bytes;
}
}
