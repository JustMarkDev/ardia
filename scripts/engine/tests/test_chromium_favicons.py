import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[3]
LAYER = ROOT / "engine/chromium"


class ChromiumFavicons(unittest.TestCase):
    def test_both_layers_install_the_same_product_and_new_tab_icons(self):
        apply = LAYER / "apply.sh"
        spec = importlib.util.spec_from_file_location("series_win", ROOT / "scripts/windows/engine/series_win.py")
        windows = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(windows)
        paths = subprocess.check_output([apply, "--paths"], text=True).splitlines()
        for platform in ("mac-linux", "windows"):
            with self.subTest(platform=platform), tempfile.TemporaryDirectory() as directory:
                tree = Path(directory)
                for path in paths:
                    if platform == "mac-linux" and path.endswith("/favicon_ntp.png"):
                        continue
                    (tree / path).parent.mkdir(parents=True, exist_ok=True)
                    (tree / path).touch()
                if platform == "windows":
                    windows.chromium_layer(directory)
                else:
                    env = dict(os.environ, CHROMIUM_SRC=directory)
                    subprocess.run([apply], env=env, check=True)
                    subprocess.run([apply, "--check"], env=env, check=True)
                for density in (100, 200):
                    ntp = f"chrome/app/theme/default_{density}_percent/common/favicon_ntp.png"
                    product = f"components/resources/default_{density}_percent/chromium/favicon_product.png"
                    expected = (LAYER / "src" / ntp).read_bytes()
                    self.assertEqual((tree / ntp).read_bytes(), expected)
                    self.assertEqual((tree / product).read_bytes(), expected)
