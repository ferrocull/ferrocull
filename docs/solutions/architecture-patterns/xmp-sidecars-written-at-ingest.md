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
  - Reading another tool's XMP sidecar
tags: [xmp, sidecar, darktable, ingest, culling-state, persistence]
---

# XMP sidecars are written at ingest, not on every edit

## Context

Ratings and color labels have to reach the photographer's other tools (darktable, Lightroom), which read them from XMP sidecars. Culling also means thousands of rating keystrokes in a session.

## Guidance

Culling edits (rating, color label, tag) persist only to Ferrocull's own database. Nothing writes XMP but ingest, and ingest writes a sidecar beside each copy (primary and backups) only when the frame has a rating or a color label, from the state at that moment; an unrated, unlabeled frame gets none. The tag never goes to XMP: it lives in the database only. A rating changed after ingest does not reach the ingested copy unless the file is ingested again.

The source's own XMP sidecar is read at scan time as a fallback and never copied: whatever else it held, such as keywords another tool wrote, does not reach the destination.

What that fallback reads reaches the ingested copy without any warning, so it follows the file format rather than Ferrocull's own layout:

- A property is its namespace URI and name, on a top-level `rdf:Description`, as an attribute or as a child element. The [XMP specification](https://github.com/adobe/XMP-Toolkit-SDK/blob/main/docs/XMPSpecificationPart1.pdf) (6.2, 7.4, 7.9.2.2) allows both forms: Exiv2, and so darktable, writes attributes and ExifTool writes elements. `MicrosoftPhoto:Rating`, which runs to 99, is another property.
- `xmp:Rating` is a real number from -1 (rejected) to 5. Ferrocull keeps the whole stars and reads anything else as unrated.
- An `xmp:Label` that names a color Ferrocull knows wins over `darktable:colorlabels`. darktable keeps its labels out of `xmp:Label`, leaves one it finds in place, and reads it before its own ([`exif.cc`](https://github.com/darktable-org/darktable/blob/45980b69bf45617097508ffc25bb575b0199b0e1/src/common/exif.cc)), so both tools let `xmp:Label` decide. They differ for Orange and Gray: Ferrocull shows the color, darktable knows neither and shows no label. The cost: a label changed in darktable after another tool wrote `xmp:Label`, as Ferrocull's own ingest does, goes only to `darktable:colorlabels`, and the older `xmp:Label` still wins.
- Any other `xmp:Label` (localized, custom, empty) names no color, and darktable's labels are read instead. darktable does the same for an empty `xmp:Label`, but shows no label for a text it does not know; Ferrocull prefers the color someone did set.
- darktable allows several labels on one image and Ferrocull holds one: the first in palette order (red, yellow, green, blue, purple). darktable writes them in no stated order, so their position in the file means nothing, and keeping none would lose the label without a word.

Because of that, ingest never destroys the metadata another tool wrote. Delete-after-ingest leaves another tool's XMP sidecar at the source, and an existing one at a destination is not overwritten: the rating and color label are then not written there, and the source files are kept. A sidecar counts as Ferrocull's own only when it is byte for byte what `generate_xmp` produces, so an edit protects it unless all it changes is a value Ferrocull itself writes, such as the rating.

## Why This Matters

Writing XMP on every edit, the Lightroom model, is the obvious design and was rejected:

- It contends with darktable or Lightroom if either is running on the same files.
- It turns every keystroke into a file write and sync during fast culling.
- It makes "ratings travel with the files on copy" harder to reason about.

The cost is that ratings made after ingest are invisible to other tools until the file is ingested again. That fits the workflow (cull, then ingest the keepers). If post-ingest editing becomes a use case, it needs an explicit action that writes the sidecars, not a write per edit.

## When to Apply

- Any change to where culling state is stored or when sidecars are written.
- Any change to what is read from another tool's sidecar.

## Related

- [Culling state is keyed by the ingest fingerprint](culling-state-keyed-by-fingerprint.md)
- `crates/ferrocull-core/src/metadata_store.rs`: the read precedence and the ingest payload.
