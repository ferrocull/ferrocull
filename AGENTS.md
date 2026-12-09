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

## Coding standards and review

- [`CODING_STANDARDS.md`](CODING_STANDARDS.md) holds the rules code in this repository follows, drawn from its review history. Read it before writing or reviewing code, and update it when a change establishes or retires a rule.
- [`REVIEW.md`](REVIEW.md) holds how review behaves here: what not to flag and what evidence a finding needs. Read it before reviewing a change, and update it when the team's review practice changes.

## Workspace Layout

- `crates/ferrocull` — binary entry point
- `crates/ferrocull-core` — culling engine: ingest, copy/verify, caches, metadata store
- `crates/ferrocull-media` — media file type definitions and extension categorization
- `crates/ferrocull-devices` — device/volume discovery and scanning (per-platform backends)
- `crates/ferrocull-ui` — iced UI (TEA)

## Testing

Run `cargo test --workspace`. Prefer running the specific test or crate over the whole suite: `cargo test -p ferrocull-core scan`.

Unit tests live in inline `#[cfg(test)] mod tests` blocks next to the code they cover. Integration tests live in `crates/ferrocull-core/tests/`.

Filesystem tests build their fixtures with `tempfile::tempdir()` and write real files into it, rather than mocking the filesystem. `unwrap` and `expect` are allowed in tests.

## Rust Style

- **No `get_` prefix** — Use `foo()` not `get_foo()`. The getter convention is noise.
- **No `mod.rs`** — Use `foo.rs` instead of `foo/mod.rs`. Modern Rust module style.
- **RFC 0356 naming** — Never prefix a type with its module name. Use `copy::Error` not `copy::CopyError`. Use qualified paths (`module::Type`) at call sites instead of `use ... as` aliases.
- **No parameter bag structs** — Don't create a struct solely to bundle parameters for a single function call. If a function needs too many params, split it into smaller functions, use the builder pattern, or rethink the design. A struct is justified only when it has independent domain meaning — not when it's just a carrier for one call site.
- **Name by intent, not by container or type** — `user_count`, not `vec_users_len`. Full words, no abbreviations: `version`, not `ver`.
- **Iterators over manual loops** — `.collect()` over a push loop, `.map()` over `if let Some` just to transform.
- **Pattern matching over `if-else` chains**; let-chains (`if let ... && ...`) over nested `if let`.
- **Shadowing over `mut` when rebinding.**
- **Borrow over `.clone()` by default** — clone is fine for cheap types or when the alternative is lifetime contortion. `&T` over `Arc`/`Rc` when ownership isn't shared; pass `&Arc<T>` when not taking ownership.
- **`#[derive(...)]` over manual impls** when the behavior is standard.
- **Named struct fields over tuples** once positions become non-obvious (typically 3+ fields).
- **Enum variants encode state** — avoid enum + separate bool for related state.
- **Functions over macros** — macros hurt IDE support and error messages.
- **Safe code over `unsafe`** — justify every unsafe block with a comment stating why its invariants hold.
- **Extract, don't section-comment** — Once a function grows past ~30–50 lines, extract its logical steps into named functions. A `// validate input` comment over a block is the signal to pull it out into `validate_input(...)`, not to fence it off.
- **Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/)** — general conventions, not just public APIs.

## Errors and Logging

- **`Result<T, E>` over `Option<T>` when absence is an error condition** — `None` carries no context.
- **Typed error enums (`thiserror`), not raw strings** — model domain errors as types the caller can match on.
- **`anyhow` only in the binary crate** — library crates (`ferrocull-core`, `ferrocull-media`, `ferrocull-devices`, `ferrocull-ui`) expose typed `thiserror` enums; the `ferrocull` binary may use `anyhow` for top-level error reporting where nothing matches on variants.
- **Wrap I/O errors with context** — attach the file path; a bare "Permission denied" without it is undebuggable.
- **Never silently swallow errors** — no bare `let _ =` on fallible operations; justify any ignored result with a comment.
- **No `print!`/`println!`/`dbg!` in app code** — log via `tracing` instead.

## Async

- **Never hold a lock across an `.await`** — scope the guard so it drops before the await point.
- **Async I/O in async contexts** — `tokio::fs`, not `std::fs`, inside async code; keep `block_on` at the edges. `crates/ferrocull-devices/clippy.toml` disallows `std::fs` in that crate, the only one that runs on the tokio runtime.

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

Match Photo Mechanic for both shortcuts and user-facing terminology. Rationale: [ADR-0001](docs/adr/0001-photo-mechanic-vocabulary.md). Canonical terms: [`GLOSSARY.md`](GLOSSARY.md). Before binding a new chord, confirm it is free in [Photo Mechanic's shortcut list](https://docs.camerabits.com/support/solutions/articles/48000317772).

## Architecture

- UI follows The Elm Architecture (TEA) on iced — [ADR-0002](docs/adr/0002-elm-iced-architecture.md), patterns in [`docs/elm-iced-architecture-report.md`](docs/elm-iced-architecture-report.md).
- Core data model follows data-oriented design — [ADR-0003](docs/adr/0003-data-oriented-design.md), principles in [`docs/data-oriented-design.md`](docs/data-oriented-design.md).
- Architectural decisions are recorded in [`docs/adr/`](docs/adr/).
- `docs/solutions/` holds documented solutions to past problems (bugs, best practices, workflow patterns), organized by category with YAML frontmatter (`module`, `tags`, `problem_type`); relevant when implementing or debugging in a documented area.

## Domain docs

[`GLOSSARY.md`](GLOSSARY.md) defines the domain terms and [`docs/adr/`](docs/adr/) records the architectural decisions. Before working in an area, read the glossary and the ADRs that touch it. Use the glossary's terms in code and prose, and when a change contradicts an ADR, say so explicitly rather than overriding it silently.

## Agent workflow

After a solved, verified problem, offer once to invoke the `ce-compound` skill at the completion checkpoint when the work corrected a wrong belief about how something behaves: an approach that failed, a review finding that exposed a real defect, or an assumption, document, or first diagnosis that turned out wrong. A naming, style, or preference change does not count. Work that went as first planned does not need the offer. Do not judge whether the lesson deserves a document: `ce-compound` decides whether it qualifies and what holds it (a test, a lint rule, a coding standard, or a learning), and writes nothing when nothing qualifies. Offer at the checkpoint so what it writes can ship in the PR that produced it, and only where the repository treats captured learnings as tracked, committed knowledge.

Write every report, summary, or handoff to the user through the `ce-noslop` skill. This applies when you are the top-level agent writing to the user, not when you are a subagent reporting to its caller. Do not apply it to code, config, verbatim quotes, or text the user asked to post as written.
