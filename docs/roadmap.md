# Roadmap

This is the single plan for this repository's current and future work. When campaigns exist, they are sections below and their items interleave in **Sequence**.

## Sequence

1. [ISH-97: lean fast deletion](#campaign-lean-fast-deletion-approved-2026-12-19): complete. Its merge to master starts the [XSH filesystem engine campaign](https://github.com/laputa-systems/xsh/blob/master/docs/roadmap.md#campaign-shared-filesystem-engine-approved-2026-12-19). Fast deletion is the browser default on macOS and Linux ext4.
2. [ISH-96: fdu deletion](../TODO.md#ish-96--p1--reduce-interactive-deletion-journal-write-amplification): the fast macOS default beat native rm on paired wall time in two busy-host [Apple Silicon sweeps](fdu-apfs-handoff.md#fast-default-result-2026-12-19) but used more CPU. The owner promoted it on that evidence on 2026-12-19. Guarded capture, still the default on Linux filesystems other than ext4, remains slower than native rm. Guarded throughput is deprioritized: keep its guarantees and spend no further effort on parity.

The [ISH-32 exception](rfc/ISH-32-capture-and-retire.md#decision) applies only to the browser on macOS and Linux ext4. Do not extend it without another owner decision.

## Campaign: lean fast deletion (approved 2026-12-19)

**Goal.** Make fast `fdu` deletion substantially faster and more CPU-efficient than native `/bin/rm -rf`. The fast macOS default is settled. Guarded deletion and `cp`/`mv` retirement keep their semantics.

**Result, 2026-12-19.** Fast deletion has its own walker. It beats native rm on wall time on every measured APFS tree: 0.56× on a Cargo target, 0.56× flat and 0.68× wide at 100,000 entries. The targets of 0.50× flat, 0.60× wide and 1.00× deletion-phase CPU were met only in part. About 98% of the CPU is kernel unlink work and extra workers mostly add contention, so the campaign stopped at that limit. [Measurements and rejected experiments](fdu-apfs-handoff.md#lean-fast-deletion-2026-12-19) are recorded.

- Parent `fsync` stays on macOS. Removing it showed no consistent gain on APFS, so the contract did not change.
- **Linux.** On ext4 the same walker takes 1.6–18× as long as rm with parent syncs and 0.51–0.73× without them. The owner accepted non-durable unlink for fast deletion on Linux on 2026-12-19, and the engine no longer syncs there. A native ext4 host confirmed it: 0.47–0.60× the wall time of rm at 0.99–1.18× its CPU. The owner then made fast deletion the Linux browser default on ext4. Other filesystems stay guarded until a native measurement supports them.

**Direction after this campaign.** The owner prefers one filesystem engine in XSH, with `xshi` as the eventual successor to ish. ish is the donor and behavior reference until `xshi` qualifies. This does not authorize retiring ish.
