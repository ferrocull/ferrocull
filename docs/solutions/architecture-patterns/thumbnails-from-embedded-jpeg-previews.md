---
title: Thumbnails and previews come from embedded JPEGs, not RAW decoding
date: 2026-07-03
category: architecture-patterns
module: ferrocull-core
problem_type: architecture_pattern
component: service_layer
severity: high
applies_when:
  - Changing how thumbnails or previews are produced from RAW files
  - Considering a RAW decoding library
tags: [thumbnails, raw, embedded-jpeg, performance, preview]
---

# Thumbnails and previews come from embedded JPEGs, not RAW decoding

## Context

Every modern camera embeds one or more JPEG previews inside each RAW file. Reading one is what lets Photo Mechanic show a card of RAWs many times faster than tools that decode the RAW data.

## Guidance

For a RAW file, both the grid thumbnail and the full-size preview start from the largest embedded JPEG preview (`thumbnail::extract_largest_preview`); thumbnails are then resized with the SIMD resizer. Do not decode RAW sensor data on this path.

A future feature that needs true RAW pixels (focus peaking, a pixel-accurate full-resolution view, any develop-side processing) gets its own path. The thumbnail and preview path stays on embedded JPEGs.

## Why This Matters

Decoding RAW is the obvious implementation and an order of magnitude slower, which defeats the reason Ferrocull exists. The cost is a resolution ceiling: the preview is only as large as the JPEG the camera firmware embedded, often well under the sensor's resolution. Culling does not need more.

## When to Apply

- Any change to thumbnail or preview generation for RAW files.

## Related

- [Match Photo Mechanic's vocabulary and keyboard shortcuts](../conventions/photo-mechanic-vocabulary-and-shortcuts.md): the same audience sets the speed bar.
