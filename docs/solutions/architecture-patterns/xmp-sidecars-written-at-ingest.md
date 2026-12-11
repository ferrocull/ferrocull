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

Culling edits (rating, color label, tag) persist to Ferrocull's own database, under the media file's fingerprint. Ingest writes the XMP sidecar next to each copy, once, from the culling state at that moment. Nothing else writes XMP: a rating changed after ingest is not written to the ingested copy's sidecar unless the file is ingested again.

When reading, the database wins field by field, and an existing XMP sidecar fills only the fields Ferrocull never set. The `metadata_store` module owns both rules.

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
