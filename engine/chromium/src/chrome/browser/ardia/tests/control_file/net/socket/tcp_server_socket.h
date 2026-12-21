#pragma once
#include <cstdint>
#include <string>
#include "content/public/browser/devtools_socket_factory.h"
#include "net/log/net_log_source.h"

namespace net {
class TCPServerSocket : public ServerSocket {
 public:
  TCPServerSocket(void*, const NetLogSource&) {}
  int ListenWithAddressAndPort(const std::string&, uint16_t, int) { return 0; }
};
}
