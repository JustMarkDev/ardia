#include "ardia/linux/ac_linux_hand_off.h"

#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/file.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#include <algorithm>
#include <charconv>
#include <utility>

#include "ardia/linux/ac_linux_open_urls.h"

namespace ardiacore::linux_hand_off {

extern const char kHandOffSentinel[] __attribute__((used, retain)) = "Ardia hand-off: ";

namespace {

constexpr size_t kMessageLimit = 512;
constexpr uint32_t kReplacement = 0xfffd;
constexpr std::string_view kDeleted = " (deleted)";

class SystemClock final : public Pacer {
 public:
  int64_t Now() override {
    timespec now = {};
    clock_gettime(CLOCK_MONOTONIC, &now);
    return static_cast<int64_t>(now.tv_sec) * 1000 + now.tv_nsec / 1000000;
  }

  void Sleep(int64_t milliseconds) override {
    timespec rest = {static_cast<time_t>(milliseconds / 1000), static_cast<long>(milliseconds % 1000) * 1000000};
    while (nanosleep(&rest, &rest) != 0 && errno == EINTR) {
    }
  }

  int Poll(pollfd* fds, nfds_t count, int milliseconds) override { return poll(fds, count, milliseconds); }
};

template <typename Number>
std::optional<Number> ParseNumber(std::string_view text, int base) {
  Number value = 0;
  if (text.empty()) return std::nullopt;
  const auto [end, error] = std::from_chars(text.data(), text.data() + text.size(), value, base);
  if (error != std::errc() || end != text.data() + text.size()) return std::nullopt;
  return value;
}

struct Json {
  enum class Kind { kNull, kBool, kNumber, kString, kArray, kObject };
  Kind kind = Kind::kNull;
  bool boolean = false;
  std::string text;
  std::vector<Json> items;
  std::vector<std::pair<std::string, Json>> members;

  const Json* Find(std::string_view key) const {
    if (kind != Kind::kObject) return nullptr;
    for (const auto& [name, value] : members) {
      if (name == key) return &value;
    }
    return nullptr;
  }
};

bool NumberCharacter(char c) {
  return (c >= '0' && c <= '9') || c == '-' || c == '+' || c == '.' || c == 'e' || c == 'E';
}

class JsonReader {
 public:
  explicit JsonReader(std::string_view text) : text_(text) {}

  std::optional<Json> Document() {
    std::optional<Json> value = Value(0);
    Space();
    if (!value || at_ != text_.size()) return std::nullopt;
    return value;
  }

 private:
  void Space() {
    while (at_ < text_.size() && (text_[at_] == ' ' || text_[at_] == '\t' || text_[at_] == '\r' || text_[at_] == '\n')) ++at_;
  }

  bool Take(std::string_view word) {
    if (text_.substr(at_, word.size()) != word) return false;
    at_ += word.size();
    return true;
  }

  std::optional<Json> Value(size_t depth) {
    Space();
    if (at_ >= text_.size() || depth > kJsonDepth) return std::nullopt;
    Json value;
    const char head = text_[at_];
    if (head == '{') return Object(depth);
    if (head == '[') return Array(depth);
    if (head == '"') {
      auto text = String();
      if (!text) return std::nullopt;
      value.kind = Json::Kind::kString;
      value.text = std::move(*text);
      return value;
    }
    if (Take("null")) return value;
    if (Take("true")) {
      value.kind = Json::Kind::kBool;
      value.boolean = true;
      return value;
    }
    if (Take("false")) {
      value.kind = Json::Kind::kBool;
      return value;
    }
    const size_t start = at_;
    while (at_ < text_.size() && NumberCharacter(text_[at_])) ++at_;
    if (at_ == start) return std::nullopt;
    value.kind = Json::Kind::kNumber;
    value.text = std::string(text_.substr(start, at_ - start));
    return value;
  }

  std::optional<Json> Object(size_t depth) {
    Json value;
    value.kind = Json::Kind::kObject;
    ++at_;
    Space();
    if (Take("}")) return value;
    for (;;) {
      Space();
      if (at_ >= text_.size() || text_[at_] != '"') return std::nullopt;
      auto name = String();
      if (!name) return std::nullopt;
      Space();
      if (!Take(":")) return std::nullopt;
      auto member = Value(depth + 1);
      if (!member) return std::nullopt;
      value.members.emplace_back(std::move(*name), std::move(*member));
      Space();
      if (Take("}")) return value;
      if (!Take(",")) return std::nullopt;
    }
  }

  std::optional<Json> Array(size_t depth) {
    Json value;
    value.kind = Json::Kind::kArray;
    ++at_;
    Space();
    if (Take("]")) return value;
    for (;;) {
      auto item = Value(depth + 1);
      if (!item) return std::nullopt;
      value.items.push_back(std::move(*item));
      Space();
      if (Take("]")) return value;
      if (!Take(",")) return std::nullopt;
    }
  }

  static void AppendUtf8(std::string& out, uint32_t code) {
    if (code < 0x80) {
      out.push_back(static_cast<char>(code));
    } else if (code < 0x800) {
      out.push_back(static_cast<char>(0xc0 | (code >> 6)));
      out.push_back(static_cast<char>(0x80 | (code & 0x3f)));
    } else if (code < 0x10000) {
      out.push_back(static_cast<char>(0xe0 | (code >> 12)));
      out.push_back(static_cast<char>(0x80 | ((code >> 6) & 0x3f)));
      out.push_back(static_cast<char>(0x80 | (code & 0x3f)));
    } else {
      out.push_back(static_cast<char>(0xf0 | (code >> 18)));
      out.push_back(static_cast<char>(0x80 | ((code >> 12) & 0x3f)));
      out.push_back(static_cast<char>(0x80 | ((code >> 6) & 0x3f)));
      out.push_back(static_cast<char>(0x80 | (code & 0x3f)));
    }
  }

  std::optional<uint32_t> Hex4() {
    if (at_ + 4 > text_.size()) return std::nullopt;
    const auto code = ParseNumber<uint32_t>(text_.substr(at_, 4), 16);
    at_ += 4;
    return code;
  }

  std::optional<std::string> String() {
    std::string out;
    ++at_;
    while (at_ < text_.size()) {
      const char c = text_[at_++];
      if (c == '"') return out;
      if (static_cast<unsigned char>(c) < 0x20) return std::nullopt;
      if (c != '\\') {
        out.push_back(c);
        continue;
      }
      if (at_ >= text_.size()) return std::nullopt;
      const char escape = text_[at_++];
      switch (escape) {
        case '"':
        case '\\':
        case '/':
          out.push_back(escape);
          break;
        case 'b':
          out.push_back('\b');
          break;
        case 'f':
          out.push_back('\f');
          break;
        case 'n':
          out.push_back('\n');
          break;
        case 'r':
          out.push_back('\r');
          break;
        case 't':
          out.push_back('\t');
          break;
        case 'u': {
          auto code = Hex4();
          if (!code) return std::nullopt;
          if (*code >= 0xd800 && *code < 0xdc00) {
            if (Take("\\u")) {
              const auto low = Hex4();
              if (!low || *low < 0xdc00 || *low >= 0xe000) return std::nullopt;
              code = 0x10000 + ((*code - 0xd800) << 10) + (*low - 0xdc00);
            } else {
              code = kReplacement;
            }
          } else if (*code >= 0xdc00 && *code < 0xe000) {
            code = kReplacement;
          }
          AppendUtf8(out, *code);
          break;
        }
        default:
          return std::nullopt;
      }
    }
    return std::nullopt;
  }

  std::string_view text_;
  size_t at_ = 0;
};

void AppendJsonString(std::string& out, std::string_view text) {
  static constexpr char kHex[] = "0123456789abcdef";
  out.push_back('"');
  for (const char c : text) {
    const unsigned char byte = static_cast<unsigned char>(c);
    if (c == '"' || c == '\\') {
      out.push_back('\\');
      out.push_back(c);
    } else if (byte < 0x20 || byte == 0x7f) {
      out.append("\\u00");
      out.push_back(kHex[byte >> 4]);
      out.push_back(kHex[byte & 0xf]);
    } else {
      out.push_back(c);
    }
  }
  out.push_back('"');
}

std::string Seconds(int64_t milliseconds = kWaitMilliseconds) {
  return std::to_string(milliseconds / 1000) + " seconds";
}

std::string Shown(std::string_view text) {
  return std::string(text.substr(0, kMessageLimit));
}

std::string_view Basename(std::string_view path) {
  const size_t slash = path.rfind('/');
  return slash == std::string_view::npos ? path : path.substr(slash + 1);
}

std::string_view Undeleted(std::string_view path) {
  if (path.ends_with(kDeleted)) path.remove_suffix(kDeleted.size());
  return path;
}

std::optional<sockaddr_un> Address(const std::string& socket_path) {
  sockaddr_un address = {};
  if (socket_path.empty() || socket_path.size() >= sizeof(address.sun_path)) return std::nullopt;
  address.sun_family = AF_UNIX;
  memcpy(address.sun_path, socket_path.data(), socket_path.size());
  return address;
}

std::string SocketBehind(const std::string& link) {
  char target[4096] = {};
  const ssize_t length = readlink(link.c_str(), target, sizeof(target) - 1);
  if (length <= 0 || target[0] != '/') return link;
  return std::string(target, static_cast<size_t>(length));
}

bool Retryable(int error) {
  return error == ENOENT || error == ECONNREFUSED || error == EAGAIN;
}

int MakeFolders(const std::string& path) {
  for (size_t at = 1; at <= path.size(); ++at) {
    if (at != path.size() && path[at] != '/') continue;
    if (mkdir(path.substr(0, at).c_str(), 0700) != 0 && errno != EEXIST) return errno;
  }
  return 0;
}

int SystemFlock(int fd, int operation) {
  return flock(fd, operation);
}

LockState Flock(int fd,
                int operation,
                const std::string& path,
                std::string* problem,
                LockCall call = nullptr,
                int* failure = nullptr) {
  for (;;) {
    if ((call ? call : &SystemFlock)(fd, operation | LOCK_NB) == 0) return LockState::kOurs;
    const int error = errno;
    if (error == EINTR) continue;
    if (error == EWOULDBLOCK) return LockState::kHeld;
    if (failure) *failure = error;
    *problem = "it couldn't lock " + path + " (" + strerror(error) + ")";
    return LockState::kRefused;
  }
}

bool LocksUnsupported(int error) {
  return error == ENOLCK || error == EOPNOTSUPP || error == ENOSYS;
}

enum class Ready { kYes, kTimedOut, kFailed };

Ready WaitFor(Pacer& pacer, int fd, short events, int64_t deadline) {
  for (;;) {
    const int64_t left = deadline - pacer.Now();
    if (left <= 0) return Ready::kTimedOut;
    pollfd entry = {fd, events, 0};
    const int ready = pacer.Poll(&entry, 1, static_cast<int>(std::min<int64_t>(left, kWaitMilliseconds)));
    if (ready > 0) return Ready::kYes;
    if (ready < 0 && errno != EINTR) return Ready::kFailed;
  }
}

std::string WaitProblem(Ready ready, std::string_view waiting) {
  if (ready == Ready::kTimedOut) return std::string(waiting) + " within " + Seconds();
  return std::string("it couldn't wait for the control socket (") + strerror(errno) + ")";
}

bool SendAll(int fd, std::string_view data, Pacer& pacer, int64_t deadline, std::string* problem) {
  size_t sent = 0;
  while (sent < data.size()) {
    const ssize_t count = send(fd, data.data() + sent, data.size() - sent, MSG_NOSIGNAL | MSG_DONTWAIT);
    if (count > 0) {
      sent += static_cast<size_t>(count);
      continue;
    }
    if (count < 0 && errno == EINTR) continue;
    if (count < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
      const Ready ready = WaitFor(pacer, fd, POLLOUT, deadline);
      if (ready != Ready::kYes) {
        *problem = WaitProblem(ready, "it didn't take the links");
        return false;
      }
      continue;
    }
    *problem = "it hung up before it answered";
    return false;
  }
  return true;
}

std::optional<std::string> ReadLine(int fd, std::string& buffer, Pacer& pacer, int64_t deadline, std::string* problem) {
  for (;;) {
    const size_t newline = buffer.find('\n');
    if (newline != std::string::npos) {
      std::string line = buffer.substr(0, newline);
      buffer.erase(0, newline + 1);
      return line;
    }
    if (buffer.size() >= kLineLimit) {
      *problem = "it sent a reply longer than " + std::to_string(kLineLimit / (1024 * 1024)) + " MiB";
      return std::nullopt;
    }
    const Ready ready = WaitFor(pacer, fd, POLLIN, deadline);
    if (ready != Ready::kYes) {
      *problem = WaitProblem(ready, "it didn't answer");
      return std::nullopt;
    }
    char chunk[4096];
    const size_t room = std::min(sizeof(chunk), kLineLimit - buffer.size());
    const ssize_t count = recv(fd, chunk, room, MSG_DONTWAIT);
    if (count > 0) {
      buffer.append(chunk, static_cast<size_t>(count));
      continue;
    }
    if (count < 0 && (errno == EINTR || errno == EAGAIN || errno == EWOULDBLOCK)) continue;
    *problem = "it hung up before it answered";
    return std::nullopt;
  }
}

enum class Reply { kOpened, kRefused, kClosed, kUnknownMethod, kInvalid };

Reply ReadReply(const Json& reply, size_t id, size_t most, std::string* message, size_t* opened) {
  const Json* answer_id = reply.Find("id");
  const Json* result = reply.Find("result");
  const Json* error = reply.Find("error");
  const bool matches = answer_id && answer_id->kind == Json::Kind::kNumber && answer_id->text == std::to_string(id);
  const bool connection = !answer_id || answer_id->kind == Json::Kind::kNull;
  if (matches && !error && result) {
    const Json* count = result->Find("opened");
    if (count && most == 0 && count->kind == Json::Kind::kBool && count->boolean) {
      *opened = 1;
      return Reply::kOpened;
    }
    if (count && most > 0 && count->kind == Json::Kind::kNumber) {
      const std::optional<size_t> value = ParseNumber<size_t>(count->text, 10);
      if (value && *value <= most) {
        *opened = *value;
        return Reply::kOpened;
      }
    }
  }
  if (!error || result || error->kind != Json::Kind::kObject || (!matches && !connection)) return Reply::kInvalid;
  const Json* code = error->Find("code");
  const Json* text = error->Find("message");
  const bool unknown = code && code->kind == Json::Kind::kString && code->text == "unknown_method";
  const bool launch_only = code && code->kind == Json::Kind::kString && code->text == "refused" && text &&
                           text->kind == Json::Kind::kString && text->text == kLaunchOnlyRefusal;
  if (matches && (unknown || launch_only)) return Reply::kUnknownMethod;
  *message = text && text->kind == Json::Kind::kString ? Shown(text->text) : std::string("no reason given");
  return matches ? Reply::kRefused : Reply::kClosed;
}

struct Asked {
  Reply reply = Reply::kInvalid;
  size_t opened = 0;
  std::optional<size_t> links;
  std::string message;
  std::string problem;
};

Asked Ask(int connection,
          std::string_view request,
          size_t id,
          size_t most,
          std::string& buffer,
          Pacer& pacer,
          int64_t deadline) {
  Asked asked;
  if (!request.empty() && !SendAll(connection, request, pacer, deadline, &asked.problem)) return asked;
  const std::optional<std::string> line = ReadLine(connection, buffer, pacer, deadline, &asked.problem);
  if (!line) return asked;
  const std::optional<Json> reply = JsonReader(*line).Document();
  asked.reply = reply ? ReadReply(*reply, id, most, &asked.message, &asked.opened) : Reply::kInvalid;
  const Json* result = reply && asked.reply == Reply::kOpened ? reply->Find("result") : nullptr;
  const Json* links = result ? result->Find("links") : nullptr;
  if (links && links->kind == Json::Kind::kNumber) asked.links = ParseNumber<size_t>(links->text, 10);
  return asked;
}

bool Released(const Recheck& recheck) {
  std::string ignored;
  const LockState now = recheck(&ignored);
  return now == LockState::kOurs || now == LockState::kMissing;
}

std::string PeerProblem(int fd, const Holder& holder) {
  ucred peer = {};
  socklen_t size = sizeof(peer);
  if (getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &peer, &size) != 0) {
    return std::string("it couldn't check who serves the control socket (") + strerror(errno) + ")";
  }
  if (peer.uid != geteuid()) return "the control socket belongs to another user";
  if (peer.pid <= 0) return std::string();
  const std::optional<pid_t> named = holder();
  if (!named || *named != peer.pid) return "the control socket isn't served by the Ardia that holds the folder";
  return std::string();
}

std::string Who(std::optional<pid_t> holder) {
  return holder ? "Another Ardia (pid " + std::to_string(*holder) + ")" : std::string("Another Ardia");
}

std::string Line(const std::string& message) {
  return std::string(kHandOffSentinel, kMarker.size()) + Printable(message);
}

Outcome Failed(const std::string& message) {
  Outcome outcome;
  outcome.verdict = Verdict::kFailed;
  outcome.err = Line(message);
  return outcome;
}

Outcome ProfileInUse(std::optional<pid_t> holder, const std::string& profile_dir) {
  return Failed(Who(holder) + " is using the profile in " + profile_dir +
                ", so this launch won't open that profile beside it. Quit it first, or give this launch a profile "
                "folder of its own.");
}

struct Attempt {
  Descriptor socket;
  int error = 0;
  std::string problem;
};

Attempt ConnectOnce(const sockaddr_un& address, Pacer& pacer, int64_t deadline) {
  Attempt attempt;
  Descriptor socket_fd(socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0));
  if (!socket_fd.valid()) {
    attempt.problem = std::string("it couldn't make a socket (") + strerror(errno) + ")";
    return attempt;
  }
  int error = 0;
  if (connect(socket_fd.get(), reinterpret_cast<const sockaddr*>(&address), sizeof(address)) != 0) error = errno;
  if (error == EINPROGRESS || error == EALREADY || error == EINTR) {
    const Ready ready = WaitFor(pacer, socket_fd.get(), POLLOUT, deadline);
    if (ready != Ready::kYes) {
      attempt.problem = WaitProblem(ready, "it didn't take the connection");
      return attempt;
    }
    socklen_t size = sizeof(error);
    if (getsockopt(socket_fd.get(), SOL_SOCKET, SO_ERROR, &error, &size) != 0) error = errno;
  }
  if (error == 0 || error == EISCONN) {
    attempt.socket = std::move(socket_fd);
    return attempt;
  }
  attempt.error = error;
  if (!Retryable(error)) {
    attempt.problem = std::string("its control socket couldn't be reached (") + strerror(error) + ")";
  }
  return attempt;
}

struct Graced {
  bool free = false;
  Descriptor live;
  bool first_sent = false;
  std::string buffer;
  std::string unanswered;
  std::string problem;
};

std::vector<std::string> Candidates(const Launch& launch) {
  return launch.candidate_urls ? launch.candidate_urls() : std::vector<std::string>();
}

void FinishLinkRequest(std::string& request, const ardia::linux_open_urls::Activation& activation) {
  request.push_back('}');
  if (activation.background) {
    request.append(",\"focus\":false");
  } else if (!activation.token.empty()) {
    request.append(",\"activationToken\":");
    AppendJsonString(request, activation.token);
  }
  request.append("}\n");
}

std::optional<std::string> FirstRequest(const Launch& launch) {
  const Plan plan = PlanLaunch(launch.argv, Candidates(launch));
  if (plan.kind != Plan::Kind::kLinks || plan.takeable.urls.empty()) return std::nullopt;
  return LinksRequest(1, plan.takeable.urls, launch.activation);
}

bool AskFirst(Graced& graced, Descriptor socket, const std::string& request, Pacer& pacer, int64_t end) {
  std::string why;
  if (!SendAll(socket.get(), request, pacer, end, &why)) {
    graced.unanswered = pacer.Now() < end ? why : "it didn't take the links within " + Seconds(kGraceMilliseconds);
    return false;
  }
  const std::optional<std::string> line = ReadLine(socket.get(), graced.buffer, pacer, end, &why);
  if (!line && pacer.Now() < end) {
    graced.unanswered = why;
    return false;
  }
  if (line) graced.buffer.insert(0, *line + "\n");
  graced.first_sent = true;
  graced.live = std::move(socket);
  return line.has_value();
}

Graced AwaitGrace(const std::string& socket_path,
                  Pacer& pacer,
                  const Recheck& recheck,
                  const Holder& holder,
                  const std::optional<std::string>& first_request) {
  Graced graced;
  const std::optional<sockaddr_un> address = Address(socket_path);
  const int64_t end = pacer.Now() + kGraceMilliseconds;
  bool probing = address.has_value();
  for (;;) {
    if (probing) {
      Attempt attempt = ConnectOnce(*address, pacer, end);
      if (attempt.socket.valid()) {
        probing = false;
        if (!first_request) {
          graced.live = std::move(attempt.socket);
        } else if (PeerProblem(attempt.socket.get(), holder).empty()) {
          if (AskFirst(graced, std::move(attempt.socket), *first_request, pacer, end)) return graced;
        }
      } else if (!attempt.problem.empty()) {
        return graced;
      }
    }
    std::string problem;
    const LockState state = recheck(&problem);
    if (state == LockState::kOurs || state == LockState::kMissing) {
      graced = Graced();
      graced.free = true;
      return graced;
    }
    if (state == LockState::kRefused) {
      graced.problem = problem;
      return graced;
    }
    const int64_t left = end - pacer.Now();
    if (left <= 0) return graced;
    pacer.Sleep(std::min(kGraceRetryMilliseconds, left));
  }
}

std::string Shortfall(const Takeable& takeable) {
  const std::string cap = "at most " + std::to_string(ardia::linux_open_urls::kLaunchUrls) + " links at once";
  if (takeable.over_cap == 0) return "it takes only http, https and file links from other apps";
  if (takeable.unsupported == 0) return "it takes " + cap + " from another app";
  return "it takes " + cap + ", and only http, https and file links, from another app";
}

std::string Declined(size_t count) {
  return count == 1 ? std::string("it refused a link") : "it refused " + std::to_string(count) + " links";
}

Sent Deliver(int connection,
             const std::vector<std::string>& urls,
             bool first_sent,
             std::string& buffer,
             Pacer& pacer,
             int64_t deadline,
             size_t first_id = 1,
             ardia::linux_open_urls::Activation activation = {}) {
  Sent sent;
  size_t id = first_id;
  if (SentAsOneBatch(urls, activation)) {
    const auto request = first_sent ? std::string() : OpenUrlsRequest(id, urls, activation);
    const Asked asked = Ask(connection, request, id, urls.size(), buffer, pacer, deadline);
    ++id;
    first_sent = false;
    if (!asked.problem.empty()) {
      sent.problem = asked.problem;
      return sent;
    }
    switch (asked.reply) {
      case Reply::kOpened:
        sent.opened = asked.opened;
        if (sent.opened < urls.size()) sent.problem = Declined(urls.size() - sent.opened);
        return sent;
      case Reply::kRefused:
        sent.problem = "it refused the links: " + asked.message;
        return sent;
      case Reply::kClosed:
        sent.problem = "it refused: " + asked.message;
        return sent;
      case Reply::kInvalid:
        sent.problem = "it sent an invalid reply";
        return sent;
      case Reply::kUnknownMethod:
        break;
    }
  }
  for (size_t index = 0; index < urls.size(); ++index, ++id) {
    const bool written = index == 0 && first_sent;
    const auto request = written ? std::string() : OpenUrlRequest(id, urls[index], activation);
    activation.token.clear();
    const Asked asked = Ask(connection, request, id, 0, buffer, pacer, deadline);
    if (!asked.problem.empty()) {
      sent.problem = asked.problem;
      return sent;
    }
    switch (asked.reply) {
      case Reply::kOpened:
        ++sent.opened;
        break;
      case Reply::kRefused:
        sent.problem = "it refused a link: " + asked.message;
        break;
      case Reply::kClosed:
        sent.problem = "it refused: " + asked.message;
        return sent;
      case Reply::kUnknownMethod:
      case Reply::kInvalid:
        sent.problem = "it sent an invalid reply";
        return sent;
    }
  }
  return sent;
}

std::string Unread(size_t count) {
  return count == 1 ? std::string("a link couldn't be read") : std::to_string(count) + " links couldn't be read";
}

std::string WindowShortfall(size_t refused, size_t unread) {
  if (refused > 0 && unread > 0) return Declined(refused) + ", and " + Unread(unread);
  return refused > 0 ? Declined(refused) : Unread(unread);
}

std::string WindowName(const Plan& plan) {
  return plan.private_window ? "a new private window" : "a new window";
}

std::string WindowOpened(const Plan& plan) {
  const std::string window = WindowName(plan);
  const size_t links = plan.window_urls.size();
  if (links == 0) return "so it opened " + window;
  if (links == 1) return "so it opened the link in " + window;
  return "so it opened the " + std::to_string(links) + " links in " + window;
}

Outcome Hand(const Launch& launch,
             Pacer& pacer,
             const Recheck& recheck,
             int lock_fd,
             bool* released,
             Graced graced) {
  const int64_t deadline = pacer.Now() + kWaitMilliseconds;
  const Holder holder = [lock_fd] { return HolderPid(lock_fd); };
  const std::string& folder = launch.data_dir;
  const auto refuse_as = [&](const std::string& who, const std::string& why) {
    return Failed(who + " is using " + folder + " and this launch couldn't hand off to it, because " + why +
                  ". Quit it first, or pass --data-dir to run another.");
  };
  const Plan plan = PlanLaunch(launch.argv, Candidates(launch));
  if (plan.kind == Plan::Kind::kRefuse) return refuse_as(Who(holder()), plan.reason);
  if (!graced.unanswered.empty()) return refuse_as(Who(holder()), graced.unanswered);
  Reach reach;
  if (graced.first_sent) {
    reach.socket = std::move(graced.live);
  } else if (graced.live.valid()) {
    reach.problem = PeerProblem(graced.live.get(), holder);
    if (reach.problem.empty()) reach.socket = std::move(graced.live);
  } else {
    reach = ReachSocket(FolderFile(launch.data_dir, kSocketName), pacer, deadline, recheck, holder);
  }
  if (reach.released) {
    *released = true;
    return Outcome();
  }
  const std::string who = Who(holder());
  const auto refuse = [&](const std::string& why) { return refuse_as(who, why); };
  if (!reach.problem.empty()) return refuse(reach.problem);
  size_t first_id = 1;
  if (plan.kind == Plan::Kind::kWindow) {
    if (plan.bare && Released(recheck)) {
      *released = true;
      return Outcome();
    }
    const std::string request = OpenWindowRequest(1, plan.private_window, plan.window_urls);
    if (request.size() > kLineLimit) return refuse("its links are too long to send at once");
    const Asked asked = Ask(reach.socket.get(), request, 1, 0, graced.buffer, pacer, deadline);
    if (!asked.problem.empty()) return refuse(asked.problem);
    Outcome outcome;
    outcome.verdict = Verdict::kHandedOff;
    switch (asked.reply) {
      case Reply::kOpened: {
        const size_t sent_links = plan.window_urls.size();
        const size_t opened = std::min(asked.links.value_or(sent_links), sent_links);
        const size_t asked_for = sent_links + plan.unread;
        if (opened < asked_for) {
          return Failed(who + " is running with " + folder + ", but it opened only " + std::to_string(opened) + " of " +
                        std::to_string(asked_for) + " links in " + WindowName(plan) + ", because " +
                        WindowShortfall(sent_links - opened, plan.unread) + ".");
        }
        outcome.out = Line(who + " is running with " + folder + ", " + WindowOpened(plan) + ".");
        return outcome;
      }
      case Reply::kUnknownMethod:
        if (plan.switched) return refuse(plan.reason);
        if (plan.bare) {
          outcome.out = Line(who + " is already running with " + folder + ".");
          return outcome;
        }
        first_id = 2;
        break;
      case Reply::kRefused:
        return refuse("it refused to open a window: " + asked.message);
      case Reply::kClosed:
        return refuse("it refused: " + asked.message);
      case Reply::kInvalid:
        return refuse("it sent an invalid reply");
    }
  }
  const Takeable& takeable = plan.takeable;
  const Sent sent = Deliver(reach.socket.get(), takeable.urls, graced.first_sent, graced.buffer, pacer, deadline,
                            first_id, launch.activation);
  if (sent.opened < takeable.asked) {
    const std::string why = sent.problem.empty() ? Shortfall(takeable) : sent.problem;
    if (sent.opened == 0) return refuse(why);
    return Failed(who + " is running with " + folder + ", but it opened only " + std::to_string(sent.opened) + " of " +
                  std::to_string(takeable.asked) + " links, because " + why + ".");
  }
  Outcome outcome;
  outcome.verdict = Verdict::kHandedOff;
  if (takeable.asked == 1) {
    outcome.out = Line(who + " is running with " + folder + ", so it opened the link.");
  } else {
    outcome.out = Line(who + " is running with " + folder + ", so it opened the " + std::to_string(takeable.asked) +
                       " links.");
  }
  return outcome;
}

std::string_view TrimmedAsChromiumReadsIt(std::string_view arg) {
  constexpr std::string_view kAsciiWhitespace = " \t\n\v\f\r";
  const size_t first = arg.find_first_not_of(kAsciiWhitespace);
  if (first == std::string_view::npos) return {};
  return arg.substr(first, arg.find_last_not_of(kAsciiWhitespace) - first + 1);
}

struct OwnLaunchSwitch {
  std::string name;
  std::string value;
};

std::vector<OwnLaunchSwitch> SwitchesNeedingOwnLaunch(const std::vector<std::string>& argv) {
  std::vector<OwnLaunchSwitch> found;
  for (size_t i = 1; i < argv.size(); ++i) {
    std::string_view arg = TrimmedAsChromiumReadsIt(argv[i]);
    if (arg == "--") break;
    if (arg.size() < 2 || arg.front() != '-') continue;
    arg.remove_prefix(arg.starts_with("--") ? 2 : 1);
    const size_t equals = arg.find('=');
    const std::string_view name = arg.substr(0, equals);
    if (!ardia::linux_open_urls::SwitchKeepsChromiumOpening(name)) continue;
    found.push_back({std::string(name), equals == std::string_view::npos ? std::string() : std::string(arg.substr(equals + 1))});
  }
  return found;
}

bool OpensAWindow(const OwnLaunchSwitch& own) {
  return own.name == "new-window" || own.name == "incognito" || own.name == "app";
}

void AppendJsonStrings(std::string& out, const std::vector<std::string>& texts) {
  out.push_back('[');
  for (size_t index = 0; index < texts.size(); ++index) {
    if (index > 0) out.push_back(',');
    AppendJsonString(out, texts[index]);
  }
  out.push_back(']');
}

}

Pacer& SystemPacer() {
  static SystemClock* const pacer = new SystemClock();
  return *pacer;
}

Descriptor::Descriptor(Descriptor&& other) noexcept : fd_(std::exchange(other.fd_, -1)) {}

Descriptor& Descriptor::operator=(Descriptor&& other) noexcept {
  if (this != &other) {
    if (fd_ >= 0) close(fd_);
    fd_ = std::exchange(other.fd_, -1);
  }
  return *this;
}

Descriptor::~Descriptor() {
  if (fd_ >= 0) close(fd_);
}

std::string FolderFile(const std::string& data_dir, std::string_view name) {
  return data_dir + (data_dir.ends_with('/') ? "" : "/") + std::string(name);
}

std::string Printable(std::string_view text) {
  static constexpr char kHex[] = "0123456789abcdef";
  const auto escape = [&](std::string& out, std::string_view prefix, uint32_t code) {
    out.append(prefix);
    out.push_back(kHex[(code >> 4) & 0xf]);
    out.push_back(kHex[code & 0xf]);
  };
  std::string out;
  size_t at = 0;
  while (at < text.size()) {
    const unsigned char lead = static_cast<unsigned char>(text[at]);
    if (lead < 0x80) {
      if (lead == '\n') {
        out.append("\\n");
      } else if (lead == '\t') {
        out.append("\\t");
      } else if (lead == '\r') {
        out.append("\\r");
      } else if (lead < 0x20 || lead == 0x7f) {
        escape(out, "\\x", lead);
      } else {
        out.push_back(static_cast<char>(lead));
      }
      ++at;
      continue;
    }
    size_t length = 0;
    uint32_t code = 0;
    if (lead >= 0xc2 && lead <= 0xdf) {
      length = 2;
      code = lead & 0x1f;
    } else if (lead >= 0xe0 && lead <= 0xef) {
      length = 3;
      code = lead & 0x0f;
    } else if (lead >= 0xf0 && lead <= 0xf4) {
      length = 4;
      code = lead & 0x07;
    }
    bool valid = length != 0 && at + length <= text.size();
    for (size_t next = 1; valid && next < length; ++next) {
      const unsigned char byte = static_cast<unsigned char>(text[at + next]);
      if ((byte & 0xc0) != 0x80) {
        valid = false;
      } else {
        code = (code << 6) | (byte & 0x3f);
      }
    }
    if (valid && ((length == 3 && code < 0x800) || (length == 4 && (code < 0x10000 || code > 0x10ffff)) ||
                  (code >= 0xd800 && code < 0xe000))) {
      valid = false;
    }
    if (!valid) {
      out.append("\xef\xbf\xbd");
      ++at;
      continue;
    }
    if (code < 0xa0) {
      escape(out, "\\u00", code);
    } else {
      out.append(text.substr(at, length));
    }
    at += length;
  }
  return out;
}

LockFile OpenLockFile(const std::string& path, bool create) {
  return OpenLockFileOwnedBy(path, create, geteuid());
}

LockFile OpenLockFileOwnedBy(const std::string& path, bool create, uid_t owner) {
  LockFile lock;
  const size_t slash = path.rfind('/');
  if (create && slash != std::string::npos && slash > 0) {
    const std::string folder = path.substr(0, slash);
    if (const int error = MakeFolders(folder)) {
      lock.problem = "it couldn't open its data folder " + folder + " (" + strerror(error) + ")";
      return lock;
    }
  }
  const int flags = (create ? O_RDWR | O_CREAT : O_RDONLY) | O_NOFOLLOW | O_CLOEXEC | O_NOCTTY | O_NONBLOCK;
  int fd = -1;
  do {
    fd = open(path.c_str(), flags, 0600);
  } while (fd < 0 && errno == EINTR);
  if (fd < 0) {
    if (errno == ELOOP) {
      lock.problem = path + " is a link, so it can't be the lock";
    } else if (errno == EISDIR || errno == ENXIO) {
      lock.problem = path + " isn't a regular file, so it can't be the lock";
    } else if (errno == ENOENT && !create) {
      lock.missing = true;
    } else {
      lock.problem = "it couldn't open " + path + " (" + strerror(errno) + ")";
    }
    return lock;
  }
  lock.fd = Descriptor(fd);
  struct stat status = {};
  if (fstat(fd, &status) != 0) {
    lock.problem = "it couldn't read " + path + " (" + strerror(errno) + ")";
  } else if (!S_ISREG(status.st_mode)) {
    lock.problem = path + " isn't a regular file, so it can't be the lock";
  } else if (status.st_nlink != 1) {
    lock.problem = path + " has other names, so it can't be the lock";
  } else if (status.st_uid != owner) {
    lock.problem = path + " belongs to another user, so it can't be the lock";
  }
  if (!lock.problem.empty()) lock.fd = Descriptor();
  return lock;
}

LockState TakeExclusive(int fd, const std::string& path, std::string* problem) {
  return Flock(fd, LOCK_EX, path, problem);
}

LockState ProbeShared(int fd, const std::string& path, std::string* problem) {
  const LockState state = Flock(fd, LOCK_SH, path, problem);
  if (state == LockState::kOurs) flock(fd, LOCK_UN);
  return state;
}

void WriteHolder(int fd) {
  const std::string pid = std::to_string(getpid()) + "\n";
  ssize_t written = -1;
  do {
    written = pwrite(fd, pid.data(), pid.size(), 0);
  } while (written < 0 && errno == EINTR);
  if (written != static_cast<ssize_t>(pid.size())) return;
  while (ftruncate(fd, static_cast<off_t>(pid.size())) != 0 && errno == EINTR) {
  }
}

std::optional<pid_t> HolderPid(int fd) {
  char text[24] = {};
  ssize_t count = -1;
  do {
    count = pread(fd, text, sizeof(text), 0);
  } while (count < 0 && errno == EINTR);
  if (count <= 0) return std::nullopt;
  const std::string_view read(text, static_cast<size_t>(count));
  const size_t newline = read.find('\n');
  if (newline == std::string_view::npos) return std::nullopt;
  const auto pid = ParseNumber<pid_t>(read.substr(0, newline), 10);
  if (!pid || *pid <= 0) return std::nullopt;
  return pid;
}

std::vector<std::string> LaunchArgs(std::vector<std::string> args, const std::vector<std::string>& argv) {
  for (size_t i = 1; i < argv.size(); ++i) {
    if (TrimmedAsChromiumReadsIt(argv[i]) == "--") break;
    if (argv[i] != "--data-dir" || i + 1 >= argv.size()) continue;
    const std::string& value = argv[i + 1];
    if (value.empty() || value == "--" || value.starts_with("--")) continue;
    const auto found = std::ranges::find(args, TrimmedAsChromiumReadsIt(value));
    if (found != args.end()) args.erase(found);
    ++i;
  }
  return args;
}

std::optional<std::string> SwitchNeedingOwnLaunch(const std::vector<std::string>& argv) {
  const std::vector<OwnLaunchSwitch> found = SwitchesNeedingOwnLaunch(argv);
  if (found.empty()) return std::nullopt;
  return found.front().name;
}

Takeable TakeableUrls(const std::vector<std::string>& candidates) {
  Takeable takeable;
  takeable.asked = candidates.size();
  for (const std::string& url : candidates) {
    if (!ardia::linux_open_urls::ShellTakesUrl(url)) {
      ++takeable.unsupported;
    } else if (takeable.urls.size() >= ardia::linux_open_urls::kLaunchUrls) {
      ++takeable.over_cap;
    } else {
      takeable.urls.push_back(url);
    }
  }
  return takeable;
}

std::string OpenUrlRequest(size_t id, std::string_view url,
                           const ardia::linux_open_urls::Activation& activation) {
  std::string request = "{\"id\":" + std::to_string(id) + ",\"method\":\"open_url\",\"params\":{\"url\":";
  AppendJsonString(request, url);
  FinishLinkRequest(request, activation);
  return request;
}

std::string OpenUrlsRequest(size_t id, const std::vector<std::string>& urls,
                            const ardia::linux_open_urls::Activation& activation) {
  std::string request = "{\"id\":" + std::to_string(id) + ",\"method\":\"open_urls\",\"params\":{\"urls\":";
  AppendJsonStrings(request, urls);
  FinishLinkRequest(request, activation);
  return request;
}

std::string OpenWindowRequest(size_t id, bool private_window, const std::vector<std::string>& urls) {
  std::string request = "{\"id\":" + std::to_string(id) + ",\"method\":\"open_window\",\"params\":{\"private\":" +
                        (private_window ? "true" : "false") + ",\"urls\":";
  AppendJsonStrings(request, urls);
  request.append("}}\n");
  return request;
}

bool SentAsOneBatch(const std::vector<std::string>& urls,
                    const ardia::linux_open_urls::Activation& activation) {
  return urls.size() > 1 && OpenUrlsRequest(1, urls, activation).size() <= kLineLimit;
}

std::string LinksRequest(size_t id, const std::vector<std::string>& urls,
                         const ardia::linux_open_urls::Activation& activation) {
  if (SentAsOneBatch(urls, activation)) return OpenUrlsRequest(id, urls, activation);
  return urls.empty() ? std::string() : OpenUrlRequest(id, urls.front(), activation);
}

Plan PlanLaunch(const std::vector<std::string>& argv, const std::vector<std::string>& candidates) {
  Plan plan;
  plan.takeable = TakeableUrls(candidates);
  const std::vector<OwnLaunchSwitch> switches = SwitchesNeedingOwnLaunch(argv);
  const auto refused = std::ranges::find_if(switches, [](const OwnLaunchSwitch& own) { return !OpensAWindow(own); });
  if (refused != switches.end()) {
    plan.kind = Plan::Kind::kRefuse;
    plan.reason = "--" + Shown(refused->name) + " needs a launch of its own";
    return plan;
  }
  const bool foreign = std::ranges::any_of(
      candidates, [](const std::string& url) { return !url.empty() && !ardia::linux_open_urls::ShellTakesUrl(url); });
  if (switches.empty() && !candidates.empty() && (!foreign || candidates.size() > ardia::linux_open_urls::kLaunchUrls)) {
    return plan;
  }
  plan.kind = Plan::Kind::kWindow;
  for (const OwnLaunchSwitch& own : switches) {
    if (own.name == "incognito") plan.private_window = true;
    if (own.name == "app" && !own.value.empty()) plan.window_urls.push_back(own.value);
  }
  for (const std::string& candidate : candidates) {
    if (candidate.empty()) {
      ++plan.unread;
    } else {
      plan.window_urls.push_back(candidate);
    }
  }
  plan.switched = !switches.empty();
  plan.bare = switches.empty() && candidates.empty();
  if (!switches.empty()) {
    plan.reason = "--" + Shown(switches.front().name) + " needs a launch of its own";
  } else if (!plan.bare) {
    plan.reason = Shortfall(plan.takeable);
  }
  if (plan.window_urls.size() > ardia::linux_open_urls::kLaunchUrls) {
    plan.kind = Plan::Kind::kRefuse;
    plan.reason = "it takes at most " + std::to_string(ardia::linux_open_urls::kLaunchUrls) + " links at once from another app";
  }
  return plan;
}

Reach ReachSocket(const std::string& socket_path,
                  Pacer& pacer,
                  int64_t deadline,
                  const Recheck& recheck,
                  const Holder& holder) {
  Reach reach;
  const std::optional<sockaddr_un> address = Address(socket_path);
  if (!address) {
    reach.problem = "the control socket's path is too long";
    return reach;
  }
  for (;;) {
    Attempt attempt = ConnectOnce(*address, pacer, deadline);
    if (attempt.socket.valid()) {
      reach.problem = PeerProblem(attempt.socket.get(), holder);
      if (reach.problem.empty()) reach.socket = std::move(attempt.socket);
      return reach;
    }
    if (!attempt.problem.empty()) {
      reach.problem = attempt.problem;
      return reach;
    }
    const int error = attempt.error;
    std::string problem;
    const LockState state = recheck(&problem);
    if (state == LockState::kOurs || state == LockState::kMissing) {
      reach.released = true;
      return reach;
    }
    if (state == LockState::kRefused) {
      reach.problem = problem;
      return reach;
    }
    const int64_t left = deadline - pacer.Now();
    if (left <= 0) {
      reach.problem = std::string(error == EAGAIN ? "it didn't take the connection" : "its control socket didn't open") +
                      " within " + Seconds();
      return reach;
    }
    pacer.Sleep(std::min(kRetryMilliseconds, left));
  }
}

Sent SendUrls(int connection, const std::vector<std::string>& urls, Pacer& pacer, int64_t deadline) {
  std::string buffer;
  return Deliver(connection, urls, false, buffer, pacer, deadline);
}

std::optional<SingletonOwner> ParseSingletonLock(std::string_view target) {
  const size_t dash = target.rfind('-');
  if (dash == std::string_view::npos || dash == 0) return std::nullopt;
  const auto pid = ParseNumber<pid_t>(target.substr(dash + 1), 10);
  if (!pid || *pid <= 0) return std::nullopt;
  return SingletonOwner{std::string(target.substr(0, dash)), *pid};
}

namespace {

bool BrowserExecutable(std::string_view executable, std::string_view own_executable) {
  if (executable.empty()) return false;
  const std::string_view name = Basename(Undeleted(executable));
  return name == kBrowserName || name == kChromiumBrowserName || name == Basename(Undeleted(own_executable));
}

}

bool MisjudgedByChromium(std::string_view owner_executable, std::string_view own_executable) {
  return Basename(owner_executable) != kChromiumBrowserName && BrowserExecutable(owner_executable, own_executable);
}

bool ChildProcessCommandLine(std::string_view command_line) {
  size_t start = 0;
  while (start < command_line.size()) {
    const size_t end = std::min(command_line.find('\0', start), command_line.size());
    const std::string_view arg = command_line.substr(start, end - start);
    if (arg == "--") return false;
    if (arg.starts_with("--type=")) return true;
    start = end + 1;
  }
  return false;
}

bool MisjudgedProcess(pid_t pid, const ProfileProbe& probe) {
  if (pid <= 0 || pid == probe.self || !probe.executable_of) return false;
  if (probe.parent_of) {
    pid_t ancestor = pid;
    for (int hop = 0; hop < kAncestorHops; ++hop) {
      const std::optional<pid_t> parent = probe.parent_of(ancestor);
      if (!parent || *parent <= 1) break;
      if (*parent == probe.self) return false;
      ancestor = *parent;
    }
  }
  const std::optional<std::string> executable = probe.executable_of(pid);
  if (!executable || !MisjudgedByChromium(*executable, probe.own_executable)) return false;
  if (!probe.command_line_of) return true;
  const std::optional<std::string> command_line = probe.command_line_of(pid);
  return !command_line || !ChildProcessCommandLine(*command_line);
}

namespace {

std::optional<SeenOwner> OwnerNamedBy(const std::string& link, const ProfileProbe& probe, bool remembered) {
  char target[4096] = {};
  const ssize_t length = readlink(link.c_str(), target, sizeof(target) - 1);
  if (length <= 0) return std::nullopt;
  std::string_view text(target, static_cast<size_t>(length));
  std::optional<uint64_t> recorded_start;
  if (remembered) {
    const size_t colon = text.rfind(':');
    if (colon == std::string_view::npos) return std::nullopt;
    recorded_start = ParseNumber<uint64_t>(text.substr(colon + 1), 10);
    if (!recorded_start) return std::nullopt;
    text = text.substr(0, colon);
  }
  const std::optional<SingletonOwner> owner = ParseSingletonLock(text);
  if (!owner || owner->host != probe.host || !MisjudgedProcess(owner->pid, probe)) return std::nullopt;
  const std::optional<uint64_t> start = probe.start_ticks_of ? probe.start_ticks_of(owner->pid) : std::nullopt;
  if (remembered && start != recorded_start) return std::nullopt;
  return SeenOwner{owner->pid, std::string(text), start, remembered};
}

bool PutBackSingletonLock(const std::string& profile_dir, const SeenOwner& owner) {
  if (profile_dir.empty() || owner.target.empty()) return false;
  return symlink(owner.target.c_str(), FolderFile(profile_dir, kSingletonLockName).c_str()) == 0;
}

}

std::optional<SeenOwner> SeenMisjudgedOwner(const std::string& profile_dir, const ProfileProbe& probe) {
  if (profile_dir.empty() || probe.host.empty()) return std::nullopt;
  if (std::optional<SeenOwner> owner = OwnerNamedBy(FolderFile(profile_dir, kSingletonLockName), probe, false)) {
    return owner;
  }
  return OwnerNamedBy(FolderFile(profile_dir, kProfileOwnerName), probe, true);
}

namespace {

int64_t ModifiedMilliseconds(const struct stat& status) {
  return static_cast<int64_t>(status.st_mtim.tv_sec) * 1000 + static_cast<int64_t>(status.st_mtim.tv_nsec) / 1000000;
}

void RestampOwnSingletonLock(const std::string& profile_dir) {
  if (profile_dir.empty()) return;
  const std::string link = FolderFile(profile_dir, kSingletonLockName);
  char target[4096] = {};
  const ssize_t length = readlink(link.c_str(), target, sizeof(target) - 1);
  if (length <= 0) return;
  const std::optional<SingletonOwner> owner =
      ParseSingletonLock(std::string_view(target, static_cast<size_t>(length)));
  if (!owner || owner->pid != getpid()) return;
  const timespec now[2] = {{0, UTIME_NOW}, {0, UTIME_NOW}};
  utimensat(AT_FDCWD, link.c_str(), now, AT_SYMLINK_NOFOLLOW);
}

}

std::optional<LockHolder> ProfileLockHolder(int fd) {
  const std::optional<pid_t> pid = HolderPid(fd);
  struct stat status = {};
  if (!pid || fstat(fd, &status) != 0) return std::nullopt;
  return LockHolder{*pid, ModifiedMilliseconds(status)};
}

std::optional<pid_t> LiveSingletonOwner(const std::string& profile_dir,
                                        const ProfileProbe& probe,
                                        std::optional<LockHolder> holder) {
  if (profile_dir.empty() || probe.host.empty()) return std::nullopt;
  const std::string link = FolderFile(profile_dir, kSingletonLockName);
  char target[4096] = {};
  const ssize_t length = readlink(link.c_str(), target, sizeof(target) - 1);
  if (length <= 0) return std::nullopt;
  const std::optional<SingletonOwner> owner =
      ParseSingletonLock(std::string_view(target, static_cast<size_t>(length)));
  if (!owner || owner->host != probe.host) return std::nullopt;
  if (holder && owner->pid == holder->pid) {
    struct stat linked = {};
    if (lstat(link.c_str(), &linked) != 0 || ModifiedMilliseconds(linked) < holder->claimed_milliseconds) {
      return std::nullopt;
    }
    return owner->pid;
  }
  if (owner->pid == probe.self || !probe.executable_of) return std::nullopt;
  const std::optional<std::string> executable = probe.executable_of(owner->pid);
  if (!executable || !BrowserExecutable(*executable, probe.own_executable)) return std::nullopt;
  if (probe.command_line_of) {
    const std::optional<std::string> command_line = probe.command_line_of(owner->pid);
    if (command_line && ChildProcessCommandLine(*command_line)) return std::nullopt;
  }
  return owner->pid;
}

std::optional<int64_t> LockFileAge(int fd, int64_t now_realtime_milliseconds) {
  struct stat status = {};
  if (fd < 0 || fstat(fd, &status) != 0) return std::nullopt;
  const int64_t written = ModifiedMilliseconds(status);
  if (written > now_realtime_milliseconds) return std::nullopt;
  return now_realtime_milliseconds - written;
}

std::optional<pid_t> MisjudgedOwner(const std::string& profile_dir, const ProfileProbe& probe) {
  const std::optional<SeenOwner> seen = SeenMisjudgedOwner(profile_dir, probe);
  if (!seen) return std::nullopt;
  return seen->pid;
}

bool RememberOwner(const std::string& profile_dir, const SeenOwner& owner) {
  if (profile_dir.empty() || owner.target.empty() || !owner.start_ticks) return false;
  const std::string record = owner.target + ":" + std::to_string(*owner.start_ticks);
  const std::string link = FolderFile(profile_dir, kProfileOwnerName);
  const std::string staged = link + "." + std::to_string(getpid());
  unlink(staged.c_str());
  if (symlink(record.c_str(), staged.c_str()) != 0) return false;
  if (rename(staged.c_str(), link.c_str()) == 0) return true;
  unlink(staged.c_str());
  return false;
}

void ForgetOwner(const std::string& profile_dir) {
  if (!profile_dir.empty()) unlink(FolderFile(profile_dir, kProfileOwnerName).c_str());
}

std::optional<uint64_t> StartTicks(std::string_view stat) {
  constexpr int kStartTimeField = 20;
  const size_t name_end = stat.rfind(')');
  if (name_end == std::string_view::npos) return std::nullopt;
  std::string_view rest = stat.substr(name_end + 1);
  for (int field = 1;; ++field) {
    const size_t begin = rest.find_first_not_of(" \n");
    if (begin == std::string_view::npos) return std::nullopt;
    rest.remove_prefix(begin);
    const size_t end = std::min(rest.find_first_of(" \n"), rest.size());
    if (field == kStartTimeField) return ParseNumber<uint64_t>(rest.substr(0, end), 10);
    rest.remove_prefix(end);
  }
}

std::optional<int64_t> MillisecondsSinceStart(uint64_t start_ticks, int64_t ticks_per_second, int64_t boot_milliseconds) {
  if (ticks_per_second <= 0 || boot_milliseconds < 0) return std::nullopt;
  const uint64_t rate = static_cast<uint64_t>(ticks_per_second);
  const uint64_t whole_seconds = start_ticks / rate;
  if (whole_seconds > static_cast<uint64_t>(boot_milliseconds) / 1000) return std::nullopt;
  const uint64_t started = whole_seconds * 1000 + start_ticks % rate * 1000 / rate;
  if (started > static_cast<uint64_t>(boot_milliseconds)) return std::nullopt;
  return boot_milliseconds - static_cast<int64_t>(started);
}

OwnerSocket GuardProfile(const std::string& profile_dir,
                         const Owner& owner,
                         const OwnerAge& age_of,
                         Pacer& pacer,
                         bool* owner_seen) {
  const std::optional<pid_t> seen = owner();
  *owner_seen = seen.has_value();
  if (!seen) return OwnerSocket::kUnknown;
  const std::string link = FolderFile(profile_dir, kSingletonSocketName);
  const auto wait_for = [&age_of](pid_t pid) {
    const std::optional<int64_t> age = age_of ? age_of(pid) : std::nullopt;
    return std::max<int64_t>(0, age ? std::min(kGraceMilliseconds, kSettledOwnerMilliseconds - *age)
                                    : kGraceMilliseconds);
  };
  pid_t current = *seen;
  const int64_t start = pacer.Now();
  int64_t deadline = start + wait_for(current);
  for (;;) {
    if (const std::optional<sockaddr_un> address = Address(SocketBehind(link))) {
      Attempt attempt = ConnectOnce(*address, pacer, deadline);
      if (attempt.socket.valid()) return OwnerSocket::kAnswered;
      if (!attempt.problem.empty()) return OwnerSocket::kSilent;
    }
    const std::optional<pid_t> now_owner = owner();
    if (!now_owner) return OwnerSocket::kUnknown;
    if (*now_owner != current) {
      current = *now_owner;
      deadline = std::min(start + kGraceMilliseconds, pacer.Now() + wait_for(current));
    }
    const int64_t left = deadline - pacer.Now();
    if (left <= 0) return OwnerSocket::kSilent;
    pacer.Sleep(std::min(kRetryMilliseconds, left));
  }
}

void AwaitStartingHolder(const ProfileLock& profile, const Owner& owner, const HolderAge& holder_age, Pacer& pacer) {
  if (profile.dir.empty() || !profile.fd.valid() || profile.ours) return;
  const std::string path = FolderFile(profile.dir, kProfileLockFileName);
  int64_t deadline = pacer.Now() + kGraceMilliseconds;
  for (;;) {
    if (owner()) return;
    std::string problem;
    if (ProbeShared(profile.fd.get(), path, &problem) != LockState::kHeld) return;
    const std::optional<int64_t> age = holder_age ? holder_age() : std::nullopt;
    if (age) deadline = std::min(deadline, pacer.Now() + kSettledOwnerMilliseconds - *age);
    const int64_t left = deadline - pacer.Now();
    if (left <= 0) return;
    pacer.Sleep(std::min(kGraceRetryMilliseconds, left));
  }
}

Outcome RefuseBesideSilentOwner(const EngineLock& lock, OwnerSocket socket) {
  if (socket != OwnerSocket::kSilent || lock.profile.fd.valid() || lock.profile.dir.empty() || !lock.seen_owner) {
    return Outcome();
  }
  return ProfileInUse(lock.seen_owner->pid, lock.profile.dir);
}

Outcome ClaimEngine(const std::string& data_dir, EngineLock* lock, bool take) {
  if (data_dir.empty()) return Outcome();
  const std::string path = FolderFile(data_dir, kEngineLockFileName);
  LockFile file = OpenLockFile(path, true);
  if (!file.problem.empty()) return Failed("Ardia didn't start because " + file.problem + ".");
  std::string problem;
  const LockState state = take ? TakeExclusive(file.fd.get(), path, &problem) : LockState::kHeld;
  if (state == LockState::kOurs) {
    WriteHolder(file.fd.get());
  } else if (state != LockState::kHeld) {
    return Failed("Ardia didn't start because " + problem + ".");
  }
  lock->ours = state == LockState::kOurs;
  lock->fd = std::move(file.fd);
  return Outcome();
}

Outcome ClaimProfile(const std::string& profile_dir, ProfileLock* lock, LockNeed need, LockCall call) {
  if (profile_dir.empty()) return Outcome();
  const std::string path = FolderFile(profile_dir, kProfileLockFileName);
  LockFile file = OpenLockFile(path, true);
  if (!file.problem.empty()) return Failed("Ardia didn't start because " + file.problem + ".");
  std::string problem;
  int failure = 0;
  const LockState state = Flock(file.fd.get(), LOCK_EX, path, &problem, call, &failure);
  if (state == LockState::kRefused && need == LockNeed::kBestEffort && LocksUnsupported(failure)) {
    lock->dir = profile_dir;
    return Outcome();
  }
  if (state == LockState::kOurs) {
    WriteHolder(file.fd.get());
  } else if (state != LockState::kHeld) {
    return Failed("Ardia didn't start because " + problem + ".");
  }
  lock->dir = profile_dir;
  lock->ours = state == LockState::kOurs;
  lock->fd = std::move(file.fd);
  return Outcome();
}

Outcome ClaimLocks(const std::string& profile_dir, const std::string& data_dir, EngineLock* lock, LockCall call) {
  const LockNeed need = data_dir.empty() ? LockNeed::kBestEffort : LockNeed::kRequired;
  const Outcome profile = ClaimProfile(profile_dir, &lock->profile, need, call);
  if (profile.verdict != Verdict::kContinue) return profile;
  return ClaimEngine(data_dir, lock, !lock->profile.fd.valid() || lock->profile.ours);
}

Outcome HandOffAfterSingleton(const Launch& launch,
                              Pacer& pacer,
                              EngineLock* lock,
                              const std::function<void()>& release_singleton,
                              const OwnerCheck& owner) {
  ProfileLock& profile = lock->profile;
  if (profile.ours) {
    WriteHolder(profile.fd.get());
    RestampOwnSingletonLock(profile.dir);
  }
  const int64_t began = pacer.Now();
  std::optional<SeenOwner> legacy;
  if (lock->seen_owner && owner.still_misjudged && owner.still_misjudged(lock->seen_owner->pid)) {
    legacy = lock->seen_owner;
  }
  const auto starting_up = [&owner](pid_t pid) {
    if (owner.still_misjudged && !owner.still_misjudged(pid)) return false;
    const std::optional<int64_t> age = owner.age_of ? owner.age_of(pid) : std::nullopt;
    return !age || *age < kSettledOwnerMilliseconds;
  };
  const bool owner_named_by_lock =
      lock->profile_owner_seen &&
      (!lock->seen_owner || (!lock->seen_owner->remembered && starting_up(lock->seen_owner->pid)));
  bool released_singleton = false;
  const std::function<void()> release = [&] {
    if (released_singleton) return;
    released_singleton = true;
    const bool unrecorded =
        legacy && (profile.ours || !profile.fd.valid()) && !(owner.remember && owner.remember(*legacy));
    release_singleton();
    if (unrecorded) PutBackSingletonLock(profile.dir, *legacy);
  };
  const bool app = !launch.data_dir.empty() && lock->fd.valid();
  const std::string profile_path = FolderFile(profile.dir, kProfileLockFileName);
  const std::string engine_path = app ? FolderFile(launch.data_dir, kEngineLockFileName) : std::string();
  bool profile_held = profile.fd.valid() && !profile.ours;
  bool engine_held = app && !lock->ours;
  const auto settle = [&](std::string* why) {
    if (profile_held) {
      const LockState state = TakeExclusive(profile.fd.get(), profile_path, why);
      if (state == LockState::kRefused) return state;
      if (state == LockState::kOurs) {
        WriteHolder(profile.fd.get());
        RestampOwnSingletonLock(profile.dir);
        profile.ours = true;
        profile_held = false;
      }
    }
    if (engine_held && !profile_held) {
      const LockState state = TakeExclusive(lock->fd.get(), engine_path, why);
      if (state == LockState::kRefused) return state;
      if (state == LockState::kOurs) {
        WriteHolder(lock->fd.get());
        lock->ours = true;
        engine_held = false;
      }
    }
    return profile_held || engine_held ? LockState::kHeld : LockState::kOurs;
  };
  std::string problem;
  LockState state = settle(&problem);
  Graced graced;
  const int engine_fd = lock->fd.get();
  const Holder engine_holder = [engine_fd] { return HolderPid(engine_fd); };
  if (state == LockState::kHeld && !owner_named_by_lock) {
    graced = AwaitGrace(engine_held ? FolderFile(launch.data_dir, kSocketName) : std::string(), pacer, settle,
                        engine_holder, FirstRequest(launch));
    if (graced.free) {
      state = LockState::kOurs;
    } else if (!graced.problem.empty()) {
      state = LockState::kRefused;
      problem = graced.problem;
    }
  }
  if (state == LockState::kOurs) {
    if (legacy && !(owner.still_misjudged && owner.still_misjudged(legacy->pid))) legacy.reset();
    if (owner.current) {
      if (std::optional<SeenOwner> now = owner.current()) {
        legacy = std::move(now);
      } else if (!legacy && profile.ours && owner.forget) {
        owner.forget();
      }
    }
    if (app) {
      Outcome earlier = HandOffToEarlier(launch, pacer, release, !owner_named_by_lock);
      if (!legacy || earlier.verdict != Verdict::kContinue) return earlier;
      const auto owner_stays = [&] { return owner.still_misjudged && owner.still_misjudged(legacy->pid); };
      if (!released_singleton && !owner_named_by_lock) {
        for (int64_t left = began + kGraceMilliseconds - pacer.Now(); left > 0 && owner_stays();
             left = began + kGraceMilliseconds - pacer.Now()) {
          pacer.Sleep(std::min(kGraceRetryMilliseconds, left));
        }
      }
      if (!released_singleton && !owner_stays()) return earlier;
    } else if (!legacy) {
      return Outcome();
    }
    release();
    return ProfileInUse(legacy->pid, profile.dir);
  }
  release();
  if (state != LockState::kHeld) return Failed("Ardia didn't start because " + problem + ".");
  if (!engine_held ||
      (profile_held && !graced.first_sent && ProbeShared(engine_fd, engine_path, &problem) != LockState::kHeld)) {
    return ProfileInUse(HolderPid(profile.fd.get()), profile.dir);
  }
  const Recheck recheck = [engine_fd, &engine_path](std::string* why) {
    return ProbeShared(engine_fd, engine_path, why);
  };
  bool released = false;
  Outcome outcome = Hand(launch, pacer, recheck, engine_fd, &released, std::move(graced));
  if (released) {
    return Failed("The Ardia that was using " + launch.data_dir + " quit before it took this launch. Open Ardia again.");
  }
  return outcome;
}

Outcome HandOffToEarlier(const Launch& launch,
                         Pacer& pacer,
                         const std::function<void()>& release_singleton,
                         bool grace) {
  if (launch.data_dir.empty()) return Outcome();
  const std::string path = FolderFile(launch.data_dir, kLockFileName);
  LockFile lock = OpenLockFile(path, false);
  if (lock.missing) return Outcome();
  std::string problem = lock.problem;
  LockState state = problem.empty() ? ProbeShared(lock.fd.get(), path, &problem) : LockState::kRefused;
  if (state == LockState::kOurs) return Outcome();
  const int fd = lock.fd.get();
  const Recheck recheck = [fd, &path](std::string* why) { return ProbeShared(fd, path, why); };
  const Holder holder = [fd] { return HolderPid(fd); };
  Graced graced;
  if (state == LockState::kHeld && grace) {
    graced = AwaitGrace(FolderFile(launch.data_dir, kSocketName), pacer, recheck, holder, FirstRequest(launch));
    if (graced.free) return Outcome();
    if (!graced.problem.empty()) {
      state = LockState::kRefused;
      problem = graced.problem;
    }
  }
  release_singleton();
  if (state != LockState::kHeld) return Failed("Ardia didn't start because " + problem + ".");
  bool released = false;
  Outcome outcome = Hand(launch, pacer, recheck, fd, &released, std::move(graced));
  if (released) {
    return Failed("An earlier Ardia was using " + launch.data_dir +
                  " but quit before it took this launch. Open Ardia again.");
  }
  return outcome;
}

}
