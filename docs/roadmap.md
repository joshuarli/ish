# Roadmap

This is the single plan for this repository's current and future work. When campaigns exist, they are sections below and their items interleave in **Sequence**.

## Sequence

1. [ISH-97: lean fast deletion](#campaign-lean-fast-deletion-approved-2026-12-19): the active campaign. Its merge to master is the start condition for the [XSH filesystem engine campaign](https://github.com/laputa-systems/xsh/blob/master/docs/roadmap.md#campaign-shared-filesystem-engine-approved-2026-12-19).
2. [ISH-96: fdu deletion](../TODO.md#ish-96--p1--reduce-interactive-deletion-journal-write-amplification): the fast macOS default beat native rm on paired wall time in two busy-host [Apple Silicon sweeps](fdu-apfs-handoff.md#fast-default-result-2026-12-19) but used more CPU. The owner promoted it on that evidence on 2026-12-19. Guarded capture, still the default on Linux, remains slower than native rm. Guarded throughput is deprioritized: keep its guarantees and spend no further effort on parity.

The [ISH-32 exception](rfc/ISH-32-capture-and-retire.md#decision) applies only to the macOS browser. Do not extend it without another owner decision.

## Campaign: lean fast deletion (approved 2026-12-19)

**Goal.** Make fast `fdu` deletion substantially faster and more CPU-efficient than native `/bin/rm -rf`. The fast macOS default is settled. Guarded deletion and `cp`/`mv` retirement keep their semantics.

| Paired ratio to native rm | At promotion | Target |
| --- | ---: | ---: |
| Flat wall | 0.62× | ≤0.50× |
| Wide wall | 0.78× | ≤0.60× |
| Flat CPU | 1.21× (whole session) | ≤1.00× (deletion phase) |
| Wide CPU | 1.67× (whole session) | ≤1.00× (deletion phase) |

These are engineering goals. They do not justify weaker correctness or a changed workload.

1. Measure the remaining parent `fsync` calls and prototype ordinary non-durable unlink for the fast path only. Record the contract change for owner approval.
2. Give fast and guarded deletion separate concrete paths that share only common primitives. Remove ancestry construction and traversal machinery from the fast path.
3. Remove redundant directory observations without weakening the accepted checks.
4. Replace the 16-thread pool and fixed two-way split with the simplest scheduling that measurements support. Compare 1, 2, 4 and 8 workers.
5. Try reusable worker buffers, compact outcome tracking, bounded descriptor reuse and unsorted traversal. Keep only measured improvements.
6. Measure deletion-phase user and system CPU apart from scanning and terminal handling.
7. Extend the harness to 100,000 and one million entries, deep trees and realistic development artifacts. Run counterbalanced native APFS comparisons on a quiet host.
8. Qualify the same path on native Linux without changing the Linux default.

Preserve root protection, mount boundaries, exclusions, no-follow traversal, pre-unlink identity and version checks, cancellation and accurate partial outcomes. Add no new concurrency race. Prefer net code removal, and record rejected experiments. Stop when the targets are met or the evidence shows a limit imposed by the filesystem.

**Direction after this campaign.** The owner prefers one filesystem engine in XSH, with `xshi` as the eventual successor to ish. ish is the donor and behavior reference until `xshi` qualifies. This does not authorize retiring ish.
