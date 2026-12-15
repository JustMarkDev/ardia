#import "ardia/core/public/ArdiaCore.h"

#include <algorithm>
#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

#include "base/functional/bind.h"
#include "base/scoped_observation.h"
#include "base/strings/sys_string_conversions.h"
#include "base/time/time.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_observer.h"
#include "content/public/browser/storage_partition.h"
#include "net/base/mime_sniffer.h"
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "net/traffic_annotation/network_traffic_annotation.h"
#include "ardia/core/ardiacore_internal.h"
#include "services/network/public/cpp/resource_request.h"
#include "services/network/public/cpp/shared_url_loader_factory.h"
#include "services/network/public/cpp/simple_url_loader.h"
#include "services/network/public/mojom/url_response_head.mojom.h"
#include "third_party/blink/public/common/mime_util/mime_util.h"
#include "url/gurl.h"

namespace {

constexpr base::TimeDelta kTimeout = base::Seconds(30);

constexpr net::NetworkTrafficAnnotationTag kTrafficAnnotation =
    net::DefineNetworkTrafficAnnotation("ardia_icon_fetch", R"(
      semantics {
        sender: "Ardia favicons"
        description:
          "Downloads the favicon of a page the browser shows without a live "
          "tab (a restored or unloaded tab, a bookmark, a history entry)."
        trigger: "The sidebar, bookmarks or history list a page with no icon."
        data: "None: no cookies or credentials are sent."
        destination: WEBSITE
      }
      policy {
        cookies_allowed: NO
        setting: "None."
        policy_exception_justification: "Not implemented."
      })");

bool IsAvif(std::string_view body) {
  if (body.size() < 16 || body.substr(4, 4) != "ftyp") {
    return false;
  }
  const size_t box = std::min<size_t>(
      body.size(), (size_t{static_cast<uint8_t>(body[0])} << 24) |
                       (size_t{static_cast<uint8_t>(body[1])} << 16) |
                       (size_t{static_cast<uint8_t>(body[2])} << 8) |
                       size_t{static_cast<uint8_t>(body[3])});
  for (size_t at = 8; at + 4 <= box; at += at == 8 ? 8 : 4) {
    const std::string_view brand = body.substr(at, 4);
    if (brand == "avif" || brand == "avis") {
      return true;
    }
  }
  return false;
}

bool IsSvgSpace(char c) {
  return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\f';
}

bool DecodeUtf8CodePoint(std::string_view text, size_t* index, uint32_t* cp) {
  if (*index >= text.size()) {
    return false;
  }
  const unsigned char b0 = static_cast<unsigned char>(text[*index]);
  if (b0 < 0x80) {
    *cp = b0;
    ++(*index);
    return true;
  }
  if ((b0 & 0xE0) == 0xC0) {
    if (*index + 1 >= text.size()) {
      return false;
    }
    const unsigned char b1 = static_cast<unsigned char>(text[*index + 1]);
    if ((b1 & 0xC0) != 0x80) {
      return false;
    }
    const uint32_t value = ((b0 & 0x1Fu) << 6) | (b1 & 0x3Fu);
    if (value < 0x80) {
      return false;
    }
    *cp = value;
    *index += 2;
    return true;
  }
  if ((b0 & 0xF0) == 0xE0) {
    if (*index + 2 >= text.size()) {
      return false;
    }
    const unsigned char b1 = static_cast<unsigned char>(text[*index + 1]);
    const unsigned char b2 = static_cast<unsigned char>(text[*index + 2]);
    if ((b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80) {
      return false;
    }
    const uint32_t value =
        ((b0 & 0x0Fu) << 12) | ((b1 & 0x3Fu) << 6) | (b2 & 0x3Fu);
    if (value < 0x800 || (value >= 0xD800 && value <= 0xDFFF)) {
      return false;
    }
    *cp = value;
    *index += 3;
    return true;
  }
  if ((b0 & 0xF8) == 0xF0) {
    if (*index + 3 >= text.size()) {
      return false;
    }
    const unsigned char b1 = static_cast<unsigned char>(text[*index + 1]);
    const unsigned char b2 = static_cast<unsigned char>(text[*index + 2]);
    const unsigned char b3 = static_cast<unsigned char>(text[*index + 3]);
    if ((b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80 || (b3 & 0xC0) != 0x80) {
      return false;
    }
    const uint32_t value = ((b0 & 0x07u) << 18) | ((b1 & 0x3Fu) << 12) |
                           ((b2 & 0x3Fu) << 6) | (b3 & 0x3Fu);
    if (value < 0x10000 || value > 0x10FFFF) {
      return false;
    }
    *cp = value;
    *index += 4;
    return true;
  }
  return false;
}

bool IsXmlNcNameStartChar(uint32_t cp) {
  return (cp >= 'A' && cp <= 'Z') || cp == '_' || (cp >= 'a' && cp <= 'z') ||
         (cp >= 0xC0 && cp <= 0xD6) || (cp >= 0xD8 && cp <= 0xF6) ||
         (cp >= 0xF8 && cp <= 0x2FF) || (cp >= 0x370 && cp <= 0x37D) ||
         (cp >= 0x37F && cp <= 0x1FFF) || (cp >= 0x200C && cp <= 0x200D) ||
         (cp >= 0x2070 && cp <= 0x218F) || (cp >= 0x2C00 && cp <= 0x2FEF) ||
         (cp >= 0x3001 && cp <= 0xD7FF) || (cp >= 0xF900 && cp <= 0xFDCF) ||
         (cp >= 0xFDF0 && cp <= 0xFFFD) || (cp >= 0x10000 && cp <= 0xEFFFF);
}

bool IsXmlNcNameChar(uint32_t cp) {
  return IsXmlNcNameStartChar(cp) || cp == '-' || cp == '.' ||
         (cp >= '0' && cp <= '9') || cp == 0xB7 ||
         (cp >= 0x0300 && cp <= 0x036F) || (cp >= 0x203F && cp <= 0x2040);
}

bool IsXmlNcName(std::string_view text) {
  if (text.empty()) {
    return false;
  }
  size_t index = 0;
  uint32_t cp = 0;
  if (!DecodeUtf8CodePoint(text, &index, &cp) || !IsXmlNcNameStartChar(cp)) {
    return false;
  }
  while (index < text.size()) {
    if (!DecodeUtf8CodePoint(text, &index, &cp) || !IsXmlNcNameChar(cp)) {
      return false;
    }
  }
  return true;
}

char AsciiLower(char c) {
  return (c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : c;
}

bool StartsWithAsciiIgnoreCase(std::string_view text, std::string_view prefix) {
  if (text.size() < prefix.size()) {
    return false;
  }
  for (size_t i = 0; i < prefix.size(); ++i) {
    if (AsciiLower(text[i]) != AsciiLower(prefix[i])) {
      return false;
    }
  }
  return true;
}

bool EqualsAsciiIgnoreCase(std::string_view text, std::string_view expected) {
  return text.size() == expected.size() &&
         StartsWithAsciiIgnoreCase(text, expected);
}

bool SkipSvgDoctype(std::string_view body, size_t* pos) {
  size_t i = *pos + 9;
  char quote = '\0';
  int brackets = 0;
  for (; i < body.size(); ++i) {
    const char c = body[i];
    if (quote != '\0') {
      if (c == quote) {
        quote = '\0';
      }
      continue;
    }
    if (brackets > 0) {
      const std::string_view sub = body.substr(i);
      if (sub.starts_with("<!--")) {
        const size_t end = body.find("-->", i + 4);
        if (end == std::string_view::npos) {
          return false;
        }
        i = end + 2;
        continue;
      }
      if (sub.starts_with("<?")) {
        const size_t end = body.find("?>", i + 2);
        if (end == std::string_view::npos) {
          return false;
        }
        i = end + 1;
        continue;
      }
    }
    if (c == '\'' || c == '"') {
      quote = c;
    } else if (c == '[') {
      ++brackets;
    } else if (c == ']' && brackets > 0) {
      --brackets;
    } else if (c == '>' && brackets == 0) {
      *pos = i + 1;
      return true;
    }
  }
  return false;
}

bool HasClosedSvgStartTag(std::string_view rest, size_t after_name) {
  if (after_name >= rest.size()) {
    return false;
  }
  const char boundary = rest[after_name];
  if (boundary == '>') {
    return true;
  }
  if (boundary == '/') {
    return after_name + 1 < rest.size() && rest[after_name + 1] == '>';
  }
  if (!IsSvgSpace(boundary)) {
    return false;
  }
  char quote = '\0';
  for (size_t i = after_name + 1; i < rest.size(); ++i) {
    const char c = rest[i];
    if (quote != '\0') {
      if (c == quote) {
        quote = '\0';
      }
      continue;
    }
    if (c == '\'' || c == '"') {
      quote = c;
    } else if (c == '>') {
      return true;
    } else if (c == '<') {
      return false;
    }
  }
  return false;
}

bool IsSvg(std::string_view body) {
  size_t pos = 0;
  if (body.size() >= 3 && body.starts_with("\xEF\xBB\xBF")) {
    pos = 3;
  }
  while (pos < body.size()) {
    while (pos < body.size() && IsSvgSpace(body[pos])) {
      ++pos;
    }
    const std::string_view rest = body.substr(pos);
    if (rest.starts_with("<!--")) {
      const size_t end = body.find("-->", pos + 4);
      if (end == std::string_view::npos) {
        return false;
      }
      pos = end + 3;
      continue;
    }
    if (rest.starts_with("<?")) {
      const size_t end = body.find("?>", pos + 2);
      if (end == std::string_view::npos) {
        return false;
      }
      pos = end + 2;
      continue;
    }
    if (StartsWithAsciiIgnoreCase(rest, "<!doctype") && rest.size() > 9 &&
        (IsSvgSpace(rest[9]) || rest[9] == '[' || rest[9] == '>')) {
      if (!SkipSvgDoctype(body, &pos)) {
        return false;
      }
      continue;
    }
    break;
  }
  const std::string_view rest = body.substr(pos);
  if (rest.size() < 5 || rest[0] != '<') {
    return false;
  }
  size_t name_end = 1;
  while (name_end < rest.size() && !IsSvgSpace(rest[name_end]) &&
         rest[name_end] != '>' && rest[name_end] != '/') {
    ++name_end;
  }
  const std::string_view tag_name = rest.substr(1, name_end - 1);
  const size_t colon = tag_name.find(':');
  if (colon == std::string_view::npos) {
    if (!EqualsAsciiIgnoreCase(tag_name, "svg")) {
      return false;
    }
  } else {
    const std::string_view prefix = tag_name.substr(0, colon);
    const std::string_view local = tag_name.substr(colon + 1);
    if (!IsXmlNcName(prefix) || !EqualsAsciiIgnoreCase(local, "svg")) {
      return false;
    }
  }
  return HasClosedSvgStartTag(rest, name_end);
}

bool IsIconBody(std::string_view body, const std::string& mime_type) {
  if (body.empty()) {
    return false;
  }
  if (mime_type == "image/svg+xml" && IsSvg(body)) {
    return true;
  }
  if (IsAvif(body)) {
    return blink::IsSupportedImageMimeType("image/avif");
  }
  if (body.starts_with(std::string_view("\x00\x00\x02\x00", 4))) {
    return true;
  }
  std::string sniffed;
  return net::SniffMimeTypeFromLocalData(body, &sniffed) &&
         (sniffed == "image/png" || sniffed == "image/jpeg" ||
          sniffed == "image/gif" || sniffed == "image/webp" ||
          sniffed == "image/x-icon" || sniffed == "image/bmp");
}

class IconFetch : public ProfileObserver {
 public:
  static void Start(Profile* profile,
                    const GURL& url,
                    size_t max_bytes,
                    void (^completion)(NSData* _Nullable)) {
    (new IconFetch(profile, completion))->Load(profile, url, max_bytes);
  }

  IconFetch(const IconFetch&) = delete;
  IconFetch& operator=(const IconFetch&) = delete;

 private:
  IconFetch(Profile* profile, void (^completion)(NSData* _Nullable))
      : completion_(completion) {
    observation_.Observe(profile);
  }
  ~IconFetch() override = default;

  void Load(Profile* profile, const GURL& url, size_t max_bytes) {
    auto request = std::make_unique<network::ResourceRequest>();
    request->url = url;
    request->method = "GET";
    request->credentials_mode = network::mojom::CredentialsMode::kOmit;
    request->destination = network::mojom::RequestDestination::kImage;
    loader_ = network::SimpleURLLoader::Create(std::move(request),
                                               kTrafficAnnotation);
    loader_->SetTimeoutDuration(kTimeout);
    loader_->DownloadToString(
        profile->GetDefaultStoragePartition()
            ->GetURLLoaderFactoryForBrowserProcess()
            .get(),
        base::BindOnce(&IconFetch::OnLoaded, base::Unretained(this)),
        max_bytes);
  }

  void OnLoaded(std::optional<std::string> body) {
    const network::mojom::URLResponseHead* head = loader_->ResponseInfo();
    const bool ok = loader_->NetError() == net::OK && body && head &&
                    head->headers && head->headers->response_code() == 200 &&
                    IsIconBody(*body, head->mime_type);
    Finish(ok ? [NSData dataWithBytes:body->data() length:body->size()] : nil);
  }

  void OnProfileWillBeDestroyed(Profile* profile) override { Finish(nil); }

  void Finish(NSData* _Nullable data) {
    void (^completion)(NSData* _Nullable) = completion_;
    delete this;
    dispatch_async(dispatch_get_main_queue(), ^{
      completion(data);
    });
  }

  void (^completion_)(NSData* _Nullable);
  std::unique_ptr<network::SimpleURLLoader> loader_;
  base::ScopedObservation<Profile, ProfileObserver> observation_{this};
};

}

@implementation ArdiaCoreProfile (Icons)

- (void)fetchIcon:(NSString*)url
         maxBytes:(NSUInteger)maxBytes
       completion:(void (^)(NSData* _Nullable body))completion {
  const GURL target(base::SysNSStringToUTF8(url ?: @""));
  Profile* profile = self.chromeProfile;
  if (!profile || ardiacore::IsProfileDying(profile) ||
      !target.SchemeIsHTTPOrHTTPS() || maxBytes == 0) {
    dispatch_async(dispatch_get_main_queue(), ^{
      completion(nil);
    });
    return;
  }
  IconFetch::Start(
      profile, target,
      std::min<size_t>(maxBytes,
                       network::SimpleURLLoader::kMaxBoundedStringDownloadSize),
      completion);
}

@end
