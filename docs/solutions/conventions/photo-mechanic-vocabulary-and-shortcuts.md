---
title: Match Photo Mechanic's vocabulary and keyboard shortcuts
date: 2026-07-03
category: conventions
module: ferrocull-ui
problem_type: convention
component: frontend
severity: high
applies_when:
  - Naming a user-facing concept, label, menu item or message
  - Binding or changing a keyboard shortcut
  - Adding a feature Photo Mechanic also has
tags: [photo-mechanic, vocabulary, keyboard-shortcuts, ux, terminology]
---

# Match Photo Mechanic's vocabulary and keyboard shortcuts

## Context

Ferrocull is an open-source culling tool for photographers who already know Photo Mechanic. That compatibility is the value proposition: a Photo Mechanic user should be productive without retraining muscle memory. Without it, Ferrocull is just another image viewer.

## Guidance

Wherever Photo Mechanic has a term or a shortcut for something Ferrocull does, use Photo Mechanic's. Invent a new term or shortcut only when Photo Mechanic has no equivalent. The canonical terms, with the words to avoid, are in [`CONCEPTS.md`](../../../CONCEPTS.md). Before binding a new chord, confirm it is free in [Photo Mechanic's shortcut list](https://docs.camerabits.com/support/solutions/articles/48000317772).

Two exceptions are deliberate and stay:

- Unmodified digits `1` to `5` set the star rating (and `0` clears it). Photo Mechanic uses unmodified digits for color class.
- `B` collapses and expands a burst, a concept Photo Mechanic does not have.

## Why This Matters

The cost is that users arriving from Lightroom, darktable or digiKam meet conventions they did not expect. That is accepted: those tools are not who Ferrocull is for. A term or shortcut that drifts from Photo Mechanic breaks the one promise the project makes to its audience, and every later feature inherits the drift.

## When to Apply

- Any new UI text, shortcut, or user-facing concept.
- Renaming an existing one: the Photo Mechanic word wins over a word that reads better in isolation.

## Examples

- `T` tags, `X` rejects, `G` promotes the candidate in compare mode.
- "Ingest", not "download" or "import". "Tagged", not "picked".

## Related

- [`CONCEPTS.md`](../../../CONCEPTS.md): the canonical vocabulary.
- [`PRODUCT.md`](../../../PRODUCT.md): who Ferrocull is for.
