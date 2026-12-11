---
title: The UI follows The Elm Architecture on iced
date: 2026-07-03
category: architecture-patterns
module: ferrocull-ui
problem_type: architecture_pattern
component: frontend
severity: high
applies_when:
  - Adding UI state, a message, or a side effect
  - Structuring a new view or update helper
tags: [iced, elm-architecture, tea, ui, state-management]
---

# The UI follows The Elm Architecture on iced

## Context

The UI is built on [iced](https://iced.rs/), which is designed around The Elm Architecture (TEA).

## Guidance

The UI crate keeps TEA strictly:

- One application state, the `Ferrocull` struct, owns all UI state.
- `Message` is an enum of plain data describing what happened.
- `update` takes the state and a message, mutates the state, and returns any side effect as a `Task`; it never performs I/O inline.
- `view` is a pure function of the state.

[`docs/elm-iced-architecture-report.md`](../../elm-iced-architecture-report.md) holds the patterns that follow from this: flat state, narrowed update helpers, message design, and iced-specific pitfalls.

## Why This Matters

State in one place and effects returned as values make the UI testable without a window and keep every state change traceable to a message. Performing I/O inside `update`, or keeping state in widgets the app cannot see, breaks both.

## When to Apply

- Every change in `ferrocull-ui`. The core crates follow [data-oriented design](data-oriented-core-model.md) instead; the two compose, since `update` mutating app state is TEA-correct and not a data-oriented design violation.

## Related

- [`docs/elm-iced-architecture-report.md`](../../elm-iced-architecture-report.md)
- [Controlled viewer widget](controlled-viewer-widget-for-synced-zoom.md): an example of pulling widget state out to the app.
