# Roadmap

This is the single plan for this repository's current and future work. When campaigns exist, they are sections below and their items interleave in **Sequence**.

## Sequence

1. [ISH-96: fdu deletion](../TODO.md#ish-96--p1--reduce-interactive-deletion-journal-write-amplification): replicate the baseline on Apple Silicon APFS while qualifying a guarded grouped-record prototype on Linux. Keep existing ISH-32 behavior until the new design is verified and any contract change is accepted.

Continue on physical Apple Silicon using the [APFS handoff](fdu-apfs-handoff.md). Do not promote before the native rm comparison and safety gates pass.
