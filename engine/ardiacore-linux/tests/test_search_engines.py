import re
import unittest

from support import compile_and_run, inline_body, ROOT, LINUX, DESKTOP


class SearchEnginePolicyTests(unittest.TestCase):
    def test_validation_templates_and_decisions(self):
        output = compile_and_run(self, 'search-engine-policy', [ROOT / 'tests/fixtures/search_engine_policy_scenarios.cc'])
        self.assertIn('search engine policy scenarios passed', output)

    def test_the_owned_engine_guid_is_a_lowercase_uuid(self):
        policy = (DESKTOP / 'ac_desktop_search_engine_policy.h').read_text()
        guid = re.search(r'kOwnedEngineGuid\[\] = "([^"]+)"', policy).group(1)
        self.assertRegex(guid, r'^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$')

    def test_the_shared_engine_op_hands_every_field_to_the_service(self):
        engine_ops = (DESKTOP / 'ac_desktop_engine_ops.cc').read_text()
        ops = engine_ops[engine_ops.index('std::optional<base::Value> DispatchDesktopEngineOp('):]
        self.assertIn('op == "setDefaultSearchEngine"', ops)
        self.assertIn('SetDesktopDefaultSearchEngine(', ops)
        for field in ('name', 'keyword', 'url'):
            self.assertIn(f'StringArg(args, "{field}")', ops)
        app = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.assertNotIn('setDefaultSearchEngine', app)
        host = (LINUX / 'ac_linux_host.cc').read_text()
        self.assertIn('for (const char* key : {"name", "keyword", "url"})', host)
        legacy = inline_body(host, 'if (method == "search.setEngineName")')
        self.assertLess(legacy.index('ValidateLegacyLengths('), legacy.index('ardia::desktop::SetDesktopDefaultSearchEngine('))
        self.assertNotIn('No installed search engine named', host)
        service = (DESKTOP / 'ac_desktop_search_engines.cc').read_text()
        self.assertNotIn('ValidateLegacyLengths', ops + service)
        for needle in ('is_default_search_managed()', 'IsExtensionControlledDefaultSearch()', 'RegisterOnLoadedCallback(',
                       'ShutdownStarted()', 'OnProfileAdded(', 'GetProfileByPath(path)'):
            self.assertIn(needle, service)
        build = (DESKTOP / 'BUILD.gn').read_text()
        for source in ('ac_desktop_search_engine_policy.h', 'ac_desktop_search_engines.cc', 'ac_desktop_search_engines.h'):
            self.assertIn(f'"{source}"', build)
        self.assertNotIn('ac_linux_search_engines', (LINUX / 'BUILD.gn').read_text())

if __name__ == '__main__':
    unittest.main()
