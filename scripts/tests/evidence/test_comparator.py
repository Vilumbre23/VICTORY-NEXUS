"""NEXUS integration: repeated recordings compare, reused evidence does not."""
from pathlib import Path
import tempfile
import unittest

import make_fixture as f


class Comparator(unittest.TestCase):
    def test_city_suite_requires_visual_review_and_rejects_self(self):
        with tempfile.TemporaryDirectory() as temp, f.synthetic():
            root = Path(temp)
            a = f.run(root / "A", 1, "A", track="vodka-gate")
            b = f.run(root / "B", 2, "B", track="vodka-gate")
            result = f.cmp.compare(a, b)
            self.assertEqual(result["verdict"], "REVIEW REQUIRED", result["checks"])
            self.assertEqual([row["route"] for row in result["payload"]["headlineDeltas"]],
                             ["jason-house", "vice-city-downtown-1", "fast-drive"])
            invalid = f.cmp.compare(a, a)
            self.assertEqual(invalid["verdict"], "INVALID")
            self.assertEqual(invalid["payload"]["headlineDeltas"], [])
            self.assertIn("SELF", {check["id"] for check in invalid["checks"]})


if __name__ == "__main__":
    unittest.main()
