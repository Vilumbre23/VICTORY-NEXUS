# Profile-guided A/B on Windows

This checkout adds optional LLVM profile-guided optimization (PGO) to the
current NEXUS runtime. It does not enable PGO by default. Run everything
from the same clean worktree inside the NEXUS root, using a single
PowerShell and the pinned Rust toolchain. Close the game before each Prepare.

```powershell
rustup component add llvm-tools-preview
.\scripts\nexus-r4.ps1 -Action Prepare -FrameRate 60 -ProfileGuided Off
.\scripts\nexus-r4.ps1 -Action Play    -FrameRate 60 -ProfileGuided Off
```

Use a clean offline run, without VICE or extra mods. Keep Series S, 1080p
DLSS Quality, Frame Generation off, and the same save/route, warm cache and
settings for both measured runs. Record a baseline after warming the route.

```powershell
.\scripts\nexus-r4.ps1 -Action Prepare -FrameRate 60 -ProfileGuided Train
.\scripts\nexus-r4.ps1 -Action Play    -FrameRate 60 -ProfileGuided Train
```

Play approximately 10 minutes, including dense streets, driving and a
representative interior, and exit normally. This is a training session,
not a score. The instrumented executable writes an independent profile per
process; compiler and prep processes are excluded from the gameplay merge.

```powershell
.\scripts\nexus-r4.ps1 -Action Prepare -FrameRate 60 -ProfileGuided Optimize
.\scripts\nexus-r4.ps1 -Action Play    -FrameRate 60 -ProfileGuided Optimize
```

Repeat the baseline route. Pass the two measured logs to the read-only
comparator (do not pass the training run as a baseline):
```powershell
py -3 .\scripts\nexus-perf-check.py --evidence $baselineLog $optimizedLog
```

The modes use separate runtime and build folders; the normal save and
compatible caches are preserved. An optimized profile is tied to the exact
checkout and compiler. Do not copy profiles between revisions or PCs to
claim a comparable result. Record at least two passes per mode if possible;
compare median FPS, p99 frame time, and the count and length of long pauses.
