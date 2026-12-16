import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from support import ROOT, SOURCE, LINUX


class PageHolesTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix='ardia-page-holes-')
        cls.binary = Path(cls.directory.name) / 'page-holes'
        subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                        '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-I', str(SOURCE),
                        str(ROOT / 'tests/page_holes_test.cc'), '-o', str(cls.binary)],
                       check=True, text=True, timeout=120)

    @classmethod
    def tearDownClass(cls):
        cls.directory.cleanup()

    def run_case(self, name):
        result = subprocess.run([str(self.binary), name], text=True, timeout=10, capture_output=True,
                                env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_page_no_overlay_touches_keeps_no_shape(self):
        self.run_case('none')

    def test_a_menu_over_the_page_is_cut_out_of_it_exactly(self):
        self.run_case('square')

    def test_an_overlay_hanging_off_the_page_cuts_only_the_part_over_it(self):
        self.run_case('clipped')

    def test_a_rounded_panel_leaves_the_page_showing_only_outside_its_corners(self):
        self.run_case('rounded')

    def test_a_scrim_over_the_whole_page_hides_it(self):
        self.run_case('scrim')

    def test_hidpi_holes_round_inward_to_whole_dips(self):
        self.run_case('hidpi')

    def test_fractional_scales_never_leave_a_seam_outside_the_overlay(self):
        self.run_case('fractional')

    def test_huge_or_broken_numbers_are_clamped_or_skipped_without_undefined_casts(self):
        self.run_case('huge')

    def test_a_hole_reaching_the_page_edge_cuts_through_it_at_fractional_scales(self):
        self.run_case('edges')

    def test_rows_with_the_same_spans_share_one_rectangle(self):
        self.run_case('bands')

    def test_showing_a_page_applies_its_holes_whoever_placed_it(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        show = host[host.index('base::DictValue ShowTab('):host.index('base::DictValue CloseTab(')]
        applied = show.index('ApplyPageHoles(browser, hosted, args);')
        self.assertLess(show.index('if (has_frame && (!hosted.app_owned_placement || IsRunningOnWayland())) {'), applied)
        self.assertLess(applied, show.index('NoteTabShownByHost(contents, true);'))

    def test_holes_go_through_the_widget_shape_chromium_keeps_across_resizes(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        apply = host[host.index('void ApplyPageHoles('):host.index('void HidePage(')]
        self.assertIn('StringArg(args, "unit") == "px"', apply)
        self.assertIn('PageHoleCutsOf(args.FindList("holes"))', apply)
        self.assertIn('DeviceScaleForBrowser(browser)', apply)
        self.assertIn('views::Widget::GetWidgetForNativeWindow(window->GetNativeWindow())', apply)
        self.assertIn('widget->SetShape(std::move(rects));\n    hosted.shaped = true;', apply)
        self.assertIn('widget->SetShape(nullptr);\n      ClearX11WindowShape(X11WindowOf(browser));\n'
                      '      hosted.shaped = false;', apply)
        self.assertIn('if (!shape && !hosted.shaped) {\n      return;', apply)
        self.assertNotIn('shape().Rectangles', host)

    def test_closing_the_last_hole_resets_the_frameless_page_window_shape(self):
        x11_host = (LINUX / 'ac_linux_x11_host.cc').read_text()
        clear = x11_host[x11_host.index('void ClearX11WindowShape('):x11_host.index('void ReparentX11WindowToRoot(')]
        self.assertIn('.operation = x11::Shape::So::Set', clear)
        self.assertIn('.destination_kind = x11::Shape::Sk::Bounding', clear)
        self.assertIn('.source_bitmap = x11::Pixmap::None', clear)
        self.assertIn('connection->Flush();', clear)

    def test_the_header_is_built(self):
        build = (LINUX / 'BUILD.gn').read_text()
        linux = build[build.index('source_set("linux") {'):]
        self.assertIn('"ac_linux_page_holes.h"', linux)
        self.assertIn('"ac_linux_page_shortcuts.h"', linux)


if __name__ == '__main__':
    unittest.main()
