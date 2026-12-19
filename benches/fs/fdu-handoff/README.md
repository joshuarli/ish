# fdu deletion experiments carried forward

The [native APFS handoff](../../../docs/fdu-apfs-handoff.md) records the
guarded and fast-mode comparisons. [Draft #95](https://github.com/joshuarli/ish/pull/95)
contains bookkeeping and stock measurements; [draft #96](https://github.com/joshuarli/ish/pull/96)
contains the same-parent recovery receipt. Their product source is present
once in this continuation branch. The two patches in this directory are
**not applied to its production code**.

## Raw Linux evidence

All measurements are native x86-64 Linux 6.18.64/ext4, GNU-host optimized
Rust nightly 2026-11-09, and GNU coreutils rm 9.7. No APFS or musl result
is implied.

| File | Arms, scope | Result |
| --- | --- | --- |
| [Stock and bookkeeping](../results-fdu-linux.jsonl) | 36 full PTY/native trials, stock/only bookkeeping/rm | 6.05 s and 6.65 s stock on flat and wide; bookkeeping alone did not close the gap. |
| [Grouped vs rm](../results-fdu-grouped-linux.jsonl) | 24 full PTY/native trials, grouped/rm | Paired medians 3.73×/18.61× slower than rm, zero failures. |
| [Bounded sibling prototype](linux-followon-pty.jsonl) | 36 full PTY/native trials, grouped/larger+parallel/rm | Paired medians 2.92×/4.10× slower, zero failures; wide prototype CPU rose to 261 ms versus 127 ms grouped and 34 ms rm. |
| [Phase floor](linux-followon-phases.jsonl) | 18 direct guarded API/native controls | One 4,096-member receipt still spent 66.36 ms grouped capture+verify+unlink versus the entire direct rm control at 40.99 ms. |
| [Capture shard sweep](linux-shard-sweep.jsonl) | 49 direct guarded API/native controls, fresh 4,096-file tree per arm | Best safe guarded process wall/CPU 91.95/73.91 ms vs 33.58/33.44 ms rm. Paired 3.04× wall/2.32× CPU; no guarded arm beat native rm in a matched round. |

Flat PTY means 4,096 16-byte files below one file-bearing directory;
wide means 64 siblings with 64 files per sibling. File setup is
outside timing. The PTY runs time actual confirmation and scan;
the diagnostic phase and shard probes time the retirement API and
are not full-browser comparisons. All phase/call counts are ordinary
successful boundary observations/source-derived ordering, not syscall
traces. The host did not permit ptrace. Restarts test process interruption,
not power loss. Native APFS is still unqualified.

## Reconstruct the experiments without enabling them

`guarded-next.patch` SHA-256
`e0e6abb4574b0204fac1b71432056fa49184e37f5161b3a51916cf898756046b`.
It explores larger byte-bounded receipts, earlier per-member cancellation,
grouped empty sibling directories, and one bounded parallel fan-out.
It is relative to **grouped-only** `924b6302276e83594e5a94c730b6e2cf1b1e4d70`,
not to the integrated continuation tree. Its optimized GNU-host binary
SHA-256 was `9b6cc49f4b652d0dbae2c30ca564c0ea6f6e293fc19bee5e55b148de644673b2`.
It passed 42 focused and 22 PTY/snapshot tests.

`capture-shard-pilot.patch` SHA-256
`98cd5bcba2962df6f83a266a7cc6072ca0c11066d469ddfd51063e683aa1b1cb`.
Apply **after** the previous patch, in an isolated worktree only.
It exposes an example-only pilot API; no production fdu caller uses it.
The optimized GNU-host example SHA-256 was
`888f82c7537a5e32def6a70e26dd908ac6b27639c797175d83959c2f5e3bcb00`.
Two-shard cancellation and subprocess-kill recovery passed; 14 recovery
checks passed (4 helper/platform fixtures ignored).

```sh
set -eu
evidence="$PWD/benches/fs/fdu-handoff"
mkdir -p .work/fdu-apfs
git worktree add --detach .work/fdu-apfs/prototype 924b6302276e83594e5a94c730b6e2cf1b1e4d70
cd .work/fdu-apfs/prototype
git apply --check "$evidence/guarded-next.patch"
git apply "$evidence/guarded-next.patch"
cargo test --offline --locked -p fdu-posix -p fdu-delete -- --test-threads=2
cargo test --offline --locked --release -p ish --test fdu_pty --test fdu_snapshots
# Optional isolated lab only; never install this prototype as the user shell.
git apply --check "$evidence/capture-shard-pilot.patch"
git apply "$evidence/capture-shard-pilot.patch"
cargo test --offline --locked -p fdu-posix --test recovery -- --test-threads=2
cargo build --offline --locked --release -p fdu-posix --example shard_pilot
```

The shard example requires an isolated, freshly generated directory
containing exactly the 4,096 regular files `fixture-0000` through
`fixture-4095`. It deletes only that synthetic content. Its modes were
`0` (same unsharded 4,096-member group), `1` and `1s` (one private shard),
and `2s`, `4s`, `8s` (worker count). Suffix `s` omits a repeated source sync
only after the capture source barrier is complete and no restore remains
uncertain. The lab was run on Linux; do not infer native Apple behavior
from it or weaken the admitted destructive operation on a shared volume.

Do not repeat costly shard or durability-only tuning without a new
native reason. The bench and recovery data are here to preserve the
negative findings, not imply the hard speed gate has been met.
