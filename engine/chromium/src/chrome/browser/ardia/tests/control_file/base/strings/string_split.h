#pragma once
#include <string_view>
#include <vector>
#include "base/strings/string_util.h"

namespace base {
inline std::vector<std::string_view> SplitStringPiece(std::string_view input,
                                                      std::string_view separators,
                                                      WhitespaceHandling,
                                                      SplitResult) {
  std::vector<std::string_view> pieces;
  while (!input.empty()) {
    const size_t end = std::min(input.find_first_of(separators), input.size());
    if (end > 0) pieces.push_back(input.substr(0, end));
    input.remove_prefix(std::min(end + 1, input.size()));
  }
  return pieces;
}

inline bool StartsWith(std::string_view text, std::string_view prefix) {
  return text.starts_with(prefix);
}
}
