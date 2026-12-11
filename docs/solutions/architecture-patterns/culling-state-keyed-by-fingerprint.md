---
title: Culling state is keyed by the ingest fingerprint
date: 2026-08-04
category: architecture-patterns
module: ferrocull-core persistence and fingerprint
problem_type: architecture_pattern
component: data_model
severity: high
applies_when:
  - Persisting anything about a media file across sessions
  - Changing the ingest history or the culling state tables
  - Tempted to key stored state by file path or volume
tags: [fingerprint, culling-state, identity, persistence, remount]
---

# Culling state is keyed by the ingest fingerprint

## Context

The same card mounts at different paths from one session to the next, and Ferrocull has to know both whether a frame was ingested before and what the photographer decided about it.

## Guidance

Tag, rating and color label are stored under the ingest fingerprint (basename, file size, capture time), the same identity the ingest history uses to answer "have I ingested this frame before". No path is part of the key: a path says where a frame sits now, not which frame it is.

The thumbnail cache key is the deliberate opposite: it includes the canonical path and the modification time, because it is a validity token for a derived artifact, not an identity. Path canonicalization survives only to feed that cache key.

## Why This Matters

The deciding argument is lifecycle. A tag lives until its frame is ingested, and ingest records that under the fingerprint. Keyed by path, a tag's birth and death would have two different keys: a frame tagged under one mount point and ingested under another would leave an orphaned row that later resurrects the tag on a frame already ingested. One shared key makes that state unrepresentable.

Rejected alternatives an agent may reach for:

- **Canonical path.** Paths are facts about a mount point. Two cards from the same camera body carry the same volume label and swap mount directories with insertion order, and Windows reassigns removable drive letters. The path-keyed catalogs (Lightroom Classic, darktable) are the tools with "photos missing after drive letter change" failures and manual relink flows.
- **Volume UUID plus relative path** (digiKam's model). It survives remounts but not a reformat, which photographers do to cards routinely.

The fingerprint follows Rapid Photo Downloader's basename, size and mtime scheme, with capture time in place of mtime because FAT mtime drifts with timezone and DST.

Accepted costs:

- Renaming or editing a file in place detaches its state. Camera originals are immutable, so this matters only for Directory sources holding files someone edits.
- Two distinct frames with the same basename, size and capture time share state. The realistic case is files with no capture metadata, where capture time falls back to mtime. The ingest history already accepts the same risk with a worse outcome, while shared culling state is visible in the grid and fixed with one keystroke.
- Loading a card and a copy of it as two sources shows each frame twice with one shared tag state.

## When to Apply

- Any new persisted per-frame state: key it by the fingerprint.
- Any change to what goes into the fingerprint: it changes the identity of every stored decision.

## Related

- [XMP sidecars are written at ingest, not on every edit](xmp-sidecars-written-at-ingest.md)
- `crates/ferrocull-core/src/fingerprint.rs`: the fingerprint and its contrast with the cache key.
