#ifndef CHROME_BROWSER_ARDIA_AC_TAB_INFO_SHARED_H_
#define CHROME_BROWSER_ARDIA_AC_TAB_INFO_SHARED_H_

#include <cstdint>
#include <string>

#include "base/containers/span.h"
#include "base/values.h"
#include "net/cert/cert_status_flags.h"

class GURL;

namespace content {
class WebContents;
}

namespace net {
struct CertPrincipal;
class X509Certificate;
}

namespace ardia {

std::string HexFingerprint(base::span<const uint8_t> bytes);
std::string OriginOf(const GURL& url);
const char* TlsVersionName(int connection_status);
base::DictValue CertPrincipalDict(const net::CertPrincipal& principal);
base::ListValue CertErrorList(net::CertStatus status);
base::DictValue CertificateInfo(const net::X509Certificate* cert);
base::DictValue SecurityInfoFor(content::WebContents* contents);
base::DictValue MediaStateFor(content::WebContents* contents);
base::ListValue NavigationEntriesFor(content::WebContents* contents);
base::ListValue NavigationEntriesFor(content::WebContents* contents,
                                     bool use_display_url);

}

#endif
