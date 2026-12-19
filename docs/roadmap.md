# Roadmap

This is the single plan for this repository's current and future work. When campaigns exist, they are sections below and their items interleave in **Sequence**.

## Sequence

1. [ISH-96: fdu deletion](../TODO.md#ish-96--p1--reduce-interactive-deletion-journal-write-amplification): the [Apple Silicon comparison](fdu-apfs-handoff.md) missed native rm parity on both shapes under load. Investigate guarded capture and unlink costs. Repeat the matched comparison on a quiet host.

Keep existing ISH-32 behavior until the new design is verified and any contract change is accepted. Do not promote before the native rm comparison and safety gates pass.
