#pragma once
#include <mutex>

namespace base {
using Lock = std::mutex;
using AutoLock = std::lock_guard<std::mutex>;
}
