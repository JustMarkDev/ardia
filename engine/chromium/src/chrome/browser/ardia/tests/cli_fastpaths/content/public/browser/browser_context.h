#pragma once
namespace content {
class BrowserContext {
 public:
  bool off_the_record = false;
  bool IsOffTheRecord() const { return off_the_record; }
};
}
