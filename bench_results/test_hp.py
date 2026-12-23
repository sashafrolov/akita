"""Exercise the cluster runner with tiny stand-ins for the two release binaries."""

import csv
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class HyperPlonkSweep(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.work = root / "bench_results"
        self.work.mkdir()
        shutil.copy(Path(__file__).with_name("hp.sh"), self.work)
        self.scratch = root / "scratch"
        self.scratch.mkdir()
        self.release = root / "target/release"
        (self.release / "examples").mkdir(parents=True)
        compare = self.release / "examples/compare"
        compare.write_text(
            """#!/usr/bin/env bash
set -eu
case $1 in
  setup) echo "$2" > "$3"; echo "$2" >> setups; exit ;;
  kzg) [[ $(cat "$3") == "$2" && $4 == adjacent ]] ;;
  akita) [[ $3 == adjacent ]] ;;
  *) exit 1 ;;
esac
echo "$1,$2,$RAYON_NUM_THREADS,22,7,8,9,10,adjacent"
"""
        )
        compare.chmod(0o755)
        self.env = dict(
            os.environ,
            HP_SCRATCH=str(self.scratch),
            OUT="hp",
            THREADS="8 16",
            LOG_ROWS="20 21",
            RUNS="2",
        )

    def invoke(self, *args):
        return subprocess.check_output(
            ["./hp.sh", *args], cwd=self.work, env=self.env, text=True
        )

    def rows(self, name):
        with (self.work / f"hp/{name}.csv").open() as stream:
            return list(csv.DictReader(stream))

    def test_in_memory_sweep_and_resume(self):
        progress = self.invoke("run")
        self.assertEqual(progress.count("KZG Hyperplonk"), 8)
        self.assertNotIn("Scribe", progress)
        self.assertEqual(self.invoke("run"), "")
        self.assertEqual((self.work / "setups").read_text().splitlines(), ["20", "21"])
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.invoke("collect")
        for prover in ("akita", "kzg"):
            rows = self.rows(prover)
            self.assertEqual(len(rows), 8)
            self.assertTrue(all(row["pcs"] == prover for row in rows))
            self.assertEqual({row["threads"] for row in rows}, {"8", "16"})
        self.assertFalse((self.work / "hp/scribe.csv").exists())

    def test_failed_setup_can_be_retried_without_repeating_akita(self):
        # Stop the setup process after it creates a partial SRS.
        compare = self.release / "examples/compare"
        source = compare.read_text()
        compare.write_text(source.replace(">> setups; exit", ">> setups; exit 1"))
        self.env.update(THREADS="8", LOG_ROWS="20", RUNS="1")
        with self.assertRaises(subprocess.CalledProcessError):
            self.invoke("run")
        self.assertFalse((self.work / "hp/t8-n20-r1.kzg").exists())
        self.assertEqual(list(self.scratch.iterdir()), [])
        compare.write_text(source)
        progress = self.invoke("run")
        self.assertNotIn("Akita", progress)
        self.assertIn("KZG Hyperplonk", progress)

    def test_streaming_is_explicit_and_uses_its_own_schema(self):
        scribe = self.release / "scribe-adjacent"
        scribe.write_text('#!/bin/sh\necho header\necho "adjacent,$1,22,1,2,3,4,5"\n')
        scribe.chmod(0o755)
        progress = self.invoke("run", "scribe")
        self.assertIn("Scribe (streaming)", progress)
        self.assertNotIn("KZG Hyperplonk", progress)
        self.assertFalse((self.work / "setups").exists())
        self.invoke("collect")
        self.assertEqual(self.rows("scribe")[0]["witness_us"], "3")
        self.assertFalse((self.work / "hp/kzg.csv").exists())
