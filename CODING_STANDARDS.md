# Coding standards

The rules code in this repository follows. Code review checks every change against them. Anything clippy, rustfmt, rustdoc or CI already enforces (see `Cargo.toml`'s lint tables, the `clippy.toml` files and `.github/workflows/ci.yml`) is left out: the check is the rule.

## Naming and structure

- **No `get_` prefix on getters.** Use `foo()`, not `get_foo()`.
- **Never prefix a type with its module name (RFC 0356).** Use `copy::Error`, not `copy::CopyError`, and qualified paths (`module::Type`) at call sites instead of `use ... as` aliases.
- **No parameter bag structs.** A struct that exists only to bundle the parameters of one function call is a smell: split the function, use a builder, or rethink the design. A struct is justified when it has domain meaning of its own.
- **Name by intent, not by container or type.** `user_count`, not `vec_users_len`. Full words, no abbreviations: `version`, not `ver`.
- **Extract, don't section-comment.** When a function has grown long enough that a comment fences off a block (`// validate input`), pull the block out into a named function (`validate_input(...)`).
- **Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/)** as general conventions, not only for public APIs.

## Idioms

- **Iterators over manual loops.** `.collect()` over a push loop, `.map()` over an `if let Some` that only transforms.
- **Pattern matching over `if`/`else` chains**, and let-chains (`if let ... && ...`) over nested `if let`.
- **Shadowing over `mut` when rebinding.**
- **Borrow over `.clone()` by default.** Cloning is fine for cheap types or when the alternative is lifetime contortion. Use `&T` over `Arc`/`Rc` when ownership is not shared, and pass `&Arc<T>` when not taking ownership.
- **`#[derive(...)]` over manual impls** when the behavior is standard.
- **Named struct fields over tuples** once positions stop being obvious.
- **Enum variants encode state.** Do not pair an enum or an `Option` with a separate flag, sentinel value or shared `None` that the reader has to combine to know the state. Give each state its own variant.
- **Functions over macros.** Macros hurt IDE support and error messages.

## Errors and logging

- **`Result` over `Option` when absence is an error condition.** `None` carries no context.
- **Typed error enums (`thiserror`), not raw strings**, so the caller can match on them.
- **`anyhow` only in the binary crate.** The library crates expose typed `thiserror` enums; the `ferrocull` binary may use `anyhow` for top-level reporting where nothing matches on variants.
- **Wrap I/O errors with context.** Attach the file path: a bare "Permission denied" is undebuggable.
- **Never silently swallow errors.** No bare `let _ =` on a fallible operation; justify any ignored result with a comment.
- **Match OS and daemon errors on their typed code or variant.** Only the codes that mean a given state map to that state; every other failure stays an error (logged, or propagated) rather than being folded into a catch-all state or matched by string suffix.

## Defensive programming

Crash on invariant violations, never silently default, and handle runtime errors with `Result`. This deliberately inverts the common advice to avoid `expect()`: a broken invariant is a bug the software cannot handle, and continuing would run the app in an undefined state. Do not rewrite invariant `expect()`s into `?` propagation.

- **`expect()` for broken invariants.** When `None`/`Err` means a bug, crash with context. Silent defaults (`unwrap_or_default()`) hide broken invariants.
- **`expect` messages describe what failed, not why it should not.** `.expect("index out of bounds")`, not `.expect("guard ensures valid index")`.
- **`Result` and `?` for runtime errors.** When failure is a legitimate possibility (I/O, user input, external data), propagate it. Do not `expect()` what can reasonably fail at runtime.
- **Validate media data at the parse, then trust it.** Bytes and fields read from a media file (an embedded JPEG span, a frame header, an EXIF string) are checked the way a decoder would check them, and rejected at the parse when malformed: a marker pair inside RAW sensor data is not a JPEG. Downstream code trusts the parsed value.
- **Trust upstream validation.** Data that was already validated (parsed, filtered, resolved from an index) is not re-validated downstream.
- **Trust append-only collections.** After an index lookup into an append-only collection succeeds, index it directly rather than with `.get()` and a silent fallback.
- **No guards for impossible conditions.** If the data flow guarantees a condition, a guard for its absence is a misleading dead branch.
- **`map` over `filter_map` when every item passes.** If the pipeline guarantees the condition, use `map` with `expect`, not `filter_map`, which silently drops "failures" that cannot happen.
- **No internal parameter validation.** Functions trust their inputs; the caller validates before calling. No redundant checks, silent coercion or hidden fallbacks.
- **Trust the database after startup.** Once `MediaDatabase::open()` succeeds, the database is a validated resource for the session. A mid-session query failure is a broken invariant: `expect()` on database calls rather than a status-message fallback that lets the app continue in an invalid state.

## Alpha

- **No backwards compatibility code.** No cache versioning, migration logic or compatibility shims for renamed settings or tables. Users clear caches manually if needed.

## Devices and the async runtime

- **No unbounded waits.** Work on the tokio blocking pool, and any wait on an OS service or system daemon, finishes in bounded time or stops when its future is dropped. The runtime waits for every blocking task when it shuts down, so a task that never returns hangs the app on exit, and an unanswered daemon request parks a pool thread for good. A debounce or quiet window carries a total bound as well, so a steady stream of events cannot postpone its work indefinitely.

## UI

- **Vocabulary and shortcuts match Photo Mechanic.** User-facing terms come from [`GLOSSARY.md`](GLOSSARY.md); the rationale is [ADR-0001](docs/adr/0001-photo-mechanic-vocabulary.md).
- **Do not assume iced delivers an event or keeps a widget.** Behavior that depends on a widget staying in the tree or receiving an event (a zero-size probe, a click under an overlay, hover enter and exit on a card in the virtualized grid) is checked in a test or the running app. iced drops zero-size children, an `opaque` layer captures every press beneath it, and the virtualized grid hands widget state from card to card as it scrolls. Known traps are listed in [`docs/elm-iced-architecture-report.md`](docs/elm-iced-architecture-report.md), section "iced 0.14 gotchas".
- **Repeating grid geometry lives on whole physical pixels.** Cell size, gap, stride and the column fit are computed in whole physical pixels at the window scale, from the one geometry that the render, hit testing and scroll anchors all read. Tests sweep fractional scales, including one with no exact `f32` value.
- **A geometry change keeps a visible focused card visible.** Every path that changes the grid's geometry (column count, viewport height, thumbnail size) keeps a focused card that was in view before the change in view after it. Visibility is judged against the geometry the grid will actually have, which can arrive in a later viewport report than the change itself. Each such path has a test.

## Culling state

- **Hiding never changes culling state.** Filters, burst collapse and sorting change what is on screen, not the selection: a hidden file keeps its tag, rating and color label. Only focus follows visibility.
- **An action and its displayed state cover the whole logical unit.** A command on a file applies to everything it stands for (the members of a collapsed burst, a hidden paired file), resolved through the shared group fan-out, and the state a representative shows reflects the whole unit, partial state included.
- **"All" covers frames still arriving.** The media view grows while a scan streams frames in. A command that applies to every frame (see *Arrivals window* in the glossary), and every index derived from the view (bursts, sort position), covers frames that arrive after it ran, not a snapshot taken when it ran.

## Testing

- **Unit tests live in an inline `#[cfg(test)] mod tests`** next to the code they cover; integration tests live in `crates/ferrocull-core/tests/`.
- **Filesystem tests use real files.** Build fixtures with `tempfile::tempdir()` and write real files into it rather than mocking the filesystem.

## Maintaining this file

A defect class enters this file only when it appeared in a review finding the author fixed, a fix commit, a cleanup that removed it across the codebase, or a solution record in `docs/solutions/`, and no check covers it. State it as a condition that stays true without naming volatile numbers or symbols, and put it in the group for its area. When a check starts enforcing a rule, or the code it guards is gone, retire the rule. A change that establishes or retires a rule updates this file in the same pull request.
