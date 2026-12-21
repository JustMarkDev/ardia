#pragma once
#include <cstdint>
#include <string>
#include <vector>
#include "base/strings/string_util.h"

namespace base {
inline std::string HexEncode(const std::vector<uint8_t>& bytes) {
  constexpr char kDigits[] = "0123456789ABCDEF";
  std::string text;
  for (uint8_t byte : bytes) {
    text += kDigits[byte >> 4];
    text += kDigits[byte & 15];
  }
  return text;
}
}
