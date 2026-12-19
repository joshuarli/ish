# Draft: guarded grouped fdu quarantine receipts

This prototype is fdu-only. The normal `fdu` file batch publishes one
immutable, bounded receipt for one checked parent and up to 256 already
indexed members. It neither changes the unsupported-filesystem fallback
nor weakens the shared capture-and-retire contract in [ISH-32](ISH-32-capture-and-retire.md).
`cp`/`mv`, staging, and directories on the single-entry retirement path
still write the original individual intents.

## Record and replay rules

- The group stores the recovery root, ancestor identities, and the original
  name, expected identity and kind of every member. Capture names are unique
  to the receipt and its slot. Both the writer and reader bound the record
  and reject repeated members.
- The receipt is written, synced, published without replacement, and its
  directory synced before any capture. The source parent is revalidated.
  Each moved object is verified after capture and only a verified capture
  may be unlinked.
- Cancellation restores each remaining capture without replacing any live
  name. A failed restore retains the receipt and capture, and removed
  entries are still reported removed if a subsequent sync fails.
- Recovery validates ownership, root, ancestry and captured identity.
  Restore present verified captures; never issue an unlink to finish a
  prior request. Sync both namespaces before discarding a receipt, and
  leave ambiguous or incomplete publication artifacts untouched.
- This versioned format is additive in the current session. The usual v1
  and v2 individual-intent readers are retained. An older binary cannot
  recover a pending group and must refuse the workspace. Recover or
  finish with the newer binary before downgrading an interrupted root.
  No persistent configuration is introduced.

## Linux proof and remaining gate

A real normal 256-file retirement was stopped at the pre-unlink boundary
in unchanged and grouped engines. The old capture workspace contained
256 receipts and 16,896 receipt bytes; the grouped workspace contained
one receipt and 8,235 bytes. Both held 256 captures, and normal
cancellation restored all 256 original payloads, preserved an unselected
sentinel, and left clean recovery state. These are observed record counts,
not traced syscall timings. The Linux writer's per-record sync follows
that count; capture, verification and namespace syncs still occur.

The grouped process-interruption fixtures exercise 12 boundaries, including
first capture, capture barriers, one completed unlink, and receipt
removal. They verify that replay restores remaining captures, leaves
completed deletions alone, and has no effect on unselected data. The
normal alias fixture checks an unselected hardlink/symlink target. This
demonstrates process-interruption behavior on the exercised ext4 host,
not storage-device power-loss behavior.

The speed gate is **no slower than native `rm -rf`** in matched actual
interactive deletion on the flat and wide fixtures. Physical Apple
Silicon APFS, the primary target, remains unqualified. This draft is
not ready to promote.

## Quiet Linux ext4 comparison

Pinned GNU-host nightly 2026-11-09, optimized binary SHA-256
`ac90780e8d13a2fbe02611e4fcadde2f6e3a0f7176906e1eb62cf1e3c1baaf98`,
four fixed logical CPUs, GNU rm 9.7, no concurrent build in the measured
slot. Actual interactive fdu confirmation-to-summary versus native rm
process start-to-complete, six AB/BA pairs per shape over equivalent
fresh trees. The fdu scan-inclusive time starts at builtin submission
and includes planning and layout. rm already includes the enumeration
it needs. Process CPU is user plus system, confirm CPU from
`/proc/PID/stat` rounded to 10 ms. All 24 runs completed with zero
failures and the scan root retained.

| Shape | Grouped confirm wall | rm wall | Paired grouped/rm | Grouped scan-inclusive | Grouped confirm CPU | Grouped full CPU | rm CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Flat, 4098 entries | 173.8 ms | 44.2 ms | 3.73× | 203.0 ms | 80 ms | 115.1 ms | 43.6 ms |
| Wide, 4161 entries | 652.4 ms | 35.2 ms | 18.61× | 693.6 ms | 115 ms | 150.3 ms | 33.5 ms |

The required floor did **not** pass. Individual pair ratios were
3.29–5.08× on flat and 11.64–33.18× on wide. Delete worker medians were
172.8 ms and 650.8 ms; index application medians were 0.59 ms and
0.37 ms. For context, the earlier identical-shape stock benchmark
measured approximately 6.05 s and 6.65 s, but it was a separate run,
not an interleaved arm of this comparison. See the
[24 measured samples](../../benches/fs/results-fdu-grouped-linux.jsonl).

The next candidates are larger byte-bounded same-parent receipts with
cancellation at member boundaries, and batching/parallelizing verified
postorder sibling retirement. For the wide shape, per-parent namespace
barriers and individual directory retirement remain; retaining the
time in the worker calls for native phase measurement, not changes to
the browser. Even with fewer barriers, POSIX has no atomic
compare-identity-and-unlink primitive. A quarantine of an entire
subtree does not itself exclude mutations through open directory
descriptors, so this draft does not substitute stat+unlink or relax
confirmed identity.
