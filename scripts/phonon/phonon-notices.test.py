import pathlib
import runpy
import subprocess
import unittest
from unittest.mock import call, patch

git = runpy.run_path(str(pathlib.Path(__file__).with_name("phonon-notices.py")))["git"]


class GitRetries(unittest.TestCase):
    @patch("time.sleep")
    @patch("subprocess.run")
    def test_fetch_and_lazy_blob_reads_recover(self, run, sleep):
        for operation in ("fetch", "show", "ls-tree"):
            with self.subTest(operation=operation):
                run.reset_mock()
                sleep.reset_mock()
                run.side_effect = [
                    subprocess.TimeoutExpired("git", 60),
                    subprocess.CompletedProcess("git", 128, stderr=b"network error"),
                    subprocess.CompletedProcess("git", 0, stdout=b"license"),
                ]
                self.assertEqual(git("repo", operation, "ref"), b"license")
                command = ["git", "-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=20", "-C", "repo", operation, "ref"]
                self.assertEqual(run.call_args_list, [call(command, capture_output=True, timeout=60)] * 3)
                self.assertEqual(sleep.call_args_list, [call(1), call(2)])

    @patch("time.sleep")
    @patch("subprocess.run")
    def test_failed_fetch_keeps_the_git_error(self, run, sleep):
        run.return_value = subprocess.CompletedProcess("git", 128, stderr=b"connection reset")
        with self.assertRaisesRegex(ValueError, "connection reset"):
            git("repo", "fetch", "origin")
        self.assertEqual(run.call_count, 4)
        self.assertEqual(sleep.call_count, 3)

    @patch("time.sleep")
    @patch("subprocess.run")
    def test_final_timeout_surfaces_after_three_retries(self, run, sleep):
        run.side_effect = subprocess.TimeoutExpired("git", 60)
        with self.assertRaises(subprocess.TimeoutExpired):
            git("repo", "show", "ref:LICENSE")
        self.assertEqual(run.call_count, 4)
        self.assertEqual(sleep.call_args_list, [call(1), call(2), call(4)])


if __name__ == "__main__":
    unittest.main()
