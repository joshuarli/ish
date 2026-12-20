# Continue fdu deletion qualification on native Apple Silicon

Fast deletion is the default in the browser on macOS and Linux ext4. The
[owner decision](rfc/ISH-32-capture-and-retire.md#decision) accepts
checked unlink on idle trees. A replacement after the last check can
be deleted. Use `--guarded-delete` for the journaled protocol.
The owner promoted it on 2026-12-19 on the busy-host evidence below,
waiving the quiet-host repeat as a merge condition.

## Reproduce the fast default

Use the APFS setup and ignored PTY harness below. For the new comparison
substitute `d0dfa7444e1c7c2ab71fa0282f5437d2a2b5638b` as the stock
commit and check out `551adb5d841dcf2cab482914b6d4097b8ad4ac7d` as
the candidate. Both run the unmodified `fdu --interactive browser`
command. Run one smoke followed by two six-round sweeps, saving the
logs separately. Each sweep includes all six arm orders per shape.
Pair by sweep, shape, and round before dividing the times.

The release binaries used the same Mac, SDK, Rust toolchain and storage
as the original comparison. They had separate build outputs, warm caches
and freshly written fixtures. SHA-256 digests follow.

| Arm | Binary SHA-256 |
| --- | --- |
| Previous guarded default | `bb89c77b91d1f265d7eec4995cbeab9c0fe593c7a32347219cb5e2290b32330b` |
| Fast default | `65b3426bff8bb8a9aa5c020339622f402fdbea9aa265ca27d5862322f4855754` |

The [exploratory sweeps](../benches/fs/fdu-handoff/apfs-experiments.csv)
explain the design. Each row below identifies a separate run. Their
times are excluded from the final comparison.

| Run | Base | Candidate |
| --- | --- | --- |
| direct | Previous guarded default | Checked direct removal with session setup and per-entry sync |
| locked | direct | Root lock and recovery without creating an empty journal |
| batch | locked | Sync the parent once per file batch |
| wake | batch | Wait on worker events between terminal polls |
| siblings | wake | Split sibling directories into two groups at the selected root |
| opt | Previous guarded default | Add two-way full file batch splitting and exercise the initial opt-in UI |

Separate instrumentation on eight files showed 2.75 ms inside the
worker and 169 ms through the displayed summary. The browser had been
waiting for input before checking completion. Waking on deletion events
also benefits guarded sessions. These small fixtures diagnose the wait
and do not qualify filesystem throughput.

## Fast default result, 2026-12-19

Fast deletion met the paired wall-time target on both shapes in both
sweeps. All 72 arms passed. The host was busy with a VM and other work,
so the paired ratios are the evidence. Absolute latency is not
qualified.

| Shape | Previous guarded | Fast default | Native rm |
| --- | ---: | ---: | ---: |
| Flat, median wall | 1,143 ms | 265 ms | 425 ms |
| Wide, median wall | 2,049 ms | 300 ms | 358 ms |
| Flat, median CPU | 625 ms | 300 ms | 250 ms |
| Wide, median CPU | 735 ms | 415 ms | 250 ms |

Ratios below are fast default over native rm, paired within each round,
with the median followed by the range.

| Shape | Sweep 1 wall | Sweep 2 wall | Combined wall | Combined CPU | Rounds faster than rm |
| --- | ---: | ---: | ---: | ---: | ---: |
| Flat | 0.59× (0.46–1.17×) | 0.68× (0.59–0.91×) | 0.62× (0.46–1.17×) | 1.21× (1.00–1.43×) | 11 of 12 |
| Wide | 0.76× (0.31–2.03×) | 0.78× (0.73–1.07×) | 0.78× (0.31–2.03×) | 1.67× (1.33–1.77×) | 10 of 12 |

The wall-time win uses two workers and costs more CPU than rm. CPU is
for the whole browser session, including its scan. It is about half the
previous guarded default on both shapes.

The [raw samples](../benches/fs/fdu-handoff/apfs-fast.csv) include an
`interrupted` run of 15 flat arms. The session driving it ended before the
sweep finished, so it was rerun in full as `sweep2`. The partial run is
excluded from the tables.

## Lean fast deletion, 2026-12-19

Fast deletion now has its own walker. It matched or beat the previous fast
engine on wall time in five of six cases and used less CPU in all six. It beat
native rm on wall time in every case. The wall targets of 0.50× flat and 0.60×
wide were missed on the synthetic trees. Only the Cargo target met the CPU
target of 1.00×; the 100,000-entry flat tree came close at 1.01×. The evidence points to an APFS
limit, so tuning stopped here.

Ratios to native rm are paired within each round, then reduced to a median.
CPU covers the deletion phase only, without the scan or terminal.

| Tree | Entries | Rounds | Lean wall | Lean CPU | Previous wall | Previous CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Flat | 4,096 | 8 | 0.75× | 1.21× | 0.79× | 1.25× |
| Wide | 4,096 | 8 | 0.67× | 1.22× | 0.75× | 1.47× |
| Flat | 100,000 | 4 | 0.56× | 1.01× | 0.62× | 1.07× |
| Wide | 100,000 | 4 | 0.68× | 1.30× | 0.64× | 1.70× |
| Deep | 50,000 | 8 | 0.58× | 1.10× | 0.63× | 1.16× |
| Mixed | 100,000 | 4 | 0.66× | 1.24× | 0.68× | 1.52× |
| Cargo target copy | 5,314 | 6 | 0.56× | 0.99× | — | — |
| Wide | 1,000,000 | 2 | 0.69× | 1.27× | — | — |

The host was busy (load 8–11 on 10 cores), so use the ratios and not the
absolute times. The [raw samples](../benches/fs/fdu-handoff/apfs-lean.csv) name
each run. The last few 4,096-entry and deep rounds of `sizes` overlapped
another benchmark. The previous engine ran from a build with experiment
switches, which adds a few percent of user CPU.

| Experiment | Result | Decision |
| --- | --- | --- |
| Skip parent `fsync` | No consistent change: 0.65× against 0.63× mixed, 0.65× against 0.62× wide, 0.57× against 0.62× flat | Rejected. Durability before reporting stays, so the contract is unchanged |
| Unsorted arena order | About 10% slower than inode order | Rejected |
| One worker | 0.87–0.95× CPU, 0.75–0.88× wall | Rejected on wall time |
| Three or four workers | At 30,000 entries, 0.58–0.60× wall against 0.57–0.65× for two, with CPU up to 1.92× | Rejected. Deep trees alone gained, 0.50× against 0.61× |
| Split grain of 256, 1,024 or a share of the tree | No difference | Fixed at 512 entries |
| Keep eight ancestor descriptors | No difference from one | Rejected |
| Skip the check before unlink | Saved 2–8% CPU in a diagnostic build | Rejected. The check is required |

**Remaining bottleneck.** About 98% of deletion CPU is kernel time. The walker
issues one `fstatat` and one `unlinkat` per entry, plus opens and syncs per
directory. A second worker adds roughly 20–30% CPU through contention in the
kernel, and more workers mostly add contention. Buffers and bookkeeping in user
space cannot close the gap.

Reproduce a case from the repository root on an APFS volume:

```sh
cargo run --release -p fdu-delete --example fast_bench -- wide 100000 4 rm fast
cargo run --release -p fdu-delete --example fast_bench -- "copy:$PWD/target" 1 6 rm fast
```

### Linux ext4

The same walker passed all `fdu-delete` tests on Linux ARM64 musl. In a Linux
VM on ext4 with 30,000 entries and six rounds, parent syncs decided the
result. Ratios are to GNU coreutils `rm -rf`. The host was a VM on the same
busy Mac, so treat this as a direction, not a qualification.

| Tree | Wall | Wall without `fsync` | CPU | CPU without `fsync` |
| --- | ---: | ---: | ---: | ---: |
| Flat | 1.66× | 0.73× | 1.37× | 1.43× |
| Wide | 1.61× | 0.54× | 1.08× | 1.08× |
| Mixed | 2.03× | 0.51× | 1.02× | 1.02× |
| Deep | 18.46× | 0.58× | 2.08× | 1.14× |

Fast deletion on Linux is only worthwhile with non-durable unlink, the
guarantee `rm` gives. The owner accepted that on 2026-12-19, so the fast
engine skips parent syncs on Linux. The
[raw samples](../benches/fs/fdu-handoff/linux-lean.csv) also cover one and four
workers.

#### Native host

A native ext4 host confirmed the ratios on 2026-12-19: a 16-core Ryzen 9 9950X
with NVMe storage, kernel 7.3.9, at ish `ea84f3e`. All `fdu-delete` tests
passed there. The programs ran in the pinned musl container against a directory
on the host's ext4 root. The host was busy (load 20 to 34 on 32 threads), so
read the paired ratios, not the times. Each cell is the median ratio to GNU
coreutils 9.11 `rm -rf` over six rounds, or four at 200,000 entries.

| Tree | Entries | Wall | CPU | Wall range | Wall, 4 workers | CPU, 4 workers | Wall with `fsync` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Flat | 30,000 | 0.58× | 1.13× | 0.54–0.96× | 0.45× | 1.72× | 1.44× |
| Wide | 30,000 | 0.47× | 0.99× | 0.37–0.50× | 0.31× | 1.24× | 2.11× |
| Mixed | 30,000 | 0.48× | 1.04× | 0.26–0.65× | 0.30× | 1.25× | 3.09× |
| Deep | 30,000 | 0.60× | 1.18× | 0.44–0.87× | 0.35× | 1.26× | 52.28× |
| Wide | 200,000 | 0.47× | 1.02× | 0.30–0.52× | 0.32× | 1.14× | not run |

Fast deletion beat `rm` in every paired round. Unlike APFS, ext4 keeps scaling
past two workers, at a higher CPU cost; the engine still uses two on both
systems. The [raw samples](../benches/fs/fdu-handoff/linux-native.csv) also
cover one and eight workers. On this evidence the owner made fast deletion the
Linux browser default on ext4 on 2026-12-19. Other filesystems stay guarded
because none has been measured natively.

## Original guarded qualification

The original experiment combined the bookkeeping from #95 and guarded
same-parent journal from #96. The guarded goal remains
to **at least match native `/bin/rm -rf`** on both flat and wide APFS
fixtures without weakening confirmed identity, recovery, cancellation or
exclusion behavior. Linux did not pass this gate. Do not call this done
based on the improvement over old fdu.

## Guarded Apple Silicon result, 2026-12-19

The integrated build beat stock and lost to native rm in every round on
both shapes. Keep the experiment unpromoted. The host was busy (load
13.89 on 10 cores with a VM and runner active), so the [36 samples](../benches/fs/fdu-handoff/apfs-paired.csv)
show paired behavior under load. Quiet-host latency qualification remains open.

Each row reports six medians in ms, one per column. Wall starts at
confirmation for fdu and process launch for rm. Full CPU covers the
entire fdu session or rm invocation, rounded by `time -p`.

| Shape | Arm | Wall | Scan inclusive | Scan | Worker | Apply | Full CPU |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Flat | Stock | 5656.22 | 5699.33 | 8.06 | 5655.67 | 0.200 | 1590 |
| Flat | Integrated | 2680.94 | 2731.40 | 8.76 | 2680.43 | 0.125 | 650 |
| Flat | rm | 860.30 | 860.30 | — | — | — | 250 |
| Wide | Stock | 2704.95 | 2726.43 | 6.00 | 2704.49 | 0.143 | 1485 |
| Wide | Integrated | 1663.70 | 1684.91 | 6.21 | 1663.27 | 0.080 | 650 |
| Wide | rm | 317.00 | 317.00 | — | — | — | 225 |

Divide integrated by rm within each round, then take the median and
range of those six ratios. Flat wall was 3.17× (2.26–5.99×) and CPU
2.60× (2.43–2.83×). Wide wall was 5.41× (4.42–6.76×) and CPU 2.95×
(2.75–3.00×). All six smoke arms and all 36 full arms passed.

The worker interval accounted for over 99.9% of confirmation time in
every integrated run. This interval includes the browser waiting to
observe completion. In a separate one-round run, `sample PID 1 1` on the
flat candidate during deletion found 316 of 613 `delete_files_batch`
samples in capture rename and 201 in unlink. Receipt publication took
80 samples, including 67 in `fcntl`. These are sampled stacks from one
interval. The next design needs to address per-file capture and unlink
while preserving the identity and recovery guarantees below.

Reproduce with the commands below at `b21abb8f2f7e` and the listed stock
commit. Both Mach-O arm64 builds used the pinned nightly and fresh
release targets. Fixtures were freshly written with warm filesystem
caches and no cache flush. The physical MacBookPro18,2 had an M1 Max,
64 GiB RAM, macOS 27.2.1 (26B131), Xcode 27.2 (27B52), and an internal
APFS SSD (disk3s1 Data, encrypted at rest, FileVault off, 994.7 GB,
32.1 GB free before builds, zero snapshots).

| Binary version | SHA-256 |
| --- | --- |
| `ish 0.0.0 (0053a2e58af8)` | `adbc1dec1bb7d835f39fed49251b167bbdf36c0a0c51903ecb618f1c57ba0e2c` |
| `ish 0.0.0 (b21abb8f2f7e)` | `9d59d0bbbb2511a0c4323a8b706d4b648004a559e50aff29641008d408caaa14` |

## Select the original guarded inputs

| Input | Immutable selector |
| --- | --- |
| Stock control, fork point at handoff | `0053a2e58af8e45f60fc05fa7d0bcdbc6be875e8` |
| Bundled journal alone (#96 measured Linux source) | `924b6302276e83594e5a94c730b6e2cf1b1e4d70` |
| Grouped journal + bookkeeping (#95), code-only integrated selector | `4a309486c8ccd5a2ad49f991ca2fde5b24950d35` |
| Original Linux stock baseline for historical evidence only | `3de340ba6205bb54d73df0e7f054777c314335a9` |

Check `git status --porcelain` before building. Keep master and the two
old draft branches untouched. Do not use a released third binary as the
stock control, and do not compare different Rust profiles. The Linux
campaign did not benchmark the combined selector as a binary. The bundled
journal/recovery and bookkeeping were verified separately on Linux;
verify the integrated arm on the new host. The macOS privileged ownership
acceptance already recorded in [filesystem testing](filesystem-testing.md)
qualified transfer/ownership behavior; it did **not** test this branch's
fdu APFS performance.

## Set up Apple Silicon APFS

1. Use a physical Apple Silicon Mac on its local APFS volume. Put the
   checkout and its ignored `.work/tmp` fixtures on the APFS volume under
   test. Avoid a VM, network mount, cloud-synced directory and RAM disk.
   Run ordinary tests without sudo. Record `sw_vers`, `uname -m`,
   `xcodebuild -version`, physical Mac/SoC and memory, and APFS/SSD data:
   volume device, APFS role and encryption, capacity/free space, snapshot
   count and cache state. Use `diskutil info .` (from the checkout, or use
   its mount point from `df -P .`) to confirm APFS. Do not publish
   hostnames, serial numbers, account names, or device UUIDs.
2. Follow [development](development.md) and the repository CI:
   Apple Silicon Xcode 27, `rust-toolchain.toml` nightly 2026-11-09
   with `rust-src` and `clippy`, and the exact Cargo.lock and configured
   registry. CI pins `laputa-systems/buildlib/setup@v0.15.0` with
   `.github/tools.lock.json` for `kache` and the native cache reuse path.
   If reusing that cache use the same verified lock; it is unnecessary
   for the benchmark. For formal/full checks, managed Python when needed
   is also pinned in the same lock. Do not install optional tools,
   substitute Homebrew, update the lock, or use the Linux Docker build as
   an APFS proxy. Rustup and Xcode must already be the verified local
   toolchain inputs. Do not run an install or login-shell target.
3. Check `rustup show active-toolchain`, `rustc -Vv` and
   `xcrun --find clang`. Use separate target dirs for stock, candidate,
   and any prototype: concurrent Cargo commands must not share a target.
   Warm or hydrate packages with `cargo fetch --locked` in each
   authorized worktree before the measurement. Build both with the
   same offline locked release profile. Check exact binary provenance
   via `--version`, `file` and `shasum -a 256`. Record whether caches
   were warm; do not time the compilation or switch caches mid-run.

From the continuation branch worktree on the native APFS volume:

```sh
set -eu
stock_commit=0053a2e58af8e45f60fc05fa7d0bcdbc6be875e8
mkdir -p .work/tmp .work/fdu-apfs
export TMPDIR="$PWD/.work/tmp"
git worktree add --detach .work/fdu-apfs/stock "$stock_commit"
(cd .work/fdu-apfs/stock && cargo fetch --locked && cargo build --offline --locked --release -p ish)
cargo fetch --locked
cargo build --offline --locked --release -p ish
stock="$PWD/.work/fdu-apfs/stock/target/release/ish"
candidate="$PWD/target/release/ish"
"$stock" --version
"$candidate" --version
file "$stock" "$candidate"
shasum -a 256 "$stock" "$candidate"
cargo test --offline --locked -p fdu-core -p fdu-delete -p fdu-posix -- --test-threads=2
cargo test --offline --locked --release -p ish --test fdu_pty --test fdu_snapshots
```

## Run the actual matched browser comparison

Use the checked-in [ignored Rust harness](../tests/fdu_apfs_bench.rs).
It launches the actual ish executable in a PTY, waits for the complete
indexed selection, marks the only root row, opens confirmation and
times Enter through the displayed deletion summary. `FDU_PROFILE=1`
reports scan, delete worker and index application separately. No real
data is passed to either deletion command. The native arm runs
`/bin/rm -rf` on the same fresh disposable tree shape and times process
start through exit. Native rm removes the selected root too; both
arms must leave the browser root and a separate untouched sentinel.

The two fixture shapes each contain 4,096 files of 16 bytes: flat has
one file-bearing directory beneath the selected directory (4,098
selected entries); wide has 64 siblings with 64 files apiece (4,161
entries). Each arm gets a new tree and repeats the six order permutations.
Use the eight-file smoke only to validate native terminal setup. Close
other heavy builds, indexing operations and workloads before timing.
Do not drop caches with sudo. Do not silently change exhaustion or
skip an arm. Use an adequate quiet window, not a storage speed claim
from the smallest run.

```sh
ISH_FDU_BASELINE="$stock" ISH_FDU_CANDIDATE="$candidate" \
  ISH_FDU_SMOKE=1 ISH_FDU_ROUNDS=1 \
  cargo test --offline --locked --release -p ish --test fdu_apfs_bench -- --ignored --nocapture
set -o pipefail
ISH_FDU_BASELINE="$stock" ISH_FDU_CANDIDATE="$candidate" ISH_FDU_ROUNDS=6 \
  cargo test --offline --locked --release -p ish --test fdu_apfs_bench -- --ignored --nocapture \
  | tee .work/fdu-apfs/apfs-paired.log
```

Analyze per-shape paired candidate/native ratios within each round.
Keep every sample, including stalls/failures, and report medians,
per-pair range, counts and whether the result repeats. Compare
confirmation-to-summary wall with native process start-to-complete
as the main latency gate; also report the fdu scan-inclusive wall,
length of the worker/application phases and whole-process user+system
CPU (native `/usr/bin/time -p`). Native rm process time includes all
enumeration it needs. CPU is for the complete session on the fdu side
and full native command on the rm side; it is not per-phase CPU, and
`time -p` rounds it. Include CPU impacts rather than declaring a wall
win that merely trades heat for speed. A passing latency result needs
paired median ≤1.0 on **both** shapes, no failed arms and clean
correctness; confirm a seeming tie with another counterbalanced run.
Leave the branch unpromoted if any gate is missing.

## What must remain correct for guarded deletion

- Ordinary cancellation before and during captured work: only completed
  entries are gone, pending names are restored without replacement, and
  statuses/counts remain true. Run the current recovery tests including
  process death around recorded boundaries. This is process-crash
  evidence, not device power-loss proof.
- Keep root/ancestry/mount and exclusion checks, no-follow observations,
  captured identity verification, and never delete unselected or
  stale-replacement objects. Verify the excluded subtree, links and
  hardlinks on native APFS; exercise only owned synthetic fixtures.
- Old v1/v2 readers and single-entry cp/mv/stage contracts must still pass.
  An older binary cannot recover a pending newer group: resolve it with
  the compatible reader before downgrading. Never add direct stat+unlink,
  rely on hiding the tree, treat ish’s cooperative root lock as host-wide
  exclusion, or silently relax sync/replay to get faster numbers.

## What Linux showed and what to do next

Raw measurements and patches: [handoff evidence](../benches/fs/fdu-handoff/README.md).
The earlier 6–7 s conservative Linux stock traffic dropped by large
multiples with one durable receipt per 256 files. Even then, quiet
ext4 grouped fdu was 3.73×/18.61× slower than rm for flat/wide. Larger
receipts, directory group commits and a single parallel sibling fan-out
improved that to 2.92×/4.10×, but wide CPU went up (127 → 261 ms;
rm 34 ms). The sharded positive control did not help: best safe flat
wall/CPU 91.95/73.91 ms versus rm 33.58/33.44 ms. More shards
increased CPU to 363 ms at eight workers. The measured flat
capture/verify/unlink interval alone was 66.36 ms versus 40.99 ms
for the complete native control; skipping unneeded syncs did not
provide a path to parity. Neither experiment is enabled by this branch.

1. Get the matched **stock vs integrated** APFS numbers first. If useful
   run the grouped-only selector to isolate the bookkeeping effect;
   keep the axes and quiet conditions the same.
2. Instrument or trace APFS capture, identity, unlink and barriers
   with a supported native profiler only if the worker still dominates.
   Attribute costs using existing boundaries if tracing is unavailable.
   Investigate only the measured bottleneck. Do not repeat the Linux
   flat sharding sweep unless native data gives a new reason.
3. Try the archived experiments separately only to explain a native
   observation, not as default code. See the evidence README for exact
   reproducible selectors, patch order and known Linux results.
   A different fast path needs a supported, reviewed atomic
   identity-conditioned remove or a verifiably exclusive mutation
   primitive, not a heuristic. If native APFS also misses parity with
   these guarantees, report the measured constraint rather than
   promoting numbers below the gate or changing the user contract.
