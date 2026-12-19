"""Read-only performance regression summary. Python 3.9+, no dependencies.

Usage: py -3 scripts/nexus-perf-check.py baseline.log [candidate.log]
         py -3 scripts/nexus-perf-check.py --evidence baseline.log candidate.log
         py -3 scripts/nexus-perf-check.py --self-test
Window samples are unweighted; percentile summaries are not pooled frame
percentiles. The draw threshold is a workload proxy, not a scene identifier.
Compare the same route, graphics settings and warm-cache state.
Modern pacing batches cover a different interval from throughput samples.
They are presented separately; they cannot establish a workload-filtered p99.
Hitches below the draw threshold are shown separately, not assumed to be
menus or loading screens. Nested timing phases are not additive.
Present ingress measures disjoint intervals ending at host-present entry.
Time before the title calls present is not evidence of CPU or GPU idleness.
Legacy logs and overlapping present calls do not have ingress measurements.
The legacy aggregate drop metric is retained; individual counters are also
reported so the producer-specific meaning can be checked separately.
"""
import argparse
import hashlib
import io
import json
import math
import re
import statistics
import unittest
from datetime import datetime
from pathlib import Path

WINDOW = re.compile(r"([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) ms preparing:.*?\), (\d+) draws/frame; dropped per frame: (\d+) without a host pipeline \((\d+) being made\), (\d+) indirect executions")
PACING = re.compile(r"times between presents over (\d+) frames: shortest [\d.]+ ms, median ([\d.]+), 95th percentile ([\d.]+), 99th ([\d.]+), longest ([\d.]+);")
TOTAL = re.compile(r"\btotal interval (\d+) us\b")
BUILD = re.compile(r"VODKA-BUILD-ID:([0-9a-zA-Z._-]{1,128});")
NUMBER = re.compile(r"\b(\w+)=([\d.]+)(?=\s|$)")
PHASES = (
    "dt_ms", "prep_ms", "before_steps_ms", "steps_ms", "upload_ms",
    "texture_send_ms", "copy_send_ms", "card_before_ms", "close_lists_ms",
    "thin_wait_ms", "thin_external_ms", "heapfeed_ms", "gpu_wait_ms", "pso_wait_ms",
    "copies_ms", "copyback_ms", "present_ms", "present_path_ms",
    "presenter_lock_ms", "swap_resize_ms", "dlss_nr_ms", "dlssfg_ms", "heap_pass_ms",
    "pre_prep_ms", "submit_lock_ms", "settle_ms", "reflex_ms", "frame_wait_ms",
)


INGRESS = ("before_title_ms", "title_setup_and_ahead_ms", "held_queues_ms", "before_host_ms")


def retain_measured_ingress(fields):
    """Keep only complete partitions inside the reported frame interval."""
    parts = [fields.get(k) for k in INGRESS]
    # Each segment and the total is rounded independently to 0.1 ms.
    # A partition ending at host entry cannot exceed the total interval.
    if any(v is None for v in parts) or sum(parts) > fields["dt_ms"] + 0.251:
        for k in INGRESS:
            fields.pop(k, None)


def median(values):
    return round(statistics.median(values), 3) if values else None


def numeric_fields(line):
    fields = {}
    for key, raw in NUMBER.findall(line):
        try:
            value = float(raw)
        except ValueError:
            continue
        if math.isfinite(value):
            fields[key] = value
    return fields


def utc_stamp(line):
    try:
        token = line.split(maxsplit=1)[0]
        return datetime.fromisoformat(token[:-1] + "+00:00") if token.endswith("Z") else None
    except (ValueError, IndexError):
        return None


def elapsed_s(start, end):
    if start is not None and end is not None and end >= start:
        return round((end - start).total_seconds(), 6)
    return None


def summarize(lines, min_draws=1000):
    windows, hitches, low_draw_hitches, pacing = [], [], [], []
    heap_passes, slow_work, checkpoints = [], [], {}
    slow_presents, relay_fences = [], []
    presents_by_frame, hitch_sessions = {}, {}
    build_at = queued_at = finished_at = None
    startup_kind = None
    builds = 0
    pending = None
    pacing_batches, invalid_batches = [], 0
    invariant_samples = 0
    invariant_violations = {}
    for line in lines:
        previous_pacing, pending = pending, None
        if "VODKA-BUILD-ID:" in line and BUILD.search(line):
            builds += 1
            build_at = utc_stamp(line)
        if "larp_gpu::pipeline::make:" in line:
            if "creations in earlier runs are queued" in line:
                queued_at = utc_stamp(line)
            elif "startup queue drained" in line or "NEXUS recorded pipeline preparation result" in line:
                startup_kind = "play" if "startup queue drained" in line else "prepare"
                finished_at = utc_stamp(line)
                checkpoints["drain"] = numeric_fields(line)
        if "larp_gpu::pipeline::blobs:" in line and "cache reuse" in line:
            marker = re.search(r'checkpoint="(startup|offline recorded|render phases|shutdown)"', line)
            if marker:
                checkpoints[marker[1]] = numeric_fields(line)
        if "larp_gpu::draw: NEXUS slow descriptor heap pass" in line:
            row = numeric_fields(line)
            cause = re.search(r'\btrigger="?([a-z_]+)', line)
            row.update(full_pass="full_pass=true" in line, trigger=cause[1] if cause else None)
            if "detailed=false" in line:
                for field in ("mirror_ms", "lookup_ms"):
                    row.pop(field, None)
                if "lookup_memo=true" not in line:
                    for field in ("lookup_hits", "lookup_asks"):
                        row.pop(field, None)
            heap_passes.append(row)
        if "NEXUS slow frame work" in line or "deferred lists: submission time on the calling thread" in line:
            row = numeric_fields(line)
            phase = re.search(r"\bphase=([A-Za-z]+)", line)
            if "frame" in row:
                slow_work.append(dict(row, phase=phase[1] if phase else "ThinSubmission"))
        if "larp_gpu::host: NEXUS slow DXGI Present returned" in line:
            row = numeric_fields(line)
            result = re.search(r"\bhresult=(-?\d{1,10})(?=\s|$)", line)
            fence = re.search(r"\bgraphics_completed=Some\((\d{1,20})\)", line)
            if "ms" in row and "frame" in row and row["frame"].is_integer():
                row["hresult"] = int(result[1]) if result else None
                row["graphics_completed"] = int(fence[1]) if fence else None
                slow_presents.append(row)
                presents_by_frame.setdefault((builds, row["frame"]), []).append(row)
        if "larp_gpu::host: NEXUS relay fence snapshot after slow wait" in line:
            row = numeric_fields(line)
            fence = re.search(r"\bcompleted=Some\((\d{1,20})\)", line)
            if {"ms", "queue", "target"} <= row.keys():
                row["completed"] = int(fence[1]) if fence else None
                # Relay events are asynchronous and have no frame token.
                # Keep them separate instead of matching on nearby timestamps.
                relay_fences.append(row)
        if "larp_gpu::host:" in line:
            p = PACING.search(line)
            if p:
                try:
                    values = tuple(map(float, p.groups()))
                except ValueError:
                    values = ()
                valid = (values and all(math.isfinite(v) for v in values)
                         and values[0] >= 2 and 0 <= values[1] <= values[2] <= values[3] <= values[4])
                total = TOTAL.search(line)
                if total or "total interval" in line:
                    # The runtime emits these over ~5 seconds. The adjacent
                    # draw/FPS report covers ~1 second, not these same frames.
                    count = int(p[1]) if len(p[1]) <= 10 else 0
                    duration = int(total[1]) if total and len(total[1]) <= 20 else 0
                    if valid and count and duration:
                        pacing_batches.append((count, duration, values[3], values[4]))
                    else:
                        invalid_batches += 1
                elif valid:
                    pending = (line.split()[0], values)
            m = WINDOW.search(line)
            if m:
                try:
                    fps, ms, prep, draws, dropped, making, indirect = map(float, m.groups())
                except ValueError:
                    continue
                if not all(math.isfinite(v) for v in (fps, ms, prep, draws, dropped, making, indirect)):
                    continue
                if draws >= min_draws:
                    windows.append((fps, ms, prep, draws, dropped, making, indirect))
                    # Pair only adjacent records within the same second. This
                    # intentionally leaves ambiguous and cross-second records unpaired.
                    if previous_pacing and previous_pacing[0][:19] == line.split()[0][:19]:
                        pacing.append(previous_pacing[1])
                pending = None
            if "hitch: frame interval exceeded threshold" in line:
                fields = numeric_fields(line)
                draws = fields.get("draws")
                if "dt_ms" in fields and draws is not None and draws.is_integer():
                    retain_measured_ingress(fields)
                    bucket = hitches if draws >= min_draws else low_draw_hitches
                    bucket.append(fields)
                    hitch_sessions[id(fields)] = builds
        if "larp_gpu::host::sendprep:" in line:
            fields = numeric_fields(line.replace(";", " "))
            observed = {k: v for k, v in fields.items() if k in ("order_violations", "sent_with_unsent_dependency") and v >= 0 and v.is_integer()}
            invariant_samples += bool(observed)
            for key, value in observed.items():
                invariant_violations[key] = invariant_violations.get(key, 0) + int(value)
    count = sum(b[0] for b in pacing_batches)
    duration_us = sum(b[1] for b in pacing_batches)
    all_hitches = hitches + low_draw_hitches
    worst = sorted(hitches, key=lambda h: h["dt_ms"], reverse=True)[:5]
    for hitch in worst:
        frame = hitch.get("frame")
        if frame is None:
            continue
        # Coincidence is not causation. Preserve separate observations, never
        # add work on overlapping threads or infer a phase from a missing log.
        related = [r for r in slow_work if r.get("start_frame", r["frame"]) <= frame <= r["frame"]]
        if related:
            hitch["overlapping_work"] = related[:16]
        passes = [r for r in heap_passes if r.get("frame") == frame]
        if passes:
            hitch["slow_heap_passes"] = passes
        returns = presents_by_frame.get((hitch_sessions[id(hitch)], frame))
        if returns:
            hitch["present_returns"] = returns[:8]
    return {
        "startup": {
            "kind": startup_kind,
            "build_to_drain_s": elapsed_s(build_at, finished_at),
            "queue_to_drain_s": elapsed_s(queued_at, finished_at),
            "checkpoints": checkpoints,
        } if builds <= 1 else None,
        "all_hitches": {
            "count": len(all_hitches),
            "max_ms": max((h["dt_ms"] for h in all_hitches), default=None),
            "pso_wait_reported": sum("pso_wait_ms" in h for h in all_hitches),
            "positive_pso_wait": sum(h.get("pso_wait_ms", 0) > 0 for h in all_hitches),
        },
        "logged_slow_heap_passes": len(heap_passes),
        "slow_dxgi_present_returns": {
            "logged_count": len(slow_presents),
            "longest": sorted(slow_presents, key=lambda row: row["ms"], reverse=True)[:5],
        },
        "slow_relay_fence_waits": {
            "logged_count": len(relay_fences),
            "longest": sorted(relay_fences, key=lambda row: row["ms"], reverse=True)[:5],
        },
        "present_pacing_unfiltered": {
            "batches": len(pacing_batches),
            "invalid_batches": invalid_batches,
            "samples": count,
            "mean_present_rate_hz": round(count * 1_000_000 / duration_us, 3) if duration_us else None,
            "median_of_batch_p99_ms": median([b[2] for b in pacing_batches]),
            "worst_batch_p99_ms": max((b[2] for b in pacing_batches), default=None),
            "worst_present_interval_ms": max((b[3] for b in pacing_batches), default=None),
            # The log rounds p99 to 0.1 ms. A rounded value too close
            # to the threshold cannot prove that the true value met it.
            "batches_with_p99_within_30_fps_budget": sum(b[2] + 0.05 <= 1000 / 30 for b in pacing_batches),
            "batches_with_p99_within_60_fps_budget": sum(b[2] + 0.05 <= 1000 / 60 for b in pacing_batches),
        },
        "min_draws_per_frame": min_draws,
        "windows": len(windows),
        "median_window_fps": median([w[0] for w in windows]),
        "median_window_preparation_ms": median([w[2] for w in windows]),
        "windows_at_least_30_fps": sum(w[0] >= 30 for w in windows),
        "windows_at_least_60_fps": sum(w[0] >= 60 for w in windows),
        "windows_with_reported_drops": sum(w[4] > 0 or w[6] > 0 for w in windows),
        "windows_with_missing_host_pipeline": sum(w[4] > 0 for w in windows),
        "windows_with_reported_indirect_executions": sum(w[6] > 0 for w in windows),
        "paired_pacing_windows": len(pacing),
        "unpaired_pacing_windows": len(windows) - len(pacing),
        "windows_with_p95_at_most_33_333_ms": sum(p[2] <= 1000 / 30 for p in pacing),
        "windows_with_p95_at_most_16_667_ms": sum(p[2] <= 1000 / 60 for p in pacing),
        "median_of_window_p95_ms": median([p[2] for p in pacing]),
        "max_paired_window_frame_ms": max((p[4] for p in pacing), default=None),
        "recorded_hitches": len(hitches),
        "below_draw_threshold_hitches": {
            "count": len(low_draw_hitches),
            "worst": sorted(low_draw_hitches, key=lambda h: h["dt_ms"], reverse=True)[:5],
        },
        "hitch_phase_medians_ms": {k: median([h[k] for h in hitches if k in h]) for k in PHASES},
        "present_ingress": {
            "measured_hitches": sum(INGRESS[0] in h for h in hitches),
            "unmeasured_hitches": sum(INGRESS[0] not in h for h in hitches),
            "below_draw_threshold_measured_hitches": sum(INGRESS[0] in h for h in low_draw_hitches),
            "median_ms": {k: median([h[k] for h in hitches if k in h]) for k in INGRESS},
            "max_ms": {k: max((h[k] for h in hitches if k in h), default=None) for k in INGRESS},
        },
        "worst_hitches": worst,
        "sendprep_invariant_records": invariant_samples,
        "reported_sendprep_invariant_violations": invariant_violations,
    }


def summarize_evidence(stream, min_draws):
    """Hash original bytes while parsing; record only build IDs and size."""
    digest = hashlib.sha256()
    build_ids = set()
    size = 0

    def decoded_lines():
        nonlocal size
        for raw in stream:
            digest.update(raw)
            size += len(raw)
            line = raw.decode("utf-8", errors="replace")
            build_ids.update(BUILD.findall(line))
            yield line

    summary = summarize(decoded_lines(), min_draws)
    return {**summary, "evidence": {"sha256": digest.hexdigest(), "bytes": size, "build_ids": sorted(build_ids)}}


class RegressionTests(unittest.TestCase):
    def test_warm_start_timestamps_and_worker_counters(self):
        log = [
            "2026-12-18T23:59:57Z vodka: VODKA-BUILD-ID:a1;",
            "2026-12-18T23:59:58.250Z larp_gpu::pipeline::make: creations in earlier runs are queued",
            'larp_gpu::pipeline::blobs: startup cache reuse checkpoint="startup" loaded_with_blob=90 made_without=0 blob_read_worker_us=8500000',
            "2026-12-19T00:00:01Z larp_gpu::pipeline::make: startup queue drained skipped_with_blob=20",
        ]
        result = summarize(log)["startup"]
        self.assertEqual(result["build_to_drain_s"], 4)
        self.assertEqual(result["queue_to_drain_s"], 2.75)
        self.assertEqual(result["checkpoints"]["startup"]["made_without"], 0)
        self.assertEqual(result["checkpoints"]["drain"]["skipped_with_blob"], 20)
        self.assertIsNone(summarize(log[:-1])["startup"]["queue_to_drain_s"])
        self.assertIsNone(summarize(log + log)["startup"])

    def test_present_returns_pair_only_with_the_same_session_and_frame(self):
        token = "vodka: VODKA-BUILD-ID:test;"
        present = ("larp_gpu::host: NEXUS slow DXGI Present returned "
                   "frame=42 hresult=-2005270523 graphics_completed=Some(198) ms=3200")
        hitch = "larp_gpu::host: hitch: frame interval exceeded threshold frame=42 draws=6000 dt_ms="
        relay = "larp_gpu::host: NEXUS relay fence snapshot after slow wait queue=2 target=203 completed=None ms=1332"
        report = summarize([token, present, relay, hitch + "3233", token, hitch + "3600"], 5000)
        older, newer = report["worst_hitches"][1], report["worst_hitches"][0]
        self.assertNotIn("present_returns", newer)
        self.assertEqual(older["present_returns"][0]["graphics_completed"], 198)
        self.assertEqual(older["present_returns"][0]["hresult"], -2005270523)
        self.assertNotIn("relay", older)
        self.assertIsNone(report["slow_relay_fence_waits"]["longest"][0]["completed"])
        self.assertEqual(summarize([hitch + "1300"])["slow_dxgi_present_returns"]["logged_count"], 0)

    def test_heap_memo_counters_survive_disabled_per_slot_timers(self):
        p = "larp_gpu::draw: NEXUS slow descriptor heap pass frame=42 full_pass=true "
        h = "larp_gpu::host: hitch: frame interval exceeded threshold frame=42 draws=6000 dt_ms=100"
        log = p + "detailed=false lookup_memo=true lookup_asks=80 lookup_hits=60 mirror_ms=0 lookup_ms=0"
        row = summarize([log, h])["worst_hitches"][0]["slow_heap_passes"][0]
        self.assertEqual(row["lookup_hits"], 60)
        self.assertEqual(row["lookup_asks"], 80)
        self.assertNotIn("mirror_ms", row)
        self.assertNotIn("lookup_ms", row)
        legacy = summarize([log.replace(" lookup_memo=true", ""), h])["worst_hitches"][0]["slow_heap_passes"][0]
        self.assertNotIn("lookup_hits", legacy)

    def test_hitch_observations_keep_overlap_and_unknowns(self):
        result = summarize([
            "larp_gpu::draw: NEXUS slow descriptor heap pass frame=42 full_pass=true resolve_ms=547.7",
            "NEXUS slow frame work phase=Subrender start_frame=41 frame=43 elapsed_us=300000",
            "NEXUS slow frame work phase=StorageLanding start_frame=44 frame=44 elapsed_us=200000",
            "larp_gpu::host: hitch: frame interval exceeded threshold frame=42 draws=5515 dt_ms=1189.4 thin_wait_ms=934.6 pso_wait_ms=0",
            "larp_gpu::host: hitch: frame interval exceeded threshold frame=43 draws=2 dt_ms=250",
        ], 5000)
        worst = result["worst_hitches"][0]
        self.assertEqual(worst["dt_ms"], 1189.4)
        self.assertEqual([r["phase"] for r in worst["overlapping_work"]], ["Subrender"])
        self.assertIsNone(worst["slow_heap_passes"][0]["trigger"])
        self.assertEqual(result["all_hitches"]["pso_wait_reported"], 1)
        self.assertEqual(result["all_hitches"]["count"], 2)

    def test_workload_filter_and_pacing(self):
        prefix = "2026-12-18T12:00:00.000Z INFO larp_gpu::host: "
        timing = "times between presents over 20 frames: shortest 10 ms, median 30, 95th percentile 40, 99th 50, longest 60;"
        window = "30.0 fps, 33.3 ms/frame (12.0 ms preparing: copies 1.0 ms 1.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), {} draws/frame; dropped per frame: 0 without a host pipeline (0 being made), 0 indirect executions"
        result = summarize([prefix + timing, prefix + window.format(1), prefix + timing, prefix + window.format(5000)])
        self.assertEqual(result["windows"], 1)
        self.assertEqual(result["median_window_fps"], 30)
        self.assertEqual(result["median_of_window_p95_ms"], 40)
        self.assertEqual(result["windows_with_p95_at_most_33_333_ms"], 0)
        self.assertEqual(result["unpaired_pacing_windows"], 0)

    def test_modern_pacing_uses_measured_time_and_never_inherits_draw_filter(self):
        p = "2026-12-18T12:00:00Z INFO larp_gpu::host: "
        result = summarize([
            p + "times between presents over 60 frames: shortest 10 ms, median 15, 95th percentile 16, 99th 16.6, longest 25; total interval 1000000 us",
            p + "59 fps, 17 ms/frame (12 ms preparing: copies), 5000 draws/frame; dropped per frame: 0 without a host pipeline (0 being made), 0 indirect executions",
            p + "times between presents over 20 frames: shortest 15 ms, median 24, 95th percentile 26, 99th 33.4, longest 140; total interval 1000000 us",
        ])
        stats = result["present_pacing_unfiltered"]
        self.assertEqual(result["paired_pacing_windows"], 0)
        self.assertEqual(stats["samples"], 80)
        self.assertEqual(stats["mean_present_rate_hz"], 40)
        self.assertEqual(stats["batches_with_p99_within_60_fps_budget"], 1)
        self.assertEqual(stats["worst_batch_p99_ms"], 33.4)
        self.assertEqual(stats["worst_present_interval_ms"], 140)

    def test_inverted_pacing_quantiles_fail_closed(self):
        p = "2026-12-18T12:00:00Z INFO larp_gpu::host: "
        result = summarize([
            p + "times between presents over 20 frames: shortest 10 ms, median 16, 95th percentile 20, 99th 18, longest 30; total interval 1000000 us",
            p + "times between presents over 20 frames: shortest 10 ms, median 16, 95th percentile 18, 99th 20, longest 30; total interval 0 us",
        ])
        stats = result["present_pacing_unfiltered"]
        self.assertEqual(stats["invalid_batches"], 2)
        self.assertEqual(stats["samples"], 0)
        self.assertIsNone(stats["mean_present_rate_hz"])

    def test_stale_pacing_is_not_reused(self):
        prefix = "2026-12-18T12:00:00.000Z INFO larp_gpu::host: "
        timing = "times between presents over 20 frames: shortest 10 ms, median 30, 95th percentile 40, 99th 50, longest 60;"
        window = "30.0 fps, 33.3 ms/frame (12.0 ms preparing: copies 1.0 ms), 5000 draws/frame; dropped per frame: 0 without a host pipeline (0 being made), 0 indirect executions"
        result = summarize([prefix + timing, prefix + "unrelated record", prefix + window])
        self.assertEqual(result["windows"], 1)
        self.assertEqual(result["paired_pacing_windows"], 0)
        self.assertEqual(result["unpaired_pacing_windows"], 1)
        self.assertIsNone(result["median_of_window_p95_ms"])

    def test_invalid_values_do_not_crash(self):
        prefix = "2026-12-18T12:00:00Z WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        result = summarize([prefix + "dt_ms=1.2.3 draws=7275", prefix + "dt_ms=70.0 draws=1000 prep_ms=1..2"])
        self.assertEqual(result["recorded_hitches"], 1)
        self.assertIsNone(result["hitch_phase_medians_ms"]["prep_ms"])

    def test_missing_and_empty(self):
        result = summarize([])
        self.assertIsNone(result["median_window_fps"])
        self.assertIsNone(result["hitch_phase_medians_ms"]["thin_wait_ms"])
        self.assertEqual(result["reported_sendprep_invariant_violations"], {})
        self.assertEqual(result["sendprep_invariant_records"], 0)

    def test_ingress_preserves_each_stage_and_legacy_rows(self):
        prefix = "2026-12-19T00:03:21Z WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        result = summarize([
            prefix + "frame=12 dt_ms=1361.6 before_title_ms=1290.2 title_setup_and_ahead_ms=0.0 held_queues_ms=67.4 before_host_ms=3.0 prep_ms=20.3 draws=9593",
            prefix + "dt_ms=1200 draws=4017 prep_ms=18.4",
            prefix + "frame=15 dt_ms=900 before_title_ms=50 title_setup_and_ahead_ms=20 held_queues_ms=800 before_host_ms=10 draws=20",
        ])
        self.assertEqual(result["recorded_hitches"], 2)
        ingress = result["present_ingress"]
        self.assertEqual(ingress["measured_hitches"], 1)
        self.assertEqual(ingress["unmeasured_hitches"], 1)
        self.assertEqual(ingress["below_draw_threshold_measured_hitches"], 1)
        self.assertEqual(ingress["median_ms"]["before_title_ms"], 1290.2)
        self.assertEqual(ingress["max_ms"]["held_queues_ms"], 67.4)
        self.assertEqual(ingress["median_ms"]["title_setup_and_ahead_ms"], 0.0)
        self.assertNotIn("before_title_ms", result["worst_hitches"][1])
        self.assertEqual(result["worst_hitches"][0]["frame"], 12)
        self.assertEqual(result["below_draw_threshold_hitches"]["worst"][0]["held_queues_ms"], 800)

    def test_ingress_ignores_overlapping_truncated_or_impossible_samples(self):
        prefix = "WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        result = summarize([
            prefix + "frame=5 dt_ms=99 before_title_ms=- title_setup_and_ahead_ms=- held_queues_ms=- before_host_ms=- draws=4000",
            prefix + "frame=6 dt_ms=100 before_title_ms=82 held_queues_ms=1 before_host_ms=2 draws=1001",
            prefix + "frame=7 dt_ms=150 before_title_ms=99 title_setup_and_ahead_ms=50 held_queues_ms=100 before_host_ms=1 draws=2000",
            prefix + "frame=8 dt_ms=90.0 before_title_ms=26.7 title_setup_and_ahead_ms=26.7 held_queues_ms=26.7 before_host_ms=10.0 draws=3000",
        ])
        self.assertEqual(result["recorded_hitches"], 4)
        self.assertEqual(result["present_ingress"]["measured_hitches"], 1)
        self.assertEqual(result["present_ingress"]["unmeasured_hitches"], 3)
        self.assertEqual(result["present_ingress"]["max_ms"]["held_queues_ms"], 26.7)
        self.assertNotIn("held_queues_ms", result["worst_hitches"][0])

    def test_hitches_preserve_peaks(self):
        prefix = "2026-12-18T12:00:00Z WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        result = summarize([prefix + "dt_ms=1119.2 thin_wait_ms=776.9 draws=7275", prefix + "dt_ms=70.0 draws=1000", prefix + "dt_ms=2000 draws=2"])
        self.assertEqual(result["recorded_hitches"], 2)
        self.assertEqual(result["worst_hitches"][0]["dt_ms"], 1119.2)
        self.assertEqual(result["hitch_phase_medians_ms"]["thin_wait_ms"], 776.9)

    def test_low_draw_hitches_are_separate_and_missing_draws_are_not_zero(self):
        p = "WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        result = summarize([
            p + "dt_ms=2000 draws=0", p + "dt_ms=160 draws=1000",
            p + "dt_ms=15000", p + "dt_ms=4000 draws=1.5",
        ])
        self.assertEqual(result["recorded_hitches"], 1)
        self.assertEqual(result["worst_hitches"][0]["dt_ms"], 160)
        self.assertEqual(result["below_draw_threshold_hitches"], {
            "count": 1, "worst": [{"dt_ms": 2000, "draws": 0}],
        })

    def test_present_path_phases_are_not_blended_with_dxgi_or_legacy(self):
        p = "WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        old = p + "dt_ms=140 draws=3000 present_ms=1"
        new = (p + "dt_ms=1100 draws=3000 present_ms=3 present_path_ms=900 "
               "presenter_lock_ms=4 swap_resize_ms=20 dlss_nr_ms=812")
        self.assertIsNone(summarize([old])["hitch_phase_medians_ms"]["present_path_ms"])
        phases = summarize([new, old])["hitch_phase_medians_ms"]
        self.assertEqual([phases[k] for k in ("present_ms", "present_path_ms",
                         "presenter_lock_ms", "swap_resize_ms", "dlss_nr_ms")],
                         [2, 900, 4, 20, 812])

    def test_heap_pass_is_independent_of_heapfeed_and_legacy_logs(self):
        p = "WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        old = p + "dt_ms=140 draws=3000 heapfeed_ms=1"
        new = p + "dt_ms=1100 draws=3000 heapfeed_ms=3 heap_pass_ms=900"
        self.assertIsNone(summarize([old])["hitch_phase_medians_ms"]["heap_pass_ms"])
        phases = summarize([old, new])["hitch_phase_medians_ms"]
        self.assertEqual(phases["heap_pass_ms"], 900)
        self.assertEqual(phases["heapfeed_ms"], 2)

    def test_external_thin_wait_is_separate_from_submission_wait(self):
        p = "WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        old = p + "dt_ms=80 draws=3000 thin_wait_ms=10"
        new = p + "dt_ms=90 draws=3000 thin_wait_ms=20 thin_external_ms=55"
        self.assertIsNone(summarize([old])["hitch_phase_medians_ms"]["thin_external_ms"])
        phases = summarize([old, new])["hitch_phase_medians_ms"]
        self.assertEqual(phases["thin_wait_ms"], 15)
        self.assertEqual(phases["thin_external_ms"], 55)

    def test_upload_breakdown_keeps_legacy_samples_without_inventing_zeros(self):
        prefix = "WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        legacy = "dt_ms=71 draws=2000 upload_ms=8"
        modern = (
            "dt_ms=81 draws=3000 upload_ms=20 texture_send_ms=3 "
            "copy_send_ms=10 card_before_ms=5 close_lists_ms=2"
        )
        phases = summarize([prefix + legacy, prefix + modern])["hitch_phase_medians_ms"]
        self.assertEqual(phases["upload_ms"], 14)
        self.assertEqual(
            [phases[k] for k in ("texture_send_ms", "copy_send_ms", "card_before_ms", "close_lists_ms")],
            [3, 10, 5, 2],
        )
        self.assertIsNone(summarize([prefix + legacy])["hitch_phase_medians_ms"]["copy_send_ms"])

    def test_evidence_hashes_raw_bytes_and_records_distinct_builds(self):
        raw = b'VODKA-BUILD-ID:abc-123;\r\nVODKA-BUILD-ID:abc-123;\nVODKA-BUILD-ID:def; \xff'
        result = summarize_evidence(io.BytesIO(raw), 1000)
        self.assertEqual(result["evidence"], {
            "sha256": hashlib.sha256(raw).hexdigest(),
            "bytes": len(raw),
            "build_ids": ["abc-123", "def"],
        })
        self.assertEqual(result["windows"], 0)

    def test_invariants(self):
        prefix = "INFO larp_gpu::host::sendprep: must be zero: "
        result = summarize([prefix + "order_violations=0 sent_with_unsent_dependency=1", prefix + "order_violations=2 sent_with_unsent_dependency=0"])
        self.assertEqual(result["reported_sendprep_invariant_violations"], {"order_violations": 2, "sent_with_unsent_dependency": 1})
        self.assertEqual(result["sendprep_invariant_records"], 2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="*")
    parser.add_argument("--min-draws", type=int, default=1000)
    parser.add_argument("--evidence", action="store_true", help="include source SHA-256, size and runtime build IDs")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return 0 if unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(RegressionTests)).wasSuccessful() else 1
    if not args.logs or args.min_draws < 1:
        parser.error("provide at least one log and a positive --min-draws")
    for name in args.logs:
        if args.evidence:
            with open(name, "rb") as stream:
                result = {"log": Path(name).name, **summarize_evidence(stream, args.min_draws)}
        else:
            with open(name, encoding="utf-8", errors="replace") as stream:
                result = {"log": name, **summarize(stream, args.min_draws)}
        print(json.dumps(result, indent=2, allow_nan=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
