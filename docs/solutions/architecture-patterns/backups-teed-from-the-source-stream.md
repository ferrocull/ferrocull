---
title: Backup copies are teed from the source stream, not verified by re-read
date: 2026-08-06
category: architecture-patterns
module: ferrocull-core ingest and copy
problem_type: architecture_pattern
component: service_layer
severity: medium
applies_when:
  - Changing how ingest writes backup destinations
  - Adding verification of ingested copies
tags: [ingest, backup, checksum, verification, io]
---

# Backup copies are teed from the source stream, not verified by re-read

## Context

An ingest writes one primary destination and any number of backup destinations, and photographers expect their copies to be checked.

## Guidance

Ingest reads each source file once and tees that stream to the primary destination and every backup destination. The SHA-256 checksum is computed from the same single source stream and shared by all copies. No copy is verified by reading the destination back.

## Why This Matters

The tempting alternative is to copy the backups after ingest by re-reading the primary destination and comparing checksums. It was rejected: it doubles the I/O and serializes the wall time, and the read-back it adds is served from the page cache, so it verifies memory, not the media. Genuine read-back verification would need to bypass the cache (O_DIRECT), which no mainstream ingest tool does either.

## When to Apply

- Any change to the ingest copy path or to how backups are written.

## Related

- [Culling state is keyed by the ingest fingerprint](culling-state-keyed-by-fingerprint.md): ingest records each frame under its fingerprint.
