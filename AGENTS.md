# Ferrocull Project Rules

## Design Context

Strategic product context (users, positioning, design principles) lives in [`PRODUCT.md`](PRODUCT.md); the visual design system ("The Darkroom": tokens, color roles, component vocabulary) lives in [`DESIGN.md`](DESIGN.md). Read both before any UI/UX work.

## Alpha Version

This is an alpha version. Do not add backwards compatibility code, cache versioning, or migration logic. Users can clear caches manually if needed.

## Clippy Compliance

Never assume a clippy warning or a test failure is pre-existing: `main` is kept warning-free by CI.

Prefer fixing code as clippy suggests. Suppress a lint only when the suggested fix hurts readability or correctness — use `#[expect(clippy::...)]` rather than `#[allow(clippy::...)]` (a stale `#[expect]` warns when the lint no longer fires), always with a justifying comment.

## Toolchain

Rust **nightly** (pinned via `rust-toolchain.toml`), edition 2024 — nightly features are fair game.

## Commands

Read [`CONTRIBUTING.md`](CONTRIBUTING.md) for build, run, test, and the pre-push gate. It is the single source for those commands; do not restate them here.

## Workspace Layout

- `crates/ferrocull` — binary entry point
- `crates/ferrocull-core` — culling engine: ingest, copy/verify, caches, metadata store
- `crates/ferrocull-media` — media file type definitions and extension categorization
- `crates/ferrocull-devices` — device/volume discovery and scanning (per-platform backends)
- `crates/ferrocull-ui` — iced UI (TEA)

## Testing

Unit tests live in inline `#[cfg(test)] mod tests` blocks next to the code they cover. Integration tests live in `crates/ferrocull-core/tests/`.

Filesystem tests build their fixtures with `tempfile::tempdir()` and write real files into it, rather than mocking the filesystem.

## Errors and Logging

- **`Result<T, E>` over `Option<T>` when absence is an error condition** — `None` carries no context.
- **Typed error enums (`thiserror`), not raw strings** — model domain errors as types the caller can match on.
- **`anyhow` only in the binary crate** — library crates (`ferrocull-core`, `ferrocull-media`, `ferrocull-devices`, `ferrocull-ui`) expose typed `thiserror` enums; the `ferrocull` binary may use `anyhow` for top-level error reporting where nothing matches on variants.
- **Wrap I/O errors with context** — attach the file path; a bare "Permission denied" without it is undebuggable.
- **Never silently swallow errors** — no bare `let _ =` on fallible operations; justify any ignored result with a comment.

## Async

- **Never hold a lock across an `.await`** — scope the guard so it drops before the await point.
- **Async I/O in async contexts** — `tokio::fs`, not `std::fs`, inside async code; keep `block_on` at the edges. `crates/ferrocull-devices/clippy.toml` disallows `std::fs` in that crate.

## Defensive Programming

Crash on invariant violations — never silently default. Handle runtime errors with `Result`.

This deliberately inverts the common Rust advice to avoid `expect()`: a broken invariant is a bug the software cannot handle, and continuing would run the app in an undefined state. Crash with context, get the report, fix the bug — do not "recover" from what has no correct recovery. Do not rewrite invariant `expect()`s into `?` propagation.

- **`expect()` for broken invariants** — When `None`/`Err` means a bug, use `.expect("reason")` to crash with context. Silent defaults (`unwrap_or_default()`) hide broken invariants.
- **`expect` messages describe what failed, not why it shouldn't** — `.expect("index out of bounds")`, not `.expect("guard ensures valid index")`. The message appears in the panic; make it useful for debugging.
- **`Result` + `?` for runtime errors** — When failure is a legitimate possibility (I/O, user input, external data), propagate with `?`. Don't `expect()` what can reasonably fail at runtime.
- **Trust upstream validation** — If data was already validated (parsed, filtered, resolved from an index), don't re-validate it downstream. One check at the boundary, then trust the type/value.
- **Trust append-only collections** — `items` is append-only and `item_index` maps paths to valid indices. After `item_index.get()` succeeds, use `items[idx]` directly — never `items.get(idx)` with a silent fallback.
- **No guards for impossible conditions** — If the data flow guarantees a condition (e.g., a scanned file always has a parent directory and a known extension), don't add a guard. Dead branches are misleading.
- **`map` over `filter_map` when all items pass** — If the pipeline guarantees every element satisfies the condition, use `map` + `expect`, not `filter_map` which silently drops "failures" that can't happen.
- **No internal parameter validation** — Functions trust their inputs. The caller validates before calling. No redundant checks, no silent coercion, no hidden fallbacks. If input is invalid, crash — don't mask the caller's bug.
- **Trust the database after startup** — `MediaDatabase::open()` validates the DB (opens connection, sets WAL mode, creates tables). If `open()` succeeds, the DB is a validated resource for the session lifetime. Mid-session query failures mean something catastrophic (disk yanked, filesystem corruption) — that's a broken invariant, not a runtime error. Use `expect()` on DB calls, not silent `status_message` fallbacks that would let the app continue in an invalid state.

## Keyboard shortcuts and vocabulary

Match Photo Mechanic for both shortcuts and user-facing terminology. Rationale: [Photo Mechanic vocabulary and shortcuts](docs/solutions/conventions/photo-mechanic-vocabulary-and-shortcuts.md). Canonical terms: [`CONCEPTS.md`](CONCEPTS.md), the domain vocabulary to use in code, UI and prose. Before binding a new chord, confirm it is free in [Photo Mechanic's shortcut list](https://docs.camerabits.com/support/solutions/articles/48000317772).

## Architecture

- UI follows The Elm Architecture (TEA) on iced: [decision](docs/solutions/architecture-patterns/elm-architecture-on-iced.md), patterns in [`docs/elm-iced-architecture-report.md`](docs/elm-iced-architecture-report.md).
- Core data model follows data-oriented design: [decision](docs/solutions/architecture-patterns/data-oriented-core-model.md), principles in [`docs/data-oriented-design.md`](docs/data-oriented-design.md).
- [`docs/solutions/`](docs/solutions/) holds the project's recorded decisions and lessons (architecture, conventions), one per file, with YAML frontmatter (`module`, `tags`, `problem_type`, `applies_when`); relevant before changing a documented area, and the place to record a new decision.
