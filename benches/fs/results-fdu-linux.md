# fdu interactive deletion on x86-64 Linux ext4

## Scope

Baseline: ish `3de340ba6205bb54d73df0e7f054777c314335a9`. Candidate:
only the two bookkeeping-source changes in this PR; neither the quarantine
implementation nor the transfer engine changed. Both optimized binaries
used their unchanged Cargo.lock and configured registry, Rust nightly
2026-11-09 (`5b7b37aef`), and GNU host linking. This is **not** a static
musl release result or an APFS measurement.

- Host: x86-64 Intel Xeon Platinum 8573C, Linux 6.18.64, ext4 with 4 KiB
  blocks, processes pinned to four logical CPUs, GNU coreutils rm 9.7.
- Each trial generated a fresh, bounded scratch tree of 4,096 16-byte
  files before timing. Flat used one file-bearing directory, wide used
  64 siblings with 64 files each. The selected directory and its descendants
  were removed; the browser root was not a target.
- Ran all six orders of baseline fdu, candidate fdu, and native rm
  serially per shape. No cache drops, profiling trace, or known concurrent builds
  were used. These are warmed, recently created metadata workloads on one
  hosted filesystem, not raw-storage or worst-case results.
- Both fdu binaries ran the real `fdu --interactive browser` builtin in a
  120x28 PTY: wait until scan settled, mark the only root row, Tab, Ctrl+R,
  Enter, wait for deletion summary, then quit. `FDU_PROFILE=1` exposes
  scan, worker, and index-application wall times. Planning includes the
  confirmation render, not time waiting for a human. The confirmation
  measurement is Enter to displayed summary. Each rm run used
  `/bin/rm -rf -- selected` on a distinct, equivalent fixture and includes
  process startup; it does not provide fdu's correctness or recovery semantics.
- Confirm-window CPU is Linux process user plus system time from
  `/proc/PID/stat`, coarse to 10 ms. Whole fdu session CPU from `wait4`
  also includes scan, planning, and terminal work, so do not equate it
  with delete-only CPU. Native rm CPU is for the complete rm process.
  Fixture creation and verification were outside all timed windows.
  After each arm the selected directory was absent and its root remained.

## Results

Medians in milliseconds (6 measurements per arm; [raw records](results-fdu-linux.jsonl)).

| Shape | Arm | Scan | Plan + render | Delete worker | Apply index | Confirm/summary (rm: process wall) | Confirm CPU | Full process CPU |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| flat | base | 18.417 | 0.666 | 6046.208 | 0.444 | 6047.193 | 675.000 | 715.452 |
| flat | candidate | 16.125 | 0.571 | 5691.784 | 0.268 | 5692.467 | 585.000 | 629.472 |
| flat | rm | – | – | – | – | 36.483 | – | 36.214 |
| wide | base | 25.790 | 0.639 | 6652.513 | 0.360 | 6654.195 | 775.000 | 811.981 |
| wide | candidate | 36.082 | 0.734 | 6928.238 | 0.301 | 6928.930 | 730.000 | 769.466 |
| wide | rm | – | – | – | – | 35.890 | – | 35.718 |

On flat ext4 the median of the six matched candidate/baseline ratios was
0.95 for confirmation wall time (5/6 faster), 0.83 for confirmation-window CPU,
and 0.57 for index application. On wide ext4 the corresponding ratios
were 0.98 (4/6 faster), 0.99, and 0.86. Wide confirmation ratios ranged from
0.91 to 1.15, and the unpaired median was slower: no reliable wide
end-to-end win. The settings and binaries were unchanged between arms.
Screen-profile timestamps put nearly all confirmation time in the worker;
index application is below a millisecond at the median on both trees.

The candidate still takes approximately 156× the native rm wall time on
flat and 193× on wide, comparing unpaired medians. Normal Linux quarantine
writes and syncs one intent inode per entry, then publishes each intent;
per-batch namespace sync does not remove this cost. This is a source
observation, not a measured syscall breakdown: the host disallowed
`ptrace`. These results justify prioritizing the journal design rather
than treating the bookkeeping improvement as a solution to deletion speed.

## Verification and next gate

44 focused fdu/core/quarantine checks passed (3 ignored); 13 actual PTY
tests and 8 fdu snapshot tests passed. The wider transfer unit suite had
110 pass, 3 ignored, and one host ACL fixture that returned EINVAL on the
candidate and on the unchanged baseline. No changes to the production
capture, mount, exclusion, stale-selection, no-overwrite restore,
cancellation, or transfer contracts were made. The new core regression
checks that malformed ancestor accounting is rejected before any index
state or totals change.

[ISH-96](../../TODO.md#ish-96--p1--reduce-interactive-deletion-journal-write-amplification)
owns the remaining work: prototype a bounded grouped journal with
equivalent safety and recovery invariants, and measure independent
APFS baselines on Apple Silicon. Include deep/hardlink/exclusion fixtures,
ordinary cancellation latency, and process-interruption recovery before
promotion. Report native APFS, XFS and tmpfs separately; these ext4
numbers do not stand in for them.
