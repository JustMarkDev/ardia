import unittest
from support import run_ok_program


class TabBindingsTests(unittest.TestCase):
    def test_taking_a_binding_erases_it_and_its_per_tab_state_before_it_is_destroyed(self):
        run_ok_program(self, 'tab_bindings_test.cc')


if __name__ == '__main__':
    unittest.main()
