#include "ardia/desktop/ac_desktop_link_to_copy.h"

#include <utility>

#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "base/json/json_reader.h"
#include "base/no_destructor.h"
#include "content/public/browser/web_contents.h"
#include "url/gurl.h"

extern GURL (*g_ardia_link_to_copy)(content::WebContents* contents,
                                    const GURL& link);

namespace ardia::desktop {

namespace {

DesktopQuestion& Ask() {
  static base::NoDestructor<DesktopQuestion> ask;
  return *ask;
}

GURL LinkToCopy(content::WebContents* contents, const GURL& link) {
  DesktopTabObserver* tab =
      contents ? DesktopTabObserver::FromWebContents(contents) : nullptr;
  if (!tab || tab->key().empty() || !link.SchemeIsHTTPOrHTTPS()) {
    return link;
  }
  base::DictValue question;
  question.Set("question", "linkToCopy");
  question.Set("tab", tab->key());
  question.Set("value", link.spec());
  const std::optional<std::string> reply = Ask().Run(question);
  const std::optional<base::Value> answer =
      reply ? base::JSONReader::Read(*reply, base::JSON_PARSE_RFC)
            : std::nullopt;
  if (!answer || !answer->is_string()) {
    return link;
  }
  const GURL cleaned(answer->GetString());
  return cleaned.is_valid() && cleaned.SchemeIsHTTPOrHTTPS() ? cleaned : link;
}

}

void InstallDesktopLinkToCopy(DesktopQuestion ask) {
  Ask() = std::move(ask);
  g_ardia_link_to_copy = &LinkToCopy;
}

}
