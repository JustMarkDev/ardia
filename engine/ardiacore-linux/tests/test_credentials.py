import re
import tempfile
import unittest

from support import compile_and_run, ROOT, LINUX

SECRETS = ['correct horse', 'battery', '4111 1111', '4111111111111111']


class CredentialHelperTests(unittest.TestCase):
    def test_plans_payloads_availability_errors_and_export_cleanup(self):
        with tempfile.TemporaryDirectory(prefix='ardia-credentials-') as directory:
            output = compile_and_run(self, 'credentials', [
                LINUX / 'ac_linux_credentials.cc', ROOT / 'tests/fixtures/credentials_scenarios.cc',
            ], args=[directory])
        self.assertIn('credentials scenarios passed', output)
        for secret in SECRETS:
            self.assertNotIn(secret, output)
        native = re.findall(r'^capability (\S+)$', output, re.M)
        self.assertEqual(len(native), 9)


if __name__ == '__main__':
    unittest.main()
