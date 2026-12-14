from pathlib import Path
import subprocess
import tempfile
import unittest


PATCH = Path(__file__).resolve().parents[6] / "patches/chromium-extension-tab-opener.patch"


class PdfTabOpener(unittest.TestCase):
    def test_pdf_sender_is_the_opener_only_in_its_own_strip(self):
        patched = "\n".join(
            line[1:] for line in PATCH.read_text().splitlines()
            if line.startswith((" ", "+")) and not line.startswith("+++")
        )
        create = patched.split("options.split_with_tab_id = split_with_tab_id_;", 1)[1]
        create = create.split("base::expected<content::WebContents*", 1)[0]
        transfer = patched.split("navigate_params.tabstrip_index = index;", 1)[1]
        transfer = transfer.split("navigate_params.user_gesture", 1)[0]
        insert = patched.split("TabStripModel* strip = params->browser->GetTabStripModel();", 1)[1]
        insert = insert.split("strip->AddTab(", 1)[0]
        source = HARNESS.replace("CREATE_TAB", create)
        source = source.replace("TRANSFER_OPENER", transfer).replace("INSERT_TAB", insert)
        with tempfile.TemporaryDirectory() as directory:
            binary = Path(directory) / "pdf_opener"
            subprocess.run(["c++", "-std=c++20", "-x", "c++", "-", "-o", binary],
                           input=source, text=True, check=True)
            subprocess.run([binary], check=True)


HARNESS = r"""
#include <cassert>

namespace content {
struct WebContents {
  WebContents* outer = nullptr;
  WebContents* GetOutermostWebContents() { return outer ? outer : this; }
  WebContents* GetWeakPtr() { return this; }
};
}
using content::WebContents;
namespace extension_misc {
constexpr int kPdfExtensionId = 1;
}
struct Extension {
  int identifier;
  int id() const { return identifier; }
};
struct Weak {
  WebContents* value = nullptr;
  Weak& operator=(WebContents* p) { value = p; return *this; }
  WebContents* get() const { return value; }
  explicit operator bool() const { return value; }
};
struct Params { Weak tabstrip_opener; };
struct TabStripModel {
  static constexpr int kNoTab = -1;
  WebContents* tabs[2];
  int GetIndexOfWebContents(WebContents* tab) {
    return tabs[0] == tab ? 0 : tabs[1] == tab ? 1 : kNoTab;
  }
  WebContents* GetTabAtIndex(int index) { return tabs[index]; }
};
struct Tab {
  WebContents* opener = nullptr;
  void set_opener(WebContents* tab) { opener = tab; }
};
WebContents* Open(TabStripModel* strip, Extension* caller, WebContents* sender,
                  WebContents* opener_tab = nullptr) {
  auto extension = [&] { return caller; };
  auto GetSenderWebContents = [&] { return sender; };
  Params options;
  CREATE_TAB
  Params navigate_params;
  {
    const auto& params = options;
    TRANSFER_OPENER
  }
  auto* params = &navigate_params;
  Tab tab;
  auto* tab_to_insert = &tab;
  INSERT_TAB
  return tab.opener;
}
int main() {
  Extension viewer{extension_misc::kPdfExtensionId}, unrelated{2};
  WebContents pdf, other, guest{&pdf}, foreign;
  TabStripModel strip{{&other, &pdf}};
  assert(Open(&strip, &viewer, &guest) == &pdf);
  assert(Open(&strip, &viewer, &pdf) == &pdf);
  assert(Open(&strip, &viewer, &guest, &other) == &other);
  assert(!Open(&strip, &viewer, &foreign));
  assert(!Open(&strip, &viewer, nullptr));
  assert(!Open(&strip, &unrelated, &guest));
  assert(!Open(&strip, nullptr, &guest));
}
"""
