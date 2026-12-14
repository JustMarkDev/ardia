import pathlib
import re
import tempfile
import unittest

from support import VALUES, compile_and_run, method

ROOT = pathlib.Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
LINUX = ROOT / 'src/ardia/linux'
FIXTURES = ROOT / 'tests/fixtures'


class ExtensionHelperTests(unittest.TestCase):
    def test_requests_manifests_listing_changes_prompts_and_surface_books(self):
        with tempfile.TemporaryDirectory(prefix='ardia-extensions-') as directory:
            root = pathlib.Path(directory)
            (root / 'base').mkdir()
            (root / 'base/values.h').write_text(VALUES)
            output = compile_and_run(self, 'extensions', [LINUX / 'ac_linux_extensions.cc', FIXTURES / 'extensions_scenarios.cc'],
                                     extra_includes=[root])
        self.assertIn('extensions scenarios passed', output)
        native = re.findall(r'^capability (\S+)$', output, re.M)
        self.assertEqual(len(native), 5)


class ExtensionRouteTests(unittest.TestCase):
    def test_shared_registry_watch_covers_lists_and_external_changes(self):
        layer = REPO / 'engine/chromium/src/chrome/browser/ardia'
        listing = method((layer / 'ac_extensions.cc').read_text(), 'AC_PROFILE_CALL(ac_extensions_list)')
        self.assertIn('WatchExtensionActions(call.profile())', listing)
        self.assertLess(listing.index('WatchExtensionActions'), listing.index('.List('))
        source = (layer / 'ac_extension_actions.cc').read_text()
        callbacks = ['OnExtensionInstalled', 'OnExtensionLoaded', 'OnExtensionUnloaded',
                     'OnExtensionUninstalled', 'RegistryChanged', 'EmitRegistryChange']
        with tempfile.TemporaryDirectory(prefix='ardia-registry-') as directory:
            root = pathlib.Path(directory)
            (root / 'base').mkdir()
            (root / 'base/values.h').write_text(VALUES)
            methods = [method(source, 'void ' + name + '(') for name in callbacks]
            (root / 'callbacks.h').write_text('\n'.join(methods).replace(' override', ''))
            compile_and_run(self, 'registry', [FIXTURES / 'extension_registry.cc'], extra_includes=[root])

    def test_summary_exits_before_the_detailed_generator_and_never_enumerates_hosts(self):
        layer = REPO / 'engine/chromium/src/chrome/browser/ardia'
        listing = method((layer / 'ac_extensions.cc').read_text(), 'AC_PROFILE_CALL(ac_extensions_list)')
        self.assertRegex(listing, r'if \(call.Bool\("summary"\)\) \{\s*return ardia::ListExtensionSummary')
        self.assertLess(listing.index('ListExtensionSummary'), listing.index('.List('))
        source = (layer / 'ac_extension_summary.cc').read_text()
        self.assertIn('GenerateInstalledExtensionsSet()', source)
        for forbidden in ['ExtensionInfoGenerator', 'GetDistinctHosts', 'CreateExtensionsInfo', 'permissions_data']:
            self.assertNotIn(forbidden, source)
        for field in ['id', 'name', 'enabled', 'incognito', 'pinned', 'pinnedIndex', 'hasAction',
                      'actionTitle', 'actionIcon', 'icon', 'mayModify', 'optionsUrl', 'location',
                      'sidePanel', 'version', 'path']:
            self.assertRegex(source, rf'\.Set\(\s*"{field}"')

    def test_every_forwarded_management_call_has_an_engine_route(self):
        code = r'''
#include "ardia/linux/ac_linux_contract.h"
#include <cassert>
using namespace ardiacore::linux_contract;
int main() {
  for (auto name : {"extensions.list", "extensions.install", "extensions.installCrx", "extensions.setEnabled",
                    "extensions.uninstall", "extensions.reload", "extensions.configure", "extensions.watchActions",
                    "extensions.syncState", "extensions.syncApply", "extensions.loadHealth", "search.engines"}) assert(FindRoute(name));
  for (auto name : {"extensions.actionStates", "extensions.sidePanelUrl", "extensions.inspectUnpacked",
                    "extensions.chooseFolder", "extensions.resolveInstallPrompt"}) assert(!FindRoute(name));
  assert(EventName("extensions.action") == "extensions.action" && EventName("extensions.sync") == "extensions.sync");
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-extension-routes-') as directory:
            source = pathlib.Path(directory) / 'routes.cc'
            source.write_text(code)
            compile_and_run(self, 'extension-routes', [source])


if __name__ == '__main__':
    unittest.main()
