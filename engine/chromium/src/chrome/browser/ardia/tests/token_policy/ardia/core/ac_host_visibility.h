#pragma once

namespace content {
class WebContents;
}

namespace ardiacore {
inline bool InAutomationWindow(content::WebContents*) { return false; }
}
