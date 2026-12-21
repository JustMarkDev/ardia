#pragma once
#include <unistd.h>
#include <fstream>
#include <iterator>
#include <string>
#include <string_view>
#include "base/files/file_path.h"

namespace base {
inline bool WriteFileDescriptor(int fd, std::string_view data) {
  return write(fd, data.data(), data.size()) == static_cast<ssize_t>(data.size());
}

inline bool ReadFileToString(const FilePath& path, std::string* contents) {
  std::ifstream file(path.value());
  contents->assign(std::istreambuf_iterator<char>(file), {});
  return static_cast<bool>(file);
}
}
