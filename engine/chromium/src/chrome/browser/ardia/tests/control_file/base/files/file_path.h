#pragma once
#include <ostream>
#include <string>
#include <string_view>

namespace base {
class FilePath {
 public:
  FilePath() = default;
  explicit FilePath(std::string_view path) : path_(path) {}
  const std::string& value() const { return path_; }
  bool empty() const { return path_.empty(); }
  FilePath DirName() const { return FilePath(path_.substr(0, path_.rfind('/'))); }
  FilePath BaseName() const { return FilePath(path_.substr(path_.rfind('/') + 1)); }
  FilePath Append(std::string_view name) const {
    return FilePath(path_ + "/" + std::string(name));
  }

 private:
  std::string path_;
};

inline std::ostream& operator<<(std::ostream& out, const FilePath& path) {
  return out << path.value();
}
}
