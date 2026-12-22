"""Machine-consumed routing test vectors cover the exact pinned source inventory."""
import json
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]


class RoutingInventory(unittest.TestCase):
    def test_vectors_cover_every_registered_phase_and_flow_exactly(self):
        manifest = json.loads(
            (ROOT / "provenance/stock-configuration-21.1.248.json").read_text()
        )
        expected = [
            (row["phase"], row["id"], row["flow"] or "BIDIRECTIONAL")
            for row in manifest["server_channels"]
        ]
        actual = [
            tuple(line.split("\t"))
            for line in (ROOT / "fixtures/routing.tsv").read_text().splitlines()
        ]
        self.assertEqual(actual, expected)
        self.assertEqual(len(set(actual)), len(actual))


if __name__ == "__main__":
    unittest.main()
