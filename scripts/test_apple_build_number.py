import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from apple_build_number import reserve


class AppleBuildNumbers(unittest.TestCase):
    def test_builds_advance_independently_and_respect_release_floor(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.assertEqual(reserve(root, "macos", 26), 26)
            self.assertEqual(reserve(root, "ios", 19), 19)
            self.assertEqual(reserve(root, "macos", 26), 27)
            self.assertEqual(reserve(root, "ios", 19), 20)
            self.assertEqual(reserve(root, "ios", 35), 35)
            self.assertEqual(reserve(root, "ios", 19), 36)

    def test_parallel_builds_never_share_a_number(self):
        with tempfile.TemporaryDirectory() as folder, ThreadPoolExecutor(4) as workers:
            numbers = workers.map(lambda _: reserve(Path(folder), "ios", 19), range(12))
            self.assertEqual(sorted(numbers), list(range(19, 31)))

    def test_invalid_counter_stops_the_build(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "ios").write_text("invalid")
            with self.assertRaises(ValueError):
                reserve(root, "ios", 19)


if __name__ == "__main__":
    unittest.main()
