---
title: "feat: Reach toolbar, menu and dialog controls by keyboard"
type: feat
date: 2026-12-29
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
---

# feat: Reach toolbar, menu and dialog controls by keyboard

## Goal Capsule

- **Objective:** A photographer opens and changes the View menu, the Filter menu, the toolbar filters and every Settings control without touching the pointer, and always sees which control the keys will act on.
- **Means:** iced's own focus operations over a tab-stop wrapper around the kit's buttons (KTD1, KTD3).
- **Authority:** Requirements, then Key Technical Decisions, then units. `CODING_STANDARDS.md` and `DESIGN.md` govern what the plan leaves open.
- **Stop conditions:** stop and report when a focus operation cannot reach a stop inside an open menu or dialog in the running app, or when one key press both presses a control and acts on a photograph.
- **Execution profile:** one PR from branch `feat/keyboard-controls`, one commit per unit. The PR stays unmerged. The session that asked for it runs the whole test suite.

## Product Contract

### Summary

Tab and Shift+Tab walk the toolbar's controls from the grid, and Space or Enter presses the one that has the keys. In an open menu or dialog the same keys and the arrows walk that surface alone. The control with the keys shows a ring. In the toolbar line the photographs keep the keyboard: any other key gives the control up and acts as it does today.

### Problem Frame

`PRODUCT.md` requires every action to be reachable without a mouse. The View menu, the Filter menu, the filters in the toolbar line and every Settings control answer the pointer only, which GitHub issue 153 of `ferrocull/ferrocull` records. Ctrl+, opens Settings, where every key but Escape is then ignored, and an open menu swallows every key but Escape. iced 0.14 gives buttons no keyboard focus.

### Requirements

**Reaching a control**
- R1. In the grid, Tab moves to the next control of the toolbar line and Shift+Tab to the previous one, in reading order, with the status bar's failed-ingest button last while there is one. From a text field of a side panel, Tab leaves the panel and starts there. Past either end no control has the keys, and the next press starts again.
- R2. In an open menu or dialog, Tab, Shift+Tab and the bare arrows move among that surface's controls only: Right and Down go on, Left and Up go back. No control of the surface has the keys when it opens, so Enter on the button that opened a menu closes it again.
- R3. Bare Space or Enter presses the control that has the keys, once per press however long the key is held.
- R4. A disabled control is skipped, and a control that becomes disabled gives up the keys.
- R5. The controls reached are every control of the toolbar line, of the View and Filter menus and of Settings, the close button of each dialog, and the button that opens the failed-ingest dialog with Retry in it.

**The photographs keep the keyboard**
- R6. While a control of the toolbar line has the keys, Escape takes them away and leaves the photograph's Focus where it is.
- R7. There, any other key except Tab and a modifier key on its own takes them away, then does what it does today.
- R8. An open menu or dialog still lets no key reach the photographs, and Escape still closes it. A menu opened from the keyboard leaves its button with the keys when it closes.
- R9. Tab in the preview and in compare does what it does today.

**Pointer and dialogs**
- R10. A left press or a touch takes the keys from every control and gives them to none, and a pressed text field takes them itself. The button of an open menu is the one exception (KTD4), unless the press arrives together with the key that opened the menu.
- R11. Opening a dialog, the preview or compare takes the keys from every control and text field beneath it.

**Showing it**
- R12. The control with the keys shows a 2px ring inside its bounds, so no layout moves. The ring reads at 3:1 or more on every fill it can lie on, in both themes.
- R13. A menu's button shows no ring while its menu is open, because Space and Enter then go to the menu's own control first.
- R14. The shortcuts dialog lists these keys in a "Controls" group, and no user-facing text calls this "focus", which `CONCEPTS.md` keeps for the photograph.

### Acceptance Examples

- AE1. **Covers R1, R3, R7.** Given a focused photograph and a toolbar showing every filter, Tab until rating 3 has the ring, then Enter: the rating filter is on. Then Right: the next photograph has the Focus, no control has a ring, and Space opens the preview.
- AE2. **Covers R2, R8, R13.** Given the ring on View, Enter opens the menu and the ring leaves View. Down rings the first sort order, Enter sorts, Escape closes the menu, and the ring is back on View.
- AE3. **Covers R2, R11.** Given the ring on the toolbar's Settings button, Enter opens Settings. A second Enter does nothing. Tab then rings the dialog's close button, and no number of Tabs reaches the toolbar.

### Scope Boundaries

- No new chord opens a menu or sets a filter: Photo Mechanic has none for them, and its list leaves too few free.
- Deferred to follow-up work: the controls of the Sources and Ingest panels, their text fields included (Tab into a field scrolled out of sight would type culling keys into a file name pattern), the thumbnail size slider, the two buttons of an empty grid, giving the keys back to the control that opened a dialog, and scrolling a control into view when it gets the keys.

### Sources

- iced 0.14 as read in the cargo registry. `iced_core`: `widget/operation/focusable.rs`, and `scope` in `widget/operation.rs`. `iced_runtime` `user_interface.rs`: `operate` visits the root then the open overlay, and a press the overlay captures never reaches the root. `iced_widget` `stack.rs`: `update` goes top layer first and returns at the first capture. `iced_winit` `lib.rs`: `update` runs a task's ready actions before the redraw request.
- Photo Mechanic's shortcut list, read 2026-12-29: Tab appears once, for the active pane of the preview's 2-up mode. On the contact sheet Space previews and Return renames, and nothing opens a sort, filter or view menu.

## Planning Contract

### Key Technical Decisions

- KTD1. **A `TabStop` widget around a kit `Button`, driven by iced's focus operations.** It reports itself through `Operation::focusable` while it has a message, so `focus_next`, `focus_previous` and `unfocus` treat it like a text field and the order is the view tree's. It is handed the message because `Button` keeps its own private. Rejected: one shortcut per control, since about 40 controls would each need a chord free in Photo Mechanic's list, and a focus model owned by the app, which would repeat the view tree and drift from it.
- KTD2. **Two key behaviours, chosen where the stop is built.** A stop in the toolbar line yields as R6 and R7 say. A stop in a menu or dialog holds and leaves Escape and the arrows to the app. A menu's button holds while its menu is open, or it would take the Escape that closes the menu. `file_types`, `rating_filter`, `label_filter` and `new_only` in `views/toolbar.rs` serve both the line and the Filter menu, so they take the behaviour as a parameter.
- KTD3. **`dispatch` asks `step` whether a key press moves the ring, and answers it with the operation.** It returns `iced::advanced::widget::operate` over `focus_next` or `focus_previous`, inside `operation::scope` with the container id of the open dialog or menu, and of the area between the side panels in the grid. The operation comes straight from `update`: iced then runs it on the rebuilt view before it asks for the redraw.
- KTD4. **A left press or a touch clears the stops where presses enter.** One gate around the root of `window::view` and one around each menu surface (`one_press`) run `focusable::unfocus` over what they wrap, inside their own `update`, before they pass the press on, and ask for a redraw. A press that arrives together with a key the controls answered releases the bars by a message instead, and inside an open menu releases nothing. The same widget around the side panels does so for Tab, so a field gives the keys up before the step reaches the toolbar. A message would arrive after the press and unfocus the text field the press had just focused. The second gate exists because an open menu's overlay captures every press before the root sees it, and for the same reason the menu's button keeps the keys.
- KTD5. **`update` returns `unfocus` whenever a dialog, the preview or compare opens.** `opaque` stops presses, not keys, so a stop left with the keys under the scrim would answer Enter.
- KTD6. **The kit owns the ring.** One kit constructor turns a button into a stop with the focus token and the control radius. A choice takes the inner radius, and the amber button takes `colors::ON_ACCENT`, since the dark theme's focus color reads at 2.4:1 on amber.
- KTD7. **`key_message` drops repeats of Space, Enter and Escape.** The stop that took the press can be gone when the first repeat comes (the close button), and the repeat would open the preview or clear the photograph's Focus. `offer_keys`, at the root of the view and on an open menu, sends the keys and modifier changes no widget took: a subscription brings them a turn after what the pointer publishes.
- KTD8. **The toolbar line always has four children:** the Sources toggle with the filters that fit, the space, View, and the trailing buttons. Opening a panel changes which filters fit, and iced matches widget state by position, so the toggle that was pressed would lose the keys.

### Risks

- **Focus follows tree position.** iced keeps widget state by position, so a stop can lose the keys or hand them to its neighbour when the line changes shape. U2 tests the two toolbar toggles, whose buttons change shape when pressed.
- **Shift+Tab's key.** X11 has a keysym of its own for it, which winit maps to Tab. Check it in the running app.
- **A stop scrolled out of view.** Menus and Settings scroll in a short window, and nothing scrolls a stop into view. Check at the smallest window, and report any stop that can get the keys unseen.

## Implementation Units

### U1. Tab stop, ring and test harness

- **Goal:** a kit button can hold the keys, show it and answer them, with no view changed yet.
- **Requirements:** R3, R4, R6, R7, R10, R12, R13.
- **Files:** `crates/ferrocull-ui/src/widgets/tab_stop.rs` (new), `widgets.rs`, `widgets/event_gate.rs`, `kit.rs`, `theme.rs`, `headless.rs`.
- **Approach:** build `TabStop` as KTD1, KTD2 and KTD6 say. It sets `on_press_maybe` itself, gives up the keys in `diff` when its message is gone, draws the ring after its content unless told not to (R13), and asks for a redraw when a key changes its state. `EventGate` gains the press gate of KTD4. The `kit.rs` header and the `focus` token's comment stop saying that buttons have no focus. `headless.rs` gains a helper that drives operations and key events through `iced_runtime::UserInterface`, already a dev-dependency, and follows `Outcome::Chain` as iced's runtime does, so tests get iced's overlay-first routing instead of a copy of it.
- **Test scenarios:**
  - Three stops, the middle one without a message: `focus_next` gives the keys to the first, the third, none, then the first again, and `focus_previous` from none takes the last.
  - Enter and Space on the stop with the keys publish its message once and are captured. A repeat is captured and publishes nothing. With a modifier held nothing is published.
  - A yielding stop: Right takes the keys and is not captured, Escape takes them and is captured, Shift alone and Tab leave them. A holding stop keeps them on Right and on Escape and captures neither.
  - A stop rebuilt without its message no longer has the keys.
  - Through the gate, a press on empty space clears a stop, a press on a text field leaves that field focused, and a press an `opaque` layer above captures still clears the stop beneath.
  - Drawn with the keys, a stop has the ring color on the two pixels inside its edge and not on the third, and has the size of its bare button. Without them it draws as the bare button.
  - Both themes read 3:1 or more for focus on control, hover, pressed, selected, well, floating and floating hover, and for the amber button's ring on amber.
- **Verification:** `cargo test -p ferrocull-ui tab_stop` and `theme` pass, and the app behaves as before.

### U2. Stops in the toolbar, the menus and the dialogs

- **Goal:** every control of R5 is a stop, and each surface can be walked on its own.
- **Requirements:** R2, R4, R5, R8, R10, R13.
- **Dependencies:** U1.
- **Files:** `crates/ferrocull-ui/src/views/toolbar.rs`, `views/settings.rs`, `app/window.rs`.
- **Approach:** build each button of R5 through the kit's stop, yielding in the line and holding elsewhere (KTD2). Give the menu surface's container and the dialog card's container an id, as `GRID_SCROLLABLE_ID` does for the grid. Wrap each menu surface in the press gate. In `app/window.rs` change these places only, since other work is under way there: the ids of the dialog and of the area between the panels, the close button in `dialog_header`, Retry, the failed-ingest button, the gate around the side panels, and the gate around the root stack, which stays the root's one fixed shape.
- **Test scenarios:**
  - Walking the line with `focus_next` and Enter collects the whole expected list in order for each `Fit`. For `Fit::All` that is the Sources toggle, 4 file types, 6 ratings, 8 labels, New only, View, Settings and the Ingest toggle.
  - With the View menu open, a walk scoped to its id collects 3 sort orders, 2 directions and the toggles, Expand bursts only while bursts are grouped, and no toolbar message.
  - The Filter menu at both narrow fits collects its filters, and Clear Filters last when one is on.
  - Settings collects close, 3 themes, Reduce motion, 2 resolutions and Browse. A pending change adds its two answers, and Apply is skipped while a scan runs. The failed-ingest dialog collects close and Retry, and skips Retry during an ingest.
  - A menu's button with its menu open leaves Escape uncaptured and draws no ring. With the menu closed, Right takes its keys.
  - Enter twice on the Sources toggle, and twice on the Ingest toggle, toggles twice, through the whole window at 1024 by 768 where opening the panel changes which filters fit.
    - Tab reaches the failed-ingest button and Enter opens its dialog.
- **Verification:** `cargo test -p ferrocull-ui toolbar`, `settings` and `window` pass, `no_control_is_cut_off_at_any_width` still checking every control. In the running app every wrapped control still answers the pointer and a press shows no ring.

### U3. Keys, dialog opening and docs

- **Goal:** the keys of R1 and R2 move the stops, and the docs say so.
- **Requirements:** R1, R2, R6 to R9, R11, R14.
- **Dependencies:** U2.
- **Files:** `crates/ferrocull-ui/src/app.rs`, `app/keys.rs`, `app/shortcuts.rs`, `DESIGN.md`, `CONCEPTS.md`.
- **Approach:** add `step` and its operation (KTD3). It gives a step for Tab, Shift+Tab and the bare arrows on a dialog or a menu, and for Tab and Shift+Tab in the grid, each with its exact modifiers. Return `unfocus` where `update` already sees a dialog appear (KTD5), and drop the repeats of KTD7. Add the "Controls" group. In `DESIGN.md` rewrite the States paragraph, the Focus color role and the toolbar's paragraph on menu keys. `CONCEPTS.md` gains one line under Focus that sets a tab stop apart from it.
- **Test scenarios:**
  - In the grid Tab steps forward and Shift+Tab back, and with any other modifier neither does anything. Tab does nothing in the preview, and compare still switches panes.
  - With a menu open, and with each dialog open, Tab, Shift+Tab and the four bare arrows step, Escape still closes, the shortcuts dialog also closes on the keys that open it, and every other key does nothing. `an_open_menu_swallows_every_key_but_escape` and `a_modal_swallows_every_key_but_its_own` change to say so.
  - Covers AE3. Through `update` and `window::view` in the harness: Settings opened by Enter on its toolbar button ignores a second Enter, Tab reaches dialog controls only, and Enter on Reduce motion flips it.
  - Covers AE1. Through the same harness: Tab to a rating filter and Enter turns it on, Right then moves the photograph's Focus and leaves no stop with the keys, and Escape on a stop keeps the Focus.
    - With a side panel's text field holding the keys, Enter opens the preview and the field no longer has them; Tab moves to the toolbar and the field no longer has them.
- **Verification:** `cargo test -p ferrocull-ui keys` and the harness tests pass, and AE1 to AE3 are seen in the running app.

## Verification Contract

- **Focused runs, by the implementing agent:** `cargo test -p ferrocull-ui <filter>` with the filters each unit names, plus `cargo fmt` and `cargo clippy --workspace --all-targets -- -D warnings` before each commit.
- **Gate:** the five commands of `CONTRIBUTING.md`, section "Before you push", on the finished branch before the PR opens.
- **Mutation check:** each unit's named tests fail with its change taken out, for example a stop that reports no focusable, or a step that drops its scope.
- **Running app:** drive it with the `gui-testing` skill before the commits of U2 and U3, with temporary XDG directories and generated images, scratch data under `~/.cache/ferrocull/`. Exercise AE1 to AE3 in both themes, Shift+Tab, a press in a side panel while a toolbar control has the ring, and the smallest window. Report what was exercised and what could not be.
- **In the PR:** screenshots of the ring on a toolbar filter, on a View menu entry and on a Settings control, one of them in the light theme. The description names the `DESIGN.md` rule it retires: keyboard focus showing on text fields only.

## Definition of Done

- R1 to R14 hold, AE1 to AE3 were seen in the running app, and each unit is one commit whose named tests fail without its change.
- Every button of R5 is built through the kit's stop, and no view draws a ring of its own.
- `app/window.rs` differs at the places U2 names only, and `views/delete.rs` not at all.
- `DESIGN.md`, `CONCEPTS.md`, the `kit.rs` header and the shortcuts dialog match what shipped, and code from abandoned attempts is out of the diff.
- The PR is open with its screenshots, unmerged, and its title and description follow the commit rules of `CONTRIBUTING.md`.
