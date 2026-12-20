#ifndef ARDIA_DESKTOP_AC_DESKTOP_SEARCH_ENGINES_H_
#define ARDIA_DESKTOP_AC_DESKTOP_SEARCH_ENGINES_H_

#include <optional>
#include <string>

namespace ardia::desktop {

std::optional<std::string> SetDesktopDefaultSearchEngine(std::string name,
                                                         std::string keyword,
                                                         std::string url);

}

#endif
