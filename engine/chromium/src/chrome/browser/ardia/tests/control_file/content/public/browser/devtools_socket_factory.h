#pragma once
#include <memory>
#include <string>

namespace net {
class ServerSocket {
 public:
  virtual ~ServerSocket() = default;
};
}

namespace content {
class DevToolsSocketFactory {
 public:
  virtual ~DevToolsSocketFactory() = default;
  virtual std::unique_ptr<net::ServerSocket> CreateForHttpServer() = 0;
  virtual std::unique_ptr<net::ServerSocket> CreateForTethering(std::string* name) = 0;
};
}
