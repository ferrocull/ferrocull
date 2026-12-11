---
title: A controlled viewer widget, not iced's Viewer, for synced zoom
date: 2026-07-28
category: architecture-patterns
module: ferrocull-ui widgets/viewer
problem_type: architecture_pattern
component: frontend
severity: medium
applies_when:
  - Changing zoom or pan in the preview or compare mode
  - Upgrading iced
  - Tempted to replace the forked viewer with iced's built-in one
tags: [iced, viewer, zoom, compare-mode, widget]
---

# A controlled viewer widget, not iced's Viewer, for synced zoom

## Context

Compare mode exists mostly to compare two frames of the same scene at high zoom, and Photo Mechanic locks the two panes' zoom and pan together. iced's built-in `Viewer` keeps its scale and offset private, so two panes that each own their state cannot be locked.

## Guidance

Zoom and pan in the preview and in compare mode go through `crates/ferrocull-ui/src/widgets/viewer.rs`, a fork of iced's `Viewer` that owns no state. The caller passes a `ViewState` (scale and offset) in and gets zoom and pan events back, and the app decides the new state. Locking the panes writes one `ViewState` to both and keeps them equal; the fit-to-400% toggle replaces the state outright. Neither can be expressed against a widget that hides its scale. The zoom bounds and steps live in the widget.

## Why This Matters

The plain iced `Viewer` is cheaper and renders just as well, so swapping back looks like a simplification. It silently loses locked zoom in compare mode.

The cost is owning a widget that shadows an upstream one. It tracks iced's `advanced::Widget` API, so an iced upgrade can break it where an ordinary widget call would not, and upstream improvements do not reach it for free. Synced zoom is worth that price.

## When to Apply

- Any iced upgrade: check this widget against the new `advanced::Widget` API.
- Any change to zoom or pan behavior.

## Related

- [The UI follows The Elm Architecture on iced](elm-architecture-on-iced.md)
