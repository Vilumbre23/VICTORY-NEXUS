## Hot-path regression guard

Tag any change touching `crates/larp-gpu/src/draw.rs`, `host.rs`, `barriers.rs`, `list/`, `list/thin.rs`, `rt.rs`, `descriptor/`, or `pager.rs` as a hot-path branch:

- **Dedicated speed-only review:** Assign one independent reviewer with this exact sole job: "For every barrier, copy, lock, allocation, map or flush this diff adds or reroutes: name the loop it sits in (per frame, list, pass, draw or miss), estimate how many times it fires per frame in a city scene, and say whether it splits a render pass or forces a GPU sync. If you cannot bound it to O(1) per frame or list, flag it as a blocker until it is measured. Do not review correctness."
- **Isolation and re-smoke:** Every hot-path branch or review-driven polish edit touching hot files gets its own commit (never bundle hot-file tweaks into a multi-file chore commit) and resets the measurement. Run a 2-minute `city-cpu-night` smoke check against `scripts/virage/baseline.v1.json` before the next hot-path merge.
- **Two-tier abort gate (smoke and PGO training):**
  - **Hard stop (abort immediately):** >15% FPS drop, doubled hitches or `thin_wait_ms`, or inline `card_copies` above `scripts/virage/baseline.v1.json` caps vs the standing baseline (smoke) or same-commit non-PGO smoke (PGO training).
  - **Investigate (5-15% FPS drop):** Rerun once to rule out noise, then bisect before continuing or training PGO.
