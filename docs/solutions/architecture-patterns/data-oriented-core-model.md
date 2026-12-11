---
title: The core data model follows data-oriented design
date: 2026-07-03
category: architecture-patterns
module: media store (ferrocull-ui, ferrocull-core)
problem_type: architecture_pattern
component: data_model
severity: high
applies_when:
  - Adding fields or derived indices to the media store
  - Writing code that iterates over thousands of media files
  - Tempted to add a per-item entity type with methods
tags: [data-oriented-design, performance, data-model, media-store]
---

# The core data model follows data-oriented design

## Context

Ferrocull's speed target is culling thousands of RAW files in seconds. That needs cache-friendly memory layout and transforms that parallelize trivially.

## Guidance

Model media as columnar data, not as objects:

- Plain values in arrays, addressed by integer index, with hot and cold fields kept apart.
- Transformations as free functions over slices, not methods on per-item entity types.
- No `Rc`/`RefCell` graphs of items.

The media store in `ferrocull-ui` (`media_view.rs`) is the reference shape: columnar `items`, integer indices into them, and derived indices it keeps consistent itself. [`docs/data-oriented-design.md`](../../data-oriented-design.md) holds the principles and how they apply here.

## Why This Matters

The trade-off is readability for programmers used to object-oriented code, and refactoring around access patterns rather than entities takes more thought. Paying it is what keeps the hot paths fast. An entity class with methods is the default an agent reaches for; in hot paths it is the wrong one here.

## When to Apply

- Hot paths that iterate over the loaded media files. In cold paths and small collections, prefer the clearest structure.
- Not the UI's application state, which follows [The Elm Architecture](elm-architecture-on-iced.md).

## Related

- [`docs/data-oriented-design.md`](../../data-oriented-design.md)
