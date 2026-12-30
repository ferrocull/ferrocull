# Elm Architecture and Iced Best Practices

Architectural guidance for Ferrocull's iced UI. The UI follows The Elm Architecture (TEA): a single state model, messages as pure data describing what happened, a pure `update` that returns side effects as `Task`s, and a `view` derived from state. State in one place and effects returned as values keep the UI testable without a window and every state change traceable to a message; I/O inside `update`, or state kept in widgets the app cannot see, breaks both.

**Iced version.** This doc describes iced 0.14 (trust `Cargo.toml` over this line if they diverge). Iced's API broke sharply across versions: `Command` became `Task` in 0.13, and the `Sandbox`/`Application` traits were replaced by the functional `iced::application(...)` builder. Most tutorial code in circulation — including LLM training data — predates this; when in doubt, check docs.rs for the pinned version rather than remembered patterns.

**Scope.** TEA governs the UI crate. The core data model follows data-oriented design ([data-oriented-design.md](data-oriented-design.md)), and the two compose rather than conflict: `update` mutating app state is TEA-correct, not a DOD violation.

## 1. State Structure

### Flat state is the decision for this app

Ferrocull is a single-screen app with cross-cutting concerns — filters, ratings, sources, burst grouping all feed one shared sorted view. Keep state flat on the top-level struct. The arguments for nesting don't survive contact with reality:

1. **Cross-cutting state resists splitting.** If `rebuild_sorted_view()` needs filter, rating, source, and grouping state, those fields must be accessible together. Sub-structs mean either passing them all as arguments (pointless indirection) or reaching into children from the parent (leaky abstraction).
2. **Grouping by view creates arbitrary boundaries.** Does `ascending` belong to `FilterState` or `GridState`? The question has no good answer because the fields are cross-cutting.
3. **"Organization" is not a type-level concern.** `self.filters.hide_rejected` over `self.hide_rejected` encodes no invariant and prevents no bugs — it's namespacing for aesthetics.

Real-world validation: the official [Elm guide](https://guide.elm-lang.org/webapps/structure) advises "keep growing those modules longer and longer" rather than splitting preemptively, and NoRedInk (one of the largest production Elm codebases, ~212k lines) nests a child Model/Msg only for genuinely stateful components, keeping stateless ones as plain view functions.

### Making impossible states impossible ≠ splitting state

Richard Feldman's "Making Impossible States Impossible" is about **type design**, not state organization. When a group of fields is only meaningful during a specific UI mode and having some-but-not-all set is invalid, wrap them:

```rust
// Before: fields that are meaningless outside compare mode,
// invalid combinations representable
compare_left: Option<usize>,
compare_right: Option<usize>,
compare_zoom: f32,

// After: None = not comparing, period
compare: Option<CompareState>,
```

The state still lives on the top-level struct; you're reducing the type's cardinality to valid states only. Do **not** apply this to always-present fields that merely relate to the same feature — wrapping `filter_mode`, `sort_key`, `ascending` into a `FilterConfig` encodes no new invariant.

### Narrowing update helpers

Manage large flat state with helpers that borrow only the fields they need, not `&mut self`:

```rust
fn apply_sort(items: &mut [MediaId], key: SortKey, ascending: bool) { ... }
// from update:
apply_sort(&mut self.sorted_view, self.sort_key, self.ascending);
```

This gives isolation (narrow bug surface, testable) without nesting's costs (wiring boilerplate, sync problems, artificial boundaries).

### Message design

- Messages describe **what happened** (`ButtonPressed`, `DataLoaded(items)`), not what to do (`LoadData`).
- Keep message payloads minimal — the data `update` needs, never a whole new state.
- Flat messages are fine up to roughly 30 variants. Beyond that, use **message-only decomposition**: nested message enums (`GridMessage`, `CompareMessage`) routed from the top, with state still flat. Full decomposition (nested state + messages) only for genuinely isolated components.
- Compose nested messages with `Element::map` / `Task::map`. `iced::Function::with()` partially applies binary enum constructors: `.map(Event::Item.with(path))` instead of `.map(move |e| Event::Item(path.clone(), e))`.

## 2. Side Effects: Task, Subscription, Sipper

| | `Task` | `Subscription` |
|---|---|---|
| Purpose | One-shot async operation | Continuous event stream |
| Lifecycle | Runs once, completes | Runs while `subscription()` returns it |
| Examples | File load, computation | Timer, window events, device watch |

Key `Task` constructors: `none()`, `done(value)`, `perform(future, mapper)`, `batch(tasks)`, `.chain(task)`. Subscriptions are recreated from state each cycle — return `Subscription::none()` to stop one.

**Sipper** (`sipper` feature): a stream + future hybrid for operations that report progress *and* produce a final result — `Task::sip(work, Message::Progress, Message::Done)`. Use for ingest-style long operations with progress bars.

Never block in `update` and never do I/O in `update` or `view` — return a `Task` and let the runtime feed the result back as a message.

## 3. Derived Data and Performance

**Default: compute derived values in `view()`.** One source of truth, no cache-invalidation bugs, and the widget-diffing step is cheap. Profiling Elm apps consistently shows better data structures and model-side caches have negligible impact — the only optimization that reliably matters is reducing rebuild work via `lazy`.

**`lazy` widget** (`lazy` feature): rebuilds its contents only when the (hashed) dependency changes. Place it at natural visual boundaries (header, sidebar, main content) and around long, stable lists. Higher placement avoids more work but risks over-caching; the widget's own overhead is minimal either way. Don't define closures inside a `lazy` body that defeat its caching.

**Cache in the model only after profiling** shows a specific computation is a bottleneck and `lazy` didn't solve it. Same for incremental updates vs full recomputation: prefer recomputing (simpler, fewer bugs) unless datasets are large (10k+ items) and profiling says otherwise.

Fine in `view()`: iteration, filtering, formatting, conditional rendering. Never in `view()`: I/O, state mutation, heavy computation outside `lazy`.

## 4. Anti-Patterns

- **Duplicated/derived state in the model** (`item_count` next to `items`) — compute it in view.
- **Component-owned state for things that only need view functions** — Feldman's "Scaling Elm Apps" point: wiring a mini-TEA (own model/message/update) through every self-contained piece is a JS-component habit that produces overcomplicated Elm code bloated with unnecessary wiring.
- **Remote data as `loading: bool` + empty `Vec`** — use an enum (`Loading` / `Loaded(items)` / `Error(e)`) so impossible states are unrepresentable.
- **Messages that carry an entire new model**, or one message variant per form field — group related updates (`UserFormUpdated(field, value)`).

### Module organization

**Don't split one abstraction across layer files.** A single app split into `model.rs` / `update.rs` / `view.rs` / `messages.rs` creates boundaries that encapsulate nothing — every task opens all four files. hecrj (iced maintainer, [Discussion #1572](https://github.com/iced-rs/iced/discussions/1572)): "Every module in Rust is like a small library. It makes no sense to have a module that only exposes an incomplete abstraction!"

**Feature-aligned sub-modules are a different thing, and fine** — a message enum covering one feature, a view function rendering one region, an update helper for one mode are each complete sub-abstractions, wherever they live. In a flat-state app, view and update functions need the app struct, so pure per-feature modules can create circular dependencies with the root; grouping complete sub-abstractions under layer or root directories is a legitimate answer to Rust's visibility rules, not layer-splitting. Follow the layout the codebase already uses rather than any tree sketched in a doc.

**The real test:** how many modules must you jump between for one task? 2–3 (message enum + view function + update arm) is fine; 6+ means the organization is wrong.

(Pure per-feature modules — `pages/home.rs` owning its state + update + view — work only in multi-page apps with isolated per-page state. Ferrocull is single-screen; that pattern doesn't apply.)

## 5. iced 0.14 gotchas

- **Zero-size children vanish.** `column!`/`row!` skip a child whose width or height is `Length::Fixed(0.0)`: no state, no layout, no events, and one fewer spacing gap. A zero-size probe uses `Shrink` (`Space::new().width(Fill)`).
- **A scrollable report after a reflow is not user intent.** `on_scroll` stays silent while the content fits its viewport, so reports arrive late and bundled; on a reflow iced clamps the offset against the new content before reporting. A position that must survive a reflow is a persisted row ordinal (`grid_anchor`, `scroll_reaction`).
- **`opaque` swallows every press beneath it.** It captures any button press within its bounds, and `mouse_area` returns early on a captured event, so nothing under an `opaque` layer receives clicks. Use it for modals, where capturing is the point; a decorative overlay is a plain styled container (#32).
- **Events that arrive together all meet the same view.** iced hands every waiting event to the widgets before it handles the first message or focus operation. An Enter that arrives with a Tab or an Escape therefore reaches the control that was about to lose the keys. While the controls are in play a view answers one press (`one_press`): later keys are captured, on a dialog presses of the pointer too, and the press calls `invalidate_widgets`, because iced otherwise builds the view again only for a message.
- **A subscription hears of an event a turn late.** What a widget publishes is handled in the turn of its event, but the same event reaches a subscription through a channel and comes back in a later turn. A key read by `keyboard::listen` is therefore overtaken by a click made after it. The keys the widgets leave alone are published by a gate at the root of the view (`offer_keys`), so every press arrives in the order it was made. An open overlay still sees all the events of a turn before the tree beneath it sees the first. An open menu therefore offers its own keys, or the press that closes it would overtake them.
- **Widgets keep the keys under a layer that captures the press.** A text field gives up its focus when it sees a press elsewhere, but a `stack` stops at the layer that captures the press, and an open overlay keeps it from the whole tree. Left presses and touches, the ones a text field answers, therefore take the keys from everything at the root and on each menu, before they travel on (`one_press`). One that follows a key the controls answered in the same turn takes them from the bars by a message instead, and inside an open menu takes none. A layer stops no keys either: whatever covers the grid takes them from the controls beneath as it opens.
- **Per-widget hover state does not survive the virtualized grid.** `mouse_area` publishes enter and exit in widget tree order, so a fast jump to an earlier card yields "enter new" before "exit old". And iced diffs widget state by tree position, so each shift of the row window hands every card another card's hover state: a card under a resting cursor inherits "already hovered" and never publishes an enter. Derive hover from the cursor position instead, hit-tested against the row model on every event (`hover_tracker`, `thumbnails::item_at`) (#77).
- **`crisp` snaps in physical pixels.** Each quad and image rounds to the device grid after the scale factor, so fractional or whole-logical-pixel geometry drifts by a pixel at some widths and scales. Keep repeating geometry on whole physical pixels (`grid_metrics`).
- **An embedded scrollbar can toggle on every layout.** With `Scrollbar::spacing` set, `scrollable` insets its content only while it overflows, and decides that from the previous layout's rail. Content whose height grows with its width then has no settled layout near an exact fit: wide, it overflows and the rail appears; inset, it fits and the rail leaves. Leave `spacing` unset and pad the content for the rail at all times (`thumbnail_grid`).

## Sources

- [The Elm Architecture](https://guide.elm-lang.org/architecture/) · [Html.lazy optimization](https://guide.elm-lang.org/optimization/lazy.html)
- [Iced architecture](https://book.iced.rs/architecture.html) · [Task](https://docs.rs/iced/latest/iced/struct.Task.html) · [Subscription](https://docs.rs/iced/latest/iced/struct.Subscription.html) · [Lazy](https://docs.rs/iced/latest/iced/widget/struct.Lazy.html)
- [Iced todos example](https://github.com/iced-rs/iced/blob/master/examples/todos/src/main.rs) — nested `TaskMessage` (message-only decomposition)
- [Iced Discussion #1572](https://github.com/iced-rs/iced/discussions/1572) — maintainer guidance on module organization
- [Elm Radio: Performance](https://elm-radio.com/episode/performance/) · [Scaling Elm Apps](https://elm-radio.com/episode/scaling-elm-apps/) · [Impossible States](https://elm-radio.com/episode/impossible-states/)
- [Elm guide: Structure](https://guide.elm-lang.org/webapps/structure) — "keep growing those modules longer and longer"
- [Elm at NoRedInk](https://juliu.is/elm-at-noredink/) — nesting reserved for stateful children in a ~212k-line codebase
- [Halloy IRC client](https://github.com/squidowl/halloy) — prominent real-world iced application
