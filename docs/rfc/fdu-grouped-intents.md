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
interactive deletion on the flat and wide fixtures. Re-run in isolation,
record confirmation-to-summary and scan-inclusive wall time and CPU, and
keep all failed runs visible. This draft is not ready to promote on
structural evidence. Physical Apple Silicon APFS is the primary native
performance target and remains unqualified.
