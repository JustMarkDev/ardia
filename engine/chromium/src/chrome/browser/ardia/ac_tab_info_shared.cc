#include "chrome/browser/ardia/ac_tab_info_shared.h"

#include <utility>

#include "base/strings/stringprintf.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/ui/recently_audible_helper.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/ssl_status.h"
#include "content/public/browser/web_contents.h"
#include "net/cert/cert_status_flags.h"
#include "net/cert/x509_cert_types.h"
#include "net/cert/x509_certificate.h"
#include "net/ssl/ssl_connection_status_flags.h"
#include "url/gurl.h"

namespace ardia {

namespace {

constexpr net::CertStatus kCertErrorMask =
    net::CERT_STATUS_ALL_ERRORS &
    ~(net::CERT_STATUS_NO_REVOCATION_MECHANISM |
      net::CERT_STATUS_UNABLE_TO_CHECK_REVOCATION);

}

std::string HexFingerprint(base::span<const uint8_t> bytes) {
  std::string text;
  for (uint8_t byte : bytes) {
    if (!text.empty()) {
      text.push_back(':');
    }
    text += base::StringPrintf("%02X", byte);
  }
  return text;
}

std::string OriginOf(const GURL& url) {
  if (!url.SchemeIsHTTPOrHTTPS() || url.host().empty()) {
    return {};
  }
  std::string origin = std::string(url.scheme()) + "://" + std::string(url.host());
  if (url.has_port()) {
    origin += ":" + std::string(url.port());
  }
  return origin;
}

const char* TlsVersionName(int connection_status) {
  switch (net::SSLConnectionStatusToVersion(connection_status)) {
    case net::SSL_CONNECTION_VERSION_TLS1:
      return "TLS 1.0";
    case net::SSL_CONNECTION_VERSION_TLS1_1:
      return "TLS 1.1";
    case net::SSL_CONNECTION_VERSION_TLS1_2:
      return "TLS 1.2";
    case net::SSL_CONNECTION_VERSION_TLS1_3:
      return "TLS 1.3";
    case net::SSL_CONNECTION_VERSION_QUIC:
      return "QUIC";
    default:
      return nullptr;
  }
}

base::DictValue CertPrincipalDict(const net::CertPrincipal& principal) {
  base::ListValue organizations;
  for (const std::string& org : principal.organization_names) {
    organizations.Append(org);
  }
  base::DictValue result;
  result.Set("commonName", principal.common_name);
  result.Set("displayName", principal.GetDisplayName());
  result.Set("organizations", std::move(organizations));
  result.Set("country", principal.country_name);
  return result;
}

base::ListValue CertErrorList(net::CertStatus status) {
  static constexpr std::pair<net::CertStatus, const char*> kErrors[] = {
      {net::CERT_STATUS_COMMON_NAME_INVALID, "nameMismatch"},
      {net::CERT_STATUS_DATE_INVALID, "dateInvalid"},
      {net::CERT_STATUS_AUTHORITY_INVALID, "authorityInvalid"},
      {net::CERT_STATUS_REVOKED, "revoked"},
      {net::CERT_STATUS_INVALID, "invalid"},
      {net::CERT_STATUS_WEAK_SIGNATURE_ALGORITHM, "weakSignature"},
      {net::CERT_STATUS_NON_UNIQUE_NAME, "nonUniqueName"},
      {net::CERT_STATUS_WEAK_KEY, "weakKey"},
      {net::CERT_STATUS_PINNED_KEY_MISSING, "pinnedKeyMissing"},
      {net::CERT_STATUS_NAME_CONSTRAINT_VIOLATION, "nameConstraint"},
      {net::CERT_STATUS_VALIDITY_TOO_LONG, "validityTooLong"},
      {net::CERT_STATUS_CERTIFICATE_TRANSPARENCY_REQUIRED,
       "certificateTransparency"},
  };
  base::ListValue names;
  for (const auto& [bit, name] : kErrors) {
    if (status & bit) {
      names.Append(name);
    }
  }
  return names;
}

base::DictValue CertificateInfo(const net::X509Certificate* cert) {
  base::DictValue info;
  if (!cert) {
    return info;
  }
  const net::SHA256HashValue sha256 =
      net::X509Certificate::CalculateFingerprint256(cert->cert_buffer());
  info.Set("subject", CertPrincipalDict(cert->subject()));
  info.Set("issuer", CertPrincipalDict(cert->issuer()));
  info.Set("validFrom", cert->valid_start().InMillisecondsFSinceUnixEpoch());
  info.Set("validUntil", cert->valid_expiry().InMillisecondsFSinceUnixEpoch());
  info.Set("chainLength", static_cast<int>(cert->intermediate_buffers().size() + 1));
  info.Set("serialNumber", HexFingerprint(cert->serial_number()));
  info.Set("sha256", HexFingerprint(sha256));
  return info;
}

base::DictValue SecurityInfoFor(content::WebContents* contents) {
  base::DictValue info;
  if (!contents) {
    info.Set("level", "none");
    return info;
  }
  content::NavigationEntry* entry = contents->GetController().GetVisibleEntry();
  const GURL url = entry ? entry->GetURL() : contents->GetVisibleURL();
  const std::string origin = OriginOf(url);
  info.Set("url", url.spec());
  info.Set("origin", origin.empty() ? base::Value() : base::Value(origin));
  if (url.SchemeIs("http") || url.SchemeIs("ws")) {
    info.Set("level", "insecure");
    return info;
  }
  if (!url.SchemeIs("https") && !url.SchemeIs("wss")) {
    info.Set("level",
             !url.is_empty() && url != GURL("about:blank") ? "local" : "none");
    return info;
  }
  if (!entry) {
    info.Set("level", "none");
    return info;
  }
  const content::SSLStatus& ssl = entry->GetSSL();
  const net::CertStatus errors = ssl.cert_status & kCertErrorMask;
  const int content_status = ssl.content_status;
  const char* level = "secure";
  if (errors || !ssl.certificate) {
    level = "certificateError";
  } else if (content_status &
             (content::SSLStatus::RAN_INSECURE_CONTENT |
              content::SSLStatus::DISPLAYED_INSECURE_CONTENT |
              content::SSLStatus::RAN_CONTENT_WITH_CERT_ERRORS |
              content::SSLStatus::DISPLAYED_CONTENT_WITH_CERT_ERRORS)) {
    level = "mixed";
  }
  info.Set("level", level);
  info.Set("certificateErrors", CertErrorList(errors));
  if (content_status & (content::SSLStatus::RAN_INSECURE_CONTENT |
                        content::SSLStatus::RAN_CONTENT_WITH_CERT_ERRORS)) {
    info.Set("mixedContent", "ran");
  } else if (content_status &
             (content::SSLStatus::DISPLAYED_INSECURE_CONTENT |
              content::SSLStatus::DISPLAYED_CONTENT_WITH_CERT_ERRORS)) {
    info.Set("mixedContent", "displayed");
  } else {
    info.Set("mixedContent", base::Value());
  }
  info.Set("isEV", (ssl.cert_status & net::CERT_STATUS_IS_EV) != 0);
  if (const char* protocol = TlsVersionName(ssl.connection_status)) {
    info.Set("protocol", protocol);
  }
  if (const net::X509Certificate* cert = ssl.certificate.get()) {
    info.Set("certificate", CertificateInfo(cert));
  }
  return info;
}

base::DictValue MediaStateFor(content::WebContents* contents) {
  base::DictValue data;
  if (!contents) {
    data.Set("playing", false);
    data.Set("audible", false);
    data.Set("muted", false);
    return data;
  }
  bool playing = contents->IsCurrentlyAudible();
  if (auto* helper = RecentlyAudibleHelper::FromWebContents(contents)) {
    playing = helper->WasRecentlyAudible();
  }
  data.Set("playing", playing);
  data.Set("audible", contents->IsCurrentlyAudible());
  data.Set("muted", contents->IsAudioMuted());
  return data;
}

base::ListValue NavigationEntriesFor(content::WebContents* contents) {
  return NavigationEntriesFor(contents, false);
}

base::ListValue NavigationEntriesFor(content::WebContents* contents,
                                     bool use_display_url) {
  base::ListValue entries;
  if (!contents) {
    return entries;
  }
  content::NavigationController& controller = contents->GetController();
  const int current = controller.GetCurrentEntryIndex();
  const int committed = controller.GetLastCommittedEntryIndex();
  for (int i = 0; i < controller.GetEntryCount(); ++i) {
    content::NavigationEntry* entry = controller.GetEntryAtIndex(i);
    base::DictValue item;
    item.Set("url",
             (use_display_url ? entry->GetVirtualURL() : entry->GetURL()).spec());
    item.Set("title", base::UTF16ToUTF8(use_display_url ? entry->GetTitleForDisplay()
                                                        : entry->GetTitle()));
    if (use_display_url) {
      item.Set("index", i);
    }
    item.Set("current", i == current);
    if (!use_display_url) {
      item.Set("committed", i == committed);
    }
    entries.Append(std::move(item));
  }
  return entries;
}

}
