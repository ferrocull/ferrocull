# Ferrocull Project Rules

## Design Context

Strategic product context (users, positioning, design principles) lives in [`PRODUCT.md`](PRODUCT.md); the visual design system ("The Darkroom": tokens, color roles, component vocabulary) lives in [`DESIGN.md`](DESIGN.md). Read both before any UI/UX work.

## Alpha Version

This is an alpha version. What that rules out in code (backwards compatibility, cache versioning, migrations) is in [`CODING_STANDARDS.md`](CODING_STANDARDS.md).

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

## Keyboard shortcuts and vocabulary

Shortcuts and user-facing terms match Photo Mechanic: the rule is in [`CODING_STANDARDS.md`](CODING_STANDARDS.md) (UI), the rationale in [ADR-0001](docs/adr/0001-photo-mechanic-vocabulary.md), the canonical terms in [`GLOSSARY.md`](GLOSSARY.md). Before binding a new chord, confirm it is free in [Photo Mechanic's shortcut list](https://docs.camerabits.com/support/solutions/articles/48000317772).

## Architecture

- UI follows The Elm Architecture (TEA) on iced — [ADR-0002](docs/adr/0002-elm-iced-architecture.md), patterns in [`docs/elm-iced-architecture-report.md`](docs/elm-iced-architecture-report.md).
- Core data model follows data-oriented design — [ADR-0003](docs/adr/0003-data-oriented-design.md), principles in [`docs/data-oriented-design.md`](docs/data-oriented-design.md).
- Architectural decisions are recorded in [`docs/adr/`](docs/adr/).
- `docs/solutions/` holds documented solutions to past problems (bugs, best practices, workflow patterns), organized by category with YAML frontmatter (`module`, `tags`, `problem_type`); relevant when implementing or debugging in a documented area.

## Domain docs

[`GLOSSARY.md`](GLOSSARY.md) defines the domain terms and [`docs/adr/`](docs/adr/) records the architectural decisions. Before working in an area, read the glossary and the ADRs that touch it. Use the glossary's terms in code and prose, and when a change contradicts an ADR, say so explicitly rather than overriding it silently.

## Agent workflow

After a solved, verified problem, automatically invoke the `ce-compound` skill with `mode:non-interactive` at the completion checkpoint when the work corrected a wrong belief about how something behaves: an approach that failed, a review finding that exposed a real defect, or an assumption, document, or first diagnosis that turned out wrong. A naming, style, or preference change does not count. Work that went as first planned does not need it. Do not judge whether the lesson deserves a document: `ce-compound` decides whether it qualifies and what holds it (a test, a lint rule, a coding standard, or a learning), and writes nothing when nothing qualifies. Capture at the checkpoint so what it writes can ship in the PR that produced it, and only where the repository treats captured learnings as tracked, committed knowledge.

Write every report, summary, or handoff to the user through the `ce-noslop` skill. This applies when you are the top-level agent writing to the user, not when you are a subagent reporting to its caller. Do not apply it to code, config, verbatim quotes, or text the user asked to post as written.
