#pragma once
#include "base/files/file_path.h"

namespace base {
class PathService {
 public:
  static bool Get(int, FilePath*) { return false; }
};
}
