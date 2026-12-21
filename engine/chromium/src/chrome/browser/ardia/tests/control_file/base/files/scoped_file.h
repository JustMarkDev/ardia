#pragma once
#include <unistd.h>
#include <utility>

namespace base {
class ScopedFD {
 public:
  ScopedFD() = default;
  explicit ScopedFD(int fd) : fd_(fd) {}
  ScopedFD(ScopedFD&& other) : fd_(std::exchange(other.fd_, -1)) {}
  ScopedFD& operator=(ScopedFD&& other) {
    std::swap(fd_, other.fd_);
    return *this;
  }
  ~ScopedFD() {
    if (is_valid()) close(fd_);
  }
  bool is_valid() const { return fd_ >= 0; }
  int get() const { return fd_; }

 private:
  int fd_ = -1;
};
}
