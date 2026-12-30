# Coding standards

The rules code in this repository follows. Code review checks every change against them. Anything clippy, rustfmt, rustdoc or CI already enforces (see `Cargo.toml`'s lint tables, the `clippy.toml` files and `.github/workflows/ci.yml`) is left out: the check is the rule.

## Modeling state

- **Enum variants encode state.** Do not pair an enum or an `Option` with a separate flag, sentinel value or shared `None` that the reader has to combine to know the state. Give each state its own variant.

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
- **Bound the memory and time spent on one file.** Sizes, dimensions and counts read from a media file or its metadata are checked against a limit before anything is allocated or repeated for them, and going over one is a returned error that names the value or the limit. A limit sits well above any real file, and its comment says where it comes from. Parts of a file that can point at the same bytes, such as tables and strips, are counted as often as they are read. The check has to agree with the decoder it protects: it uses the decoder's own parser or follows its source, and counts what the decoder reads and unpacks, not what the file declares. Its tests hold unusual files that are valid as well as ones over the limit. A cap that only narrows a search for a usable candidate (the RAW preview scanner's header steps, kept spans and open SOIs) is exempt: it drops the excess silently, and the search returns its own error when nothing usable is left. So is one on data that has no part in the result, such as a color profile the app does not apply, and how far into a file EXIF is looked for, as a file without any is still a photo. Memory that parallel decodes take together has a shared limit.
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

- **Vocabulary and shortcuts match Photo Mechanic.** User-facing terms come from [`CONCEPTS.md`](CONCEPTS.md); the rationale is in [Photo Mechanic vocabulary and shortcuts](docs/solutions/conventions/photo-mechanic-vocabulary-and-shortcuts.md).
- **The keyboard reaches a button.** A button in the toolbar, the status bar, a menu or a dialog is a `kit` constructor that ends in `stop`, so Tab reaches it. The Tab walk tests see only buttons that have a stop, so none of them fails on a button built without one: add a new button to the walk test of its surface.
- **A shortcut names its exact modifiers.** A chord that is not bound does nothing: it never falls back to the bare key or to another chord. Only Esc works with any modifier held. A shortcut matched by the character it types ignores Shift, and AltGr where that typed it.
- **A state change that is ready now is applied now.** It is never handed back as a message for a later update: iced handles every message that waits before any that a task publishes, so a key pressed meanwhile would act on the old state, and a mark would land on the wrong photograph. A task carries only work that has to run elsewhere, and a test of the order handles messages together the way iced does.
- **Do not assume iced delivers an event or keeps a widget.** Behavior that depends on a widget staying in the tree or receiving an event (a zero-size probe, a click under an overlay, hover enter and exit on a card in the virtualized grid) is checked in a test or the running app. iced drops zero-size children, an `opaque` layer captures every press beneath it, and the virtualized grid hands widget state from card to card as it scrolls. Known traps are listed in [`docs/elm-iced-architecture-report.md`](docs/elm-iced-architecture-report.md), section "iced 0.14 gotchas".
- **Text in a control takes its color from the control's style.** A color set on the text itself wins over the style iced picks for hover and press, so the label keeps a color that may not read on the new fill. A label that needs its own color at rest gets it from the control's style function, where the contrast tests see every state.
- **Repeating grid geometry lives on whole physical pixels.** Cell size, gap, stride and the column fit are computed in whole physical pixels at the window scale, from the one geometry that the render, hit testing and scroll anchors all read. Tests sweep fractional scales, including one with no exact `f32` value.
- **A geometry change keeps a visible focused card visible.** Every path that changes the grid's geometry (column count, viewport height, thumbnail size) keeps a focused card that was in view before the change in view after it. Visibility is judged against the geometry the grid will actually have, which can arrive in a later viewport report than the change itself. Each such path has a test.
- **A click can name something that is no longer shown.** iced builds a click from the view it drew last and handles it after the messages already waiting, which can hide a card, split its burst or remove a row. The handler of a message that carries an index, a path or a key from a drawn card or row checks that it still stands for what was clicked, and does nothing when it does not. A test handles the change and then the click.

## Culling state

- **Hiding never changes culling state.** Filters, burst collapse and sorting change what is on screen, not the selection: a hidden file keeps its tag, rating and color label. Only focus follows visibility.
- **An action and its displayed state cover the whole logical unit.** A command on a file applies to everything it stands for (the members of a collapsed burst, a hidden paired file), resolved through the shared group fan-out, and the state a representative shows reflects the whole unit, partial state included.
- **"All" covers frames still arriving.** The media view grows while a scan streams frames in. Tag all, Untag all and every index derived from the view (bursts, sort position) cover frames that arrive after they ran, not only a snapshot taken when they ran. The active filter does not narrow which arrivals the two commands cover; which loaded frames each one covers is under *Selection* in [`CONCEPTS.md`](CONCEPTS.md).

## Testing

- **Unit tests live in an inline `#[cfg(test)] mod tests`** next to the code they cover; integration tests live in `crates/ferrocull-core/tests/`.
- **Filesystem tests use real files.** Build fixtures with `tempfile::tempdir()` and write real files into it rather than mocking the filesystem.

## Maintaining this file

A defect class enters this file only when it appeared in a review finding the author fixed, a fix commit, a cleanup that removed it across the codebase, or a solution record in `docs/solutions/`, and no check covers it. State it as a condition that stays true without naming volatile numbers or symbols, and put it in the group for its area. A style preference with no defect behind it (naming, idiom choice, comment wording, formatting) is not a rule here. When a check starts enforcing a rule, or the code it guards is gone, retire the rule. A change that establishes or retires a rule updates this file in the same pull request.
