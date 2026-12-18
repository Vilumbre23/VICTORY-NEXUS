"""Read-only performance regression summary. Python 3.9+, no dependencies.

Usage: py -3 scripts/nexus-perf-check.py baseline.log [candidate.log]
         py -3 scripts/nexus-perf-check.py --self-test
Window samples are unweighted; percentile summaries are not pooled frame
percentiles. The draw threshold is a workload proxy, not a scene identifier.
Compare the same route, graphics settings and warm-cache state.
"""
import argparse
import json
import re
import statistics
import unittest

WINDOW = re.compile(r"([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) ms preparing:.*?\), (\d+) draws/frame; dropped per frame: (\d+) without a host pipeline \((\d+) being made\), (\d+) indirect executions")
PACING = re.compile(r"times between presents over (\d+) frames: shortest [\d.]+ ms, median ([\d.]+), 95th percentile ([\d.]+), 99th ([\d.]+), longest ([\d.]+);")
NUMBER = re.compile(r"\b(\w+)=([\d.]+)(?=\s|$)")
PHASES = ("dt_ms", "prep_ms", "upload_ms", "thin_wait_ms", "heapfeed_ms", "gpu_wait_ms", "pso_wait_ms", "copies_ms", "copyback_ms", "present_ms")


def median(values):
    return round(statistics.median(values), 3) if values else None


def summarize(lines, min_draws=1000):
    windows, hitches, pacing = [], [], []
    pending = None
    invariant_violations = {}
    for line in lines:
        if "larp_gpu::host:" in line:
            p = PACING.search(line)
            if p:
                pending = (line.split()[0], tuple(map(float, p.groups())))
            m = WINDOW.search(line)
            if m:
                fps, ms, prep, draws, dropped, making, indirect = map(float, m.groups())
                if draws >= min_draws:
                    windows.append((fps, ms, prep, draws, dropped, making, indirect))
                    # The meter emits these records consecutively, with the same
                    # timestamp to the second. Never attach stale menu pacing.
                    if pending and pending[0][:19] == line.split()[0][:19]:
                        pacing.append(pending[1])
                pending = None
            if "hitch: frame interval exceeded threshold" in line:
                fields = {key: float(value) for key, value in NUMBER.findall(line)}
                if fields.get("draws", 0) >= min_draws and "dt_ms" in fields:
                    hitches.append(fields)
        if "larp_gpu::host::sendprep:" in line:
            for key, value in NUMBER.findall(line.replace(";", " ")):
                if key in ("order_violations", "sent_with_unsent_dependency"):
                    invariant_violations[key] = invariant_violations.get(key, 0) + int(float(value))
    return {
        "min_draws_per_frame": min_draws,
        "windows": len(windows),
        "median_window_fps": median([w[0] for w in windows]),
        "median_window_preparation_ms": median([w[2] for w in windows]),
        "windows_at_least_30_fps": sum(w[0] >= 30 for w in windows),
        "windows_at_least_60_fps": sum(w[0] >= 60 for w in windows),
        "windows_with_reported_drops": sum(w[4] > 0 or w[6] > 0 for w in windows),
        "paired_pacing_windows": len(pacing),
        "median_of_window_p95_ms": median([p[2] for p in pacing]),
        "max_paired_window_frame_ms": max((p[4] for p in pacing), default=None),
        "recorded_hitches": len(hitches),
        "hitch_phase_medians_ms": {k: median([h[k] for h in hitches if k in h]) for k in PHASES},
        "worst_hitches": sorted(hitches, key=lambda h: h["dt_ms"], reverse=True)[:5],
        "reported_sendprep_invariant_violations": invariant_violations,
    }


class RegressionTests(unittest.TestCase):
    def test_workload_filter_and_pacing(self):
        prefix = "2026-12-18T12:00:00.000Z INFO larp_gpu::host: "
        timing = "times between presents over 20 frames: shortest 10 ms, median 30, 95th percentile 40, 99th 50, longest 60;"
        window = "30.0 fps, 33.3 ms/frame (12.0 ms preparing: copies 1.0 ms 1.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), {} draws/frame; dropped per frame: 0 without a host pipeline (0 being made), 0 indirect executions"
        result = summarize([prefix + timing, prefix + window.format(1), prefix + timing, prefix + window.format(5000)])
        self.assertEqual(result["windows"], 1)
        self.assertEqual(result["median_window_fps"], 30)
        self.assertEqual(result["median_of_window_p95_ms"], 40)

    def test_missing_and_empty(self):
        result = summarize([])
        self.assertIsNone(result["median_window_fps"])
        self.assertIsNone(result["hitch_phase_medians_ms"]["thin_wait_ms"])
        self.assertEqual(result["reported_sendprep_invariant_violations"], {})

    def test_hitches_preserve_peaks(self):
        prefix = "2026-12-18T12:00:00Z WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        result = summarize([prefix + "dt_ms=1119.2 thin_wait_ms=776.9 draws=7275", prefix + "dt_ms=70.0 draws=1000", prefix + "dt_ms=2000 draws=2"])
        self.assertEqual(result["recorded_hitches"], 2)
        self.assertEqual(result["worst_hitches"][0]["dt_ms"], 1119.2)
        self.assertEqual(result["hitch_phase_medians_ms"]["thin_wait_ms"], 776.9)

    def test_invariants(self):
        prefix = "INFO larp_gpu::host::sendprep: must be zero: "
        result = summarize([prefix + "order_violations=0 sent_with_unsent_dependency=1", prefix + "order_violations=2 sent_with_unsent_dependency=0"])
        self.assertEqual(result["reported_sendprep_invariant_violations"], {"order_violations": 2, "sent_with_unsent_dependency": 1})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="*")
    parser.add_argument("--min-draws", type=int, default=1000)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return 0 if unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(RegressionTests)).wasSuccessful() else 1
    if not args.logs or args.min_draws < 1:
        parser.error("provide at least one log and a positive --min-draws")
    for name in args.logs:
        with open(name, encoding="utf-8", errors="replace") as stream:
            print(json.dumps({"log": name, **summarize(stream, args.min_draws)}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
