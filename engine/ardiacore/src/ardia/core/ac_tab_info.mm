#include "ardia/core/ac_tab_info.h"

#include "base/json/json_writer.h"
#include "base/strings/sys_string_conversions.h"
#include "chrome/browser/ardia/ac_tab_info_shared.h"
#include "url/gurl.h"

namespace ardiacore {

namespace {

NSDictionary* DictionaryFromValue(base::DictValue value) {
  const std::optional<std::string> json = base::WriteJson(value);
  if (!json) {
    return @{};
  }
  NSData* data = [base::SysUTF8ToNSString(*json)
      dataUsingEncoding:NSUTF8StringEncoding];
  if (!data) {
    return @{};
  }
  id result = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
  return [result isKindOfClass:NSDictionary.class] ? result : @{};
}

}

NSDictionary* SecurityInfoFor(content::WebContents* contents) {
  return DictionaryFromValue(ardia::SecurityInfoFor(contents));
}

NSString* OriginOf(const GURL& url) {
  const std::string origin = ardia::OriginOf(url);
  return origin.empty() ? nil : base::SysUTF8ToNSString(origin);
}

}
