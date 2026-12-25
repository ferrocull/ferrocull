---
title: XMP sidecars are written at ingest, not on every edit
date: 2026-07-03
category: architecture-patterns
module: ferrocull-core metadata store and ingest
problem_type: architecture_pattern
component: data_model
severity: high
applies_when:
  - Changing where a rating, color label or tag is persisted
  - Adding XMP writes outside ingest
  - Adding a feature that edits culling state after ingest
tags: [xmp, sidecar, ingest, culling-state, persistence]
---

# XMP sidecars are written at ingest, not on every edit

## Context

Ratings and color labels have to reach the photographer's other tools (darktable, Lightroom), which read them from XMP sidecars. Culling also means thousands of rating keystrokes in a session.

## Guidance

Culling edits (rating, color label, tag) persist only to Ferrocull's own database. Nothing writes XMP but ingest, and ingest writes a sidecar beside each copy (primary and backups) only when the frame has a rating or a color label, from the state at that moment; an unrated, unlabeled frame gets none. The tag never goes to XMP: it lives in the database only. A rating changed after ingest does not reach the ingested copy unless the file is ingested again.

The source's own XMP sidecar is read at scan time as a fallback and never copied: whatever else it held, such as keywords another tool wrote, does not reach the destination.

Because of that, ingest never destroys the metadata another tool wrote. Delete-after-ingest leaves another tool's XMP sidecar at the source, and an existing one at a destination is not overwritten: the rating and color label are then not written there, and the source files are kept. A sidecar counts as Ferrocull's own only when it is byte for byte what `generate_xmp` produces, so an edit protects it unless all it changes is a value Ferrocull itself writes, such as the rating.

## Why This Matters

Writing XMP on every edit, the Lightroom model, is the obvious design and was rejected:

- It contends with darktable or Lightroom if either is running on the same files.
- It turns every keystroke into a file write and sync during fast culling.
- It makes "ratings travel with the files on copy" harder to reason about.

The cost is that ratings made after ingest are invisible to other tools until the file is ingested again. That fits the workflow (cull, then ingest the keepers). If post-ingest editing becomes a use case, it needs an explicit action that writes the sidecars, not a write per edit.

## When to Apply

- Any change to where culling state is stored or when sidecars are written.

## Related

- [Culling state is keyed by the ingest fingerprint](culling-state-keyed-by-fingerprint.md)
- `crates/ferrocull-core/src/metadata_store.rs`: the read precedence and the ingest payload.
