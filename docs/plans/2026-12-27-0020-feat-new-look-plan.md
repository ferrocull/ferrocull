---
title: "feat: New look with sheets, captions and one control kit"
type: feat
date: 2026-12-27
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
---

# feat: New look with sheets, captions and one control kit

## Goal Capsule

- **Objective:** A photographer sees every photograph uncovered on a neutral ground, reads a frame's state from a caption under it, and meets panels and controls that look and respond the same way everywhere, in both themes.
- **Means:** rounded sheets on a neutral table, a caption per grid cell, one token set and one control kit (KD1, KTD1, KTD2).
- **Authority:** Key Decisions marked session-settled, then Requirements, then Key Technical Decisions, then units. The prototype is a reference only: this plan governs any disagreement.
- **Stop conditions:** stop and report when a session-settled decision cannot hold in the running app, or when the grid geometry tests cannot pass at a fractional scale.
- **Execution profile:** one PR from branch `feat/new-look`, one commit per unit, each commit green on the gate. The implementing agent opens the PR with the screenshots the Verification Contract lists.

## Product Contract

### Summary

Ferrocull gets a new visual style. Sources, the filter bar, CONFIG and the status bar become rounded sheets on a neutral table, separated by 8 px gaps. Grid photographs carry no overlay: a 22 px caption under each one holds the file name and every mark. All controls come from one kit with rest, hover, pressed and disabled states. Preview and compare take the same surfaces, and their marks move off the photograph into a file name chip.

### Problem Frame

Today panels are square boxes with 1 px borders, amber marks selection, focus, progress and primary actions alike, and badges and washes sit on the photograph being judged. Controls are styled per call site: iced's default checkbox, pick list and text input sit next to custom pills, and tooltips have no background. The filter bar is a single row that cannot shrink with the window.

### Key Decisions

- KD1. **Panels and controls from look A (Sheets), captions from look B.** (session-settled: user-approved, chosen over look C with hairlines, state tabs and faded rejects, over A's outlines and badges on the photograph, and over B's underlined words as controls: gaps separate panels most clearly, captions keep photographs clean and tagged frames easy to spot). Governs R4, R7, R14, R18 to R21.
- KD2. **The new look ships before the other pieces.** (session-settled: user-approved, chosen over starting with the ingest flow, keyboard reach or the burst duel: later pieces are built from this style). Governs Scope Boundaries.
- KD3. **Build the real app now.** (session-settled: user-directed, chosen over prototyping the A and B mix first: the user iterates on the running app). Governs the Verification Contract.
- KD4. **The pass covers borders, corners, surfaces, button states and panel separation.** (session-settled: user-directed, chosen over the narrower control-kit idea: polishing the new style matters to the user). Governs R1 to R12.

### Requirements

**Surfaces and colour**
- R1. Each theme uses exactly the colour roles of the Tokens table. Every text pair reads at least 4.5:1, every mark and focus pair at least 3:1, and tests enforce both.
- R2. Amber appears only on the tagged caption or chip fill, the partial tag outline and check, the Tagged mark in the status bar, the Ingest and Retry failed buttons, and ingest progress. Everything else that is amber today turns neutral.
- R3. Radii are 10 (sheet), 6 (control), 4 (inner), 3 (small marks). Buttons, drop-downs, text fields and on/offs are 26 px high, primary buttons 28 px, list rows 24 px, and choice items 22 px inside their track. Gaps between surfaces are 8 px.

**Controls**
- R4. Every control is built by the kit and shows rest, hover, pressed and disabled as the Control states table says. A selected control also answers hover and press.
- R5. A focused text field shows a focus-blue border. No button and no drop-down shows a focus state.
- R6. Tooltips sit on a floating surface. Scrollbars are a thin neutral scroller with no rail.

**Window**
- R7. The table fills the window with 8 px padding. Sources, the filter bar, CONFIG and the status bar are sheets. The grid lies directly on the table. No surface has a border and the status bar has no shadow.
- R8. The 8 px gap beside a panel is its splitter: nothing shows at rest, a 4 x 40 px grip shows on hover and drag, a click hides the panel, a drag resizes it.
- R9. A hidden panel leaves no strip. Two icon buttons in the filter bar, Sources at the left end and CONFIG at the right end, show and hide the panels.
- R10. The status bar is 40 px high and holds, in order: the counts with icons, the echo and progress, the thumbnail size slider, and `Ingest N`.
- R11. A modal keeps one shadow and the scrim. No hairline divides its content.
- R12. The filter bar wraps whole groups onto further lines. No control is cut off at any bar width from 440 px up. Expand is disabled while Bursts is off.

**Grid**
- R13. A cell is a square image area over a caption (planned as 3:2, changed once the user saw how small portraits came out). Every length of the cell is a whole physical pixel at the window scale, and the render, hit testing and scroll anchors read one geometry (`CODING_STANDARDS.md`, UI).
- R14. Nothing is drawn over a grid photograph. A photograph is fitted whole inside the image area. Double click, Space and Enter still open the preview.
- R15. The focused cell shows a 2 px focus-blue ring around the whole cell.
- R16. A date header is 26 px high: the date in semibold and the file count in secondary ink, with no background.
- R17. A focused card in view stays in view across every geometry change (`CODING_STANDARDS.md`, UI).

**Caption**
- R18. At rest a caption shows, left to right: rejected, tagged or partial, ingested icons; file name; burst control; `R+J`; label square; rating star with its number.
- R19. The caption fill states tagging and rejection as the Caption states table says.
- R20. On hover the five stars take the rating's place, and the burst control stays clickable when it fits.
- R21. A caption too narrow for everything drops marks by the priority of KTD6. No mark or name is ever cut in the middle.
- R22. A representative's caption states its whole group, partial state included (`CODING_STANDARDS.md`, Culling state).

**Preview and compare**
- R23. Preview and compare show the photograph on the table with sheet bars at 8 px gaps. The file name is a chip with the caption's fills and icons, always present, so nothing moves when a state changes.
- R24. In compare, each pane is headed by its label and chip. The active pane has a 2 px outline. H and V are a choice group, the scroll lock an on/off icon.
- R25. The info strip stays between the photograph and the bottom bar, in the two on-table inks.

**Docs**
- R26. `DESIGN.md` describes the shipped system, and the PR names each rule of the old `DESIGN.md` that changed.

### Acceptance Examples

- AE1 (covers R19). A frame both tagged and rejected shows the rejected fill #7A2B2B, white ink, the reject icon, then the tag check.
- AE2 (covers R19, R22). A collapsed burst with two of five frames tagged shows no fill, a 1 px amber outline and an amber check.
- AE3 (covers R20, R21). Hovering a collapsed burst in a 200 px cell shows the stars, the check and the burst control. Pressing the control toggles the burst and does not move focus.
- AE4 (covers R9). With Sources hidden, the grid starts 8 px from the window edge and the Sources button in the filter bar brings the panel back.
- AE5 (covers R12). In the default 1024 x 768 window with both panels open the filter bar is 442 px wide, takes two or more lines, and every control is whole.

### Scope Boundaries

- No change to shortcuts, messages, culling behaviour, persistence or `ferrocull-core`.
- No new motion and no new chords.
- No lint fence around iced's own constructors. U8 confirms with one search that no control is built outside `kit.rs`.
- Text sizes stay as they are today unless a unit names a size.

### Deferred to Follow-Up Work

- README screenshots in `assets/screenshots/` show the old UI and need real photographs.
- Keyboard focus on buttons and drop-downs (piece C, keyboard reach).
- CONFIG leaving the window (piece B), the burst duel (piece D), motion.
- A filter bar narrower than 440 px (both panels dragged wide in a small window).

### Sources

- Prototype, machine-local and best effort: `.context/compound-engineering/ce-prototype/2026-12-26-new-look`, files `decisions.md` and `01-main-window/screens/001-main-window.html` (look A for panels and controls, look B for captions). A missing prototype is not a blocker and this plan governs any disagreement.
- `DESIGN.md`, `CODING_STANDARDS.md`, `CONCEPTS.md`, `CONTRIBUTING.md`, `docs/elm-iced-architecture-report.md` section 5.
- Code read: `crates/ferrocull-ui/src/` files `theme.rs`, `styles.rs`, `icons.rs`, `app.rs` (from `view`), `app/grid.rs`, `widgets/splitter.rs`, `widgets/event_gate.rs`, and every file in `views/`.
- iced source read: `iced_widget-0.14.2` files `grid.rs`, `row.rs`, `button.rs`, `checkbox.rs`, `pick_list.rs`, `text_input.rs`, `scrollable.rs`, `helpers.rs`, and `iced-0.14.0/src/lib.rs`.

## Planning Contract

### Key Technical Decisions

- KTD1. **One `Tokens` value per theme.** `theme.rs` holds a dark and a light `Tokens` constant and `theme::tokens()` picks one from the cached `is_dark`. `dark_theme` and `light_theme` keep building the iced theme as the fallback, with `Palette.background` set to sheet and `Palette.text` to ink. Views stop calling `theme::palette()` and `Theme::extended_palette()`.
- KTD2. **Constructors in `kit.rs`, style functions in `styles.rs`.** A kit constructor returns the iced widget, already sized and styled, so a call site can still chain `on_press` or `width`. Style functions take the status and read `theme::tokens()`.
- KTD3. **On/off is a button holding a 14 px box and a label.** iced's `checkbox::Status` has `Active`, `Hovered` and `Disabled` only, so its checkbox cannot show a press. `button::Status` has `Active`, `Hovered`, `Pressed`, `Disabled` and iced buttons cannot take keyboard focus, which is why R5 shows no focus state on them.
- KTD4. **`CellGeometry { width, height, gap }`, computed in whole physical pixels.** `grid_metrics` computes each part as an integer count of physical pixels, sums the height, and divides by the scale once (Cell geometry table). `pitch` and `span` split into `col_pitch`, `row_pitch`, `col_span`, `row_span`. A second value, `CellParts { inset, image, caption_gap, caption_height }`, comes from the same function and is what the card renders from.
- KTD5. **The rendered row height comes from the card, not from iced's grid.** iced's `grid` defaults to `Sizing::AspectRatio(1.0)` and derives the cell height by a division. The section grid takes `.height(Shrink)` and each card a fixed `cell.height`, so iced uses the card height as the row height unchanged.
- KTD6. **The caption is laid out by a pure fit function.** Input: the caption's inner width, the marks that apply, the file name and `hovered`. Output: the marks to show and the file name form. All caption text is Plex Mono 11, whose advance is 0.6 em, so every width is known without a text measurer. Arithmetic is in integer tenths of a logical pixel (Caption widths table). The first admitted element, stars and file name included, costs its width; every later one costs its width plus a 6 px gap. The walk admits an element whose cost fits what is left, skips one that does not fit and goes on to the next. Priority at rest: rejected, tagged or partial, ingested, burst, rating, label, file name, `R+J`. Priority on hover: stars, rejected, tagged or partial, burst, ingested, label, file name, `R+J`. When the stars do not fit, the hovered caption is the rest caption. The file name takes the first form that fits: whole, then without its extension, then `…` plus the last n characters of the stem with n at least 4.
- KTD7. **Caption and chip share one state mapping.** `views/status.rs` keeps `Mark` and `marks`, and gains the function that maps marks to fill, ink and outline. The grid caption and the preview and compare chip both call it. `badge_row`, `marked`, `pill` and `FULLSCREEN_SIZE` go.
- KTD8. **The filter bar is `Row::wrap` over whole groups.** iced's `Wrapping` lays each child out against the full row width and starts a new line when the next child would pass it. A `Fill` child would therefore take a whole line, so the bar has none, and `divider()` and the `Fill` spacer go. Spacing is 10 px between groups and 6 px between lines.
- KTD9. **`Splitter` draws its own grip and tracks hover in its tree state.** iced 0.14 redraws a widget only on request, so the splitter stores whether the cursor is over it and calls `shell.request_redraw()` when that changes. The caller passes the grip colour. Click, drag threshold and messages are untouched.
- KTD10. **Each unit deletes what it orphans.** A unit removes every old style, constant, theme item and icon role whose last caller it takes away, because an unused item fails the gate. In U1 the kit and tokens have no caller yet, so they carry `#![expect(dead_code, reason = "...")]` or its item form, and the unit that gives the last one a caller removes it.
- KTD11. **The status bar centre is one row.** Today's centre is a column of up to five lines in a 52 px bar. At 40 px its items sit side by side with 12 px gaps, every text on one line (`Wrapping::None`). The readout on the left and the slider with `Ingest N` on the right take their own width; the centre is `Fill` and clips. Its order is ingest progress, failure link, echo or error, scan note, thumbnail progress, so the least important item is cut first.

### High-Level Technical Design

**Window**

```
table, 8 px padding
+---------+ +------------------------------------------+ +---------+
| Sources |8| [S][gear] filter groups, wrapping    [C] |8| CONFIG  |
|  sheet  | +------------------------------------------+ |  sheet  |
|         | 8                                          | |         |
|         | grid on the table (scrollbar gutter right) | |         |
+---------+ +------------------------------------------+ +---------+
8
+------------------------------------------------------------------+
| counts   echo and progress        size slider        Ingest N    |  40 px
+------------------------------------------------------------------+
```

The `8` columns are the splitters. A hidden panel removes its sheet and its splitter. Centre width is 818 px in a 1400 px window and 442 px in the default 1024 px window, with the default panel widths of 250 and 300.

**Tokens**

| Role | Dark | Light |
|---|---|---|
| table | #171717 | #CFCFCF |
| sheet | #2B2826 | #FAF8F5 |
| well | #1D1B19 | #E9E4DD |
| control | #3B3733 | #EEEAE4 |
| hover | #48433E | #E0DAD2 |
| pressed | #191715 | #CFC7BD |
| selected | #544E48 | #FFFFFF |
| floating | #36322E | #FFFFFF |
| control, hover on floating | #48433E, #57514B | #EEEAE4, #E0DAD2 |
| line | #80756A | #958777 |
| field | #1D1B19 | #FFFFFF |
| ink | #F0EBE5 | #2A2622 |
| ink secondary | #B3A28F | #6B5D4E |
| ink on table | #D6D1CB | #332D28 |
| ink secondary on table | #B3A28F | #5C4F42 |
| focus | #5A9BD9 | #2C5F98 |
| amber as ink | #D98E48 | #8A490C |
| red as ink (marks) | #E06060 | #A62C2C |
| error text | #F08080 | #A62C2C |
| warning text | #E5A853 | #7A5200 |
| success text | #5CB87A | #3F6B3A |

Shared by both themes: amber fill #D98E48, hover #E59E58, pressed #C67F3D, ink on amber #2A2622; danger fill #CB4747 with today's `DANGER_HOVER` and `DANGER_PRESSED`; rejected caption fill #7A2B2B with white ink. Selected-hover is the selected colour mixed 15% toward ink, per sRGB channel. Shadows: menus and tooltips `0 6px 20px` black at 0.4, modal card `0 8px 32px` black at 0.45, and in the light theme a selected choice item `0 1px 2px` rgba(42,38,34,0.25).

**Control states**

| Control | Rest | Hover | Pressed | Selected |
|---|---|---|---|---|
| standard button, padding 0 10 | control, ink | hover | pressed | |
| quiet button (0 8), icon button (26 x 26, glyph 14) | no fill, secondary ink | hover, ink | pressed, ink | selected fill, ink |
| primary, 28 high, 0 14, semibold | amber, ink on amber | amber hover | amber pressed | |
| danger, 0 12 | #CB4747, white | `DANGER_HOVER` | `DANGER_PRESSED` | |
| choice item, 22 high, radius 4, in a well track with 2 px padding and 1 px gaps | no fill, secondary ink | hover, ink | pressed, ink | selected, ink; hover is selected-hover; press is control |
| on/off, 0 7, gap 5 | no fill, secondary ink; box is field with 1 px line, radius 3 | hover, ink | pressed | ink; box filled with ink, check in the sheet colour |
| drop-down | field, 1 px line | hover fill, border secondary ink | pressed fill, border ink, also while open | menu: floating, selected row on the floating hover step |
| text field | field, 1 px line | border secondary ink | focused: border focus | |
| list row, 24 high | no fill; count in secondary ink | hover; count in ink | pressed | selected (light theme: the hover colour, since #FFFFFF does not show on the sheet); count in ink |
| remove button | icon button | glyph error text | glyph error text | |
| slider | rail 3 px in line; handle 12 px circle, secondary ink | handle ink | dragged: handle ink | |

Disabled, for every control: control fill and secondary ink, both at 0.5 alpha, no press. Section heading: semibold 13. Collapsible section header: a quiet row with a secondary-ink chevron. Progress: 3 px track in hover, bar in secondary ink, and the ingest bar in amber. Scrollbar: no rail fill, scroller grey at 0.5 alpha.

**Cell geometry** (`P(x)` is `floor(x * scale)` physical pixels; logical values are physical divided by scale)

| Part | Physical pixels | Scale 1.0, width 200 | Scale 1.25, width 200 | Scale 1.3, width 259 phys | Scale 2.0, width 200 |
|---|---|---|---|---|---|
| gap between cells | P(4) | 4 | 5 | 5 | 8 |
| inset (holds the 2 px focus ring) | P(4) | 4 | 5 | 5 | 8 |
| image width | width - 2 * inset | 192 | 240 | 249 | 384 |
| image height | floor(image width * 2 / 3) | 128 | 160 | 166 | 256 |
| space under the image | P(3) | 3 | 3 | 3 | 6 |
| caption | P(22) | 22 | 27 | 28 | 44 |
| cell height | 2 * inset + image height + space + caption | 161 | 200 | 207 | 322 |

Cell width stays `floor(exact * scale) / scale` with `exact = (available - 4 * (cols - 1)) / cols` and `cols = ceil((available + 4) / (nominal + 4))`. Content padding: 12 px top and bottom, 0 left, `SCROLLBAR_GUTTER` right. `row_starts`, `row_bounds`, `item_at`, `row_run_spacers`, `content_height` and `build_sections` use the row versions; `item_at` and `grid_width` use the column versions across.

**Caption states** (fill, ink and outline; the icons follow `status::marks`)

| Rejected | Tag | Fill | Ink | Outline |
|---|---|---|---|---|
| no | untagged | none | ink on table | none |
| no | tagged | #D98E48 | #2A2622 | none |
| no | partial | none | ink on table, check in amber as ink | 1 px amber as ink |
| yes | untagged | #7A2B2B | #FFFFFF | none |
| yes | tagged | #7A2B2B | #FFFFFF | none |
| yes | partial | #7A2B2B | #FFFFFF | 1 px #D98E48 |

The preview and compare chip uses the same table with `TagState::of_frame`, so it never shows the partial rows. An unfilled chip on a sheet takes ink instead of ink on table.

**Caption widths** (tenths of a logical pixel; the caption is 22 px high, radius 4, padding 0 6, gap 6)

| Slot | Width | Notes |
|---|---|---|
| inner width | `cell.width - 2 * inset - 12 px` | floored at 0 |
| state or ingested icon | 110 | glyph size 11 |
| file name | 66 per character | Plex Mono 11, `Wrapping::None`, fills the middle. When no form fits, the marks left and right of it are two rows with 6 px spacing, set in an outer row with zero spacing and a `Fill` space between them, so the space adds no gap the fit did not count |
| burst control | 190 + 66 per label character | quiet button, padding 0 3, radius 3, `burst::cell_label`; hover and press fills are the caption ink at 0.16 and 0.28 alpha |
| `R+J` | 198 | |
| label square | 100 | 10 px, radius 3, label hue, 1 px ring in the caption ink |
| rating | 196 | star 11, gap 2, one digit |
| stars | 630 | five stars of 11 with 2 px gaps, in the caption ink |

### Assumptions

Corrections and additions to the session's decisions, each checked against the code:

- **Secondary ink fails on the light table.** #6B5D4E on #CFCFCF reads about 4.1:1. The date header count and the info strip need a secondary tone there, so the Tokens table adds "ink secondary on table" (light #5C4F42, about 5.1:1). Planner-added.
- **Red as ink is a mark colour, but the code sets error text in danger ink** (`views/rename.rs`, `ingest_failures_overlay`, `status_bar`). #E06060 reads about 4.2:1 on the dark sheet and 3.6:1 on the floating card. The Tokens table adds "error text" (dark #F08080, about 4.9:1 on floating). Planner-added.
- **Warning and success text get a light-theme shade.** Today's gold and sage read about 2:1 on the light sheet. The Tokens table adds #7A5200 and #3F6B3A there. Planner-added.
- **Label hues alone read under 3:1 on the light table** (gold about 2.2:1), so the label square gets a 1 px ring in the caption ink.
- The pairs of the U1 test were computed for both themes and pass. The U1 test is the authority: a failing planner-added value is adjusted in lightness only and recorded in `DESIGN.md`.
- **Row density.** The session's "about 1.46 times more rows" ignores the caption and insets. The row pitch ratio is 1.20 at a 150 px cell, 1.28 at 224 px and 1.38 at 448 px. The portrait figure of about 44% of today's area holds.
- **Rejection is a rating value** (`rating == -1`), so a caption never shows both a reject icon and a star rating. "Every mark at once" has two maximal sets, and U5 tests both.
- **The settings gear** is not placed by the session. It follows the Sources button, as in the prototype.
- **Light theme, floating controls** keep the sheet's control and hover colours; the session gave only the dark step-up.
- **The status bar readout** becomes: `Showing V of T` when a filter hides files, else `T files`; then the check in amber as ink with `Tagged N`, also in amber as ink; then star, reject and undo counts with secondary-ink icons. With nothing scanned it stays the existing "No files scanned" line.
- **The date header count** reads `N files`, the word the status bar already uses.
- Verified as the session stated: `grid_metrics` and `nominal_for_columns` both hardcode `spacing::SM`; today's tooltips have no style; the bundled Bootstrap font has `layout-sidebar` and `layout-sidebar-reverse`; `status_bar` is 52 px with a shadow; iced's default window is 1024 x 768.
- **Fonts in headless tests** can be loaded through `iced::advanced::graphics::text::font_system()` with the byte constants of `fonts.rs` and `iced_fonts::BOOTSTRAP_FONT_BYTES`. Read from source, not compiled.

### Risks

- **No session-settled decision was found unworkable.** The nearest limit is KD1 at very narrow cells: marks drop out, and the fill still states tagging and rejection.
- **iced does not clip content to rounded corners.** Sheet content stays inside the sheet padding, and a scrollable inside a sheet keeps clear of the 10 px corners.
- **Fewer rows fit** than with the 3:2 image area first planned. That area showed portraits at about 44% of the size of landscapes.
- **Hover can hide the burst control.** Between 63 px and about 119 px of inner width the stars take the room, so a tagged collapsed burst loses its control while hovered. The keyboard toggle remains.
- **A file name with glyphs outside Plex Mono** can be wider than 0.6 em per character. The name's container clips at its edge.
- **Star targets are 11 px**, one less than today's 12.
- **The grid tests' numbers change** with the 4 px gap and the cell height. U4 rewrites them on a non-square cell so a width read for a height fails.
- **A filter bar under 440 px** can hold a group wider than itself. `Row::wrap` then lets that group overflow.

## Implementation Units

### U1. Tokens and kit

- **Goal:** the colour roles and every control constructor exist and are tested, with no view changed yet.
- **Requirements:** R1, R3, R4, R5, R6.
- **Dependencies:** none.
- **Files:** `crates/ferrocull-ui/src/theme.rs`, `styles.rs`, `kit.rs` (new), `lib.rs`, `icons.rs`.
- **Approach:** add `Tokens` and `theme::tokens()` (KTD1) and the radius, height and gap constants of R3. Add style functions and kit constructors for every row of the Control states table, plus sheet, floating card, tooltip, scrollbar, progress, section heading, collapsible section header and label swatch (20 x 26 hit area, 14 px square of radius 3, 2 px ink ring when selected, 1 px secondary-ink border for "no label"). Add icon roles `sources_panel` (`layout-sidebar`), `config_panel` (`layout-sidebar-reverse`), `toggle_on` (`check`) and `remove` (`x-lg`, shared with close). Old style functions stay until the unit that removes their last caller (KTD10).
- **Test scenarios:**
  - For each theme, text pairs read at least 4.5:1: ink on sheet, control, hover, selected, well, field, floating and floating control; secondary ink on sheet, control and well; ink on table and secondary ink on table, both on table; ink on amber on the three amber fills; white on the three danger fills and on #7A2B2B; amber as ink on sheet; error text on sheet and floating; warning text on sheet and well; success text on sheet.
  - For each theme, mark pairs read at least 3:1: focus on table, sheet and field; line on field and sheet; amber as ink on table; red as ink on sheet and table; error text on hover and pressed; #D98E48 on #7A2B2B.
  - Each button style returns the fill and ink of its table row for `Active`, `Hovered`, `Pressed` and `Disabled`.
  - A selected choice item under `Hovered` differs from the same item under `Active`, and under `Pressed` equals control.
  - The text field style under `Focused` has the focus colour as border; under `Active` it has line.
  - The list row style, selected, returns selected in the dark theme and hover in the light theme.
  - `dark_labels_match_their_xmp_names` still passes; `muted_text_clears_the_contrast_floor` is replaced by the pairs above.
- **Verification:** `cargo test -p ferrocull-ui theme` and `styles` pass; the app still looks as before.

### U2. Window frame, splitter, status bar, modals

- **Goal:** the window is sheets on a table.
- **Requirements:** R2, R7, R8, R9 (no strip), R10, R11.
- **Dependencies:** U1.
- **Files:** `crates/ferrocull-ui/src/app.rs`, `widgets/splitter.rs`, `views/thumbnail_size.rs`, `app/shortcuts.rs`.
- **Approach:** in `view`, keep the root `stack!` and put a table container with 8 px padding and 8 px column spacing inside it. `sources_panel` and `config_panel` become sheets. `thumbnails_panel` loses its panel style; its header becomes a sheet and its grid sits on the table. `panel_edge_handle` becomes an 8 px wide `Splitter` over an empty space when the panel shows and nothing when it is hidden; the collapsed button and the chevron glyphs go, and the tooltip stays. `Splitter` gains the grip (KTD9): 4 x 40 px, radius 2, centred in the gap, no taller than the gap, in secondary ink on table. `status_bar` drops to 40 px with padding 6, 8, 6, 12, the readout of Assumptions, the row of KTD11, a neutral thumbnail progress bar, an amber ingest bar, and a primary button labelled `Ingest N`, or `Ingest` and disabled when nothing is tagged or an ingest runs. `settings_card` becomes the floating card and `rail_divider` goes.
- **Test scenarios:**
  - Grip bounds for a gap of 8 x 600 at x = 258: a 4 x 40 rectangle at x = 260, vertically centred. For a gap 30 px high: 4 x 30.
  - Ingest label: 0 tagged gives `Ingest`; 3 tagged gives `Ingest 3`.
  - Readout: 0 files gives the "No files scanned" line; 40 of 40 visible with 3 tagged gives `40 files` and `Tagged 3`; 12 of 40 visible gives `Showing 12 of 40`.
  - In the running app: hover a gap and the grip appears; leave and it goes; a click hides the panel and `Message::TogglePanel` arrives; a drag past 3 px sends `PanelResized` then `PanelResizeEnd`.
  - In the running app at 1024 x 768, with a long error message and both progress bars showing: the readout, slider and Ingest button stay whole and only the centre is cut.
- **Verification:** unit tests pass; the frame is checked in the running app in both themes.

### U3. Filter bar

- **Goal:** the bar wraps, uses kit controls and holds the panel buttons.
- **Requirements:** R2, R9, R12.
- **Dependencies:** U1, U2.
- **Files:** `crates/ferrocull-ui/src/views/filters.rs`, `app.rs` (`thumbnails_panel`).
- **Approach:** the header sheet (padding 6 x 8) is a row: Sources icon button, settings gear, the wrapping row with `width(Fill)`, CONFIG icon button. Both panel buttons send `Message::TogglePanel` and show selected while their panel is open. Groups (KTD8): sort drop-down with its direction icon button; type choice group over `FilterMode::ALL`; the New on/off; the four grouping on/offs as one group, with Expand built without `on_press` while Bursts is off and the reject glyph after "Hide" in red as ink; rating choice group with a secondary-ink star and items 23 px wide; label swatches. Rating and label items stay multi-select.
- **Test scenarios:**
  - Lay the real `filter_bar` out with the headless renderer, fonts loaded, at widths 440, 442, 600, 818, 1000 and 1400. Every node's right edge is at or before the bar width, and every control has a non-zero width and height.
  - At 1400 the bar is one line; at 442 it is more than one, and lines are 6 px apart.
  - The Expand control has no press message when `group_bursts` is false and has one when true.
  - What the test does not cover: the status bar, and paint. Both are checked in the running app.
- **Verification:** `cargo test -p ferrocull-ui filters` passes; AE5 holds in the running app.

### U4. Grid geometry

- **Goal:** cells are square image areas with a caption band, on whole physical pixels, from one geometry.
- **Requirements:** R13, R14 (fit), R15, R16, R17.
- **Dependencies:** U1. Lands after U2 so the padding matches the frame.
- **Files:** `crates/ferrocull-ui/src/views/thumbnails.rs`, `app/grid.rs` (tests only).
- **Approach:** apply KTD4 and KTD5. One `CELL_GAP` of 4.0 replaces `spacing::SM` in `grid_metrics` and `nominal_for_columns`. Every vertical read of `cell.width` becomes `cell.height` (`row_bounds`, `item_at`), and every `pitch` or `span` call takes its row or column version. `thumbnail_card` gets the `CellParts`: no card fill, a 2 px ring of radius 4 that is focus-coloured when focused and transparent otherwise, the image `Contain`-fitted and centred in the image area, an empty caption band. The skeleton tile is the sheet colour with radius 4. Content padding follows the Cell geometry table. The date header drops `styles::date_header` and shows the date in semibold 13 and the count in 12, both per R16, with 4 px left padding. `theme::focus_color_for` is no longer called. `app/grid.rs` keeps going through `grid_metrics` and `grid_rows`. This unit leaves today's overlays on the photograph; U5 removes them.
- **Test scenarios:**
  - Row-model tests use `CellGeometry { width: 100, height: 80, gap: 4 }`: three rows of an ungrouped grid have tops 12, 96, 180 and offsets 0, 92, 176; `content_height` is 272.
  - `item_at`: a point 79 px below a row top hits; 80 px below misses; x = 100 in the first column misses; x = 104 hits the second column.
  - Sweep widths 200 to 6000 physical at scales 1.0, 1.1, 1.2, 1.25, 1.3, 1.5, 1.75, 2.0 and nominals 150, 224, 448: width, height, gap, column stride and row stride are whole physical pixels, and the grid fits the width.
  - Worked values of the Cell geometry table hold at scales 1.0, 1.25, 1.3 and 2.0.
  - One column: available 140, nominal 150 gives 1 column, cell 140 x 121.
  - Narrower than the minimum: available 432, nominal 150, scale 1.0 gives 3 columns, cell 141 x 121; available 151 gives 2 columns, cell 73 x 76.
  - Partial last row: 7 frames in 3 columns laid out headless: every card node is `cell.height` high, rows are `row_pitch` apart, the grid node is `row_span(3)` high, and the laid-out content height equals `content_height`.
  - `row_run_spacers` plus the visible rows sum to `row_span(num_rows)`.
  - `every_reachable_column_count_has_a_nominal`, `one_panel_size_settles_on_one_grid_geometry` and the `app/grid.rs` focus and scroll tests pass with the new geometry.
- **Verification:** `cargo test -p ferrocull-ui thumbnails` and `grid` pass; in the running app a focused card stays in view through a size change, a panel toggle and a window resize.

### U5. Captions

- **Goal:** every mark lives in the caption and the photograph is bare.
- **Requirements:** R2, R14, R18, R19, R20, R21, R22.
- **Dependencies:** U1, U4.
- **Files:** `crates/ferrocull-ui/src/views/caption.rs` (new), `views.rs`, `views/thumbnails.rs`, `views/status.rs`, `views/rating.rs`, `views/burst.rs`.
- **Approach:** `caption.rs` holds the fit function (KTD6) and the caption row; `status.rs` gains the state mapping (KTD7). The fit input takes the item's `rating` as stored, the `TagState`, the `BurstStatus` label length, and whether the label, pair and ingested marks apply. `thumbnail_card` puts the caption in the band, inside the card's existing `mouse_area`, so a press on the burst button is captured before the card sees it. `cell_overlays`, `bottom_info_overlay`, `pair_badge`, `color_overlay`, `rated_badge`, `burst_badge`, `color_label_bar` and `preview_icon` go. `star_rating_row` takes a filled colour as well as the empty one. `THUMBNAIL_SIZE_MIN`'s comment is rewritten: marks now drop by priority.
- **Test scenarios** (file name `DSC_0123.NEF`; inner width in px):
  - Every mark, rejected set, inner 180, rest: rejected, tagged, ingested, collapsed burst of 12, label, `R+J`. Shown: reject, check, ingested, `DSC_0123`, burst, label. `R+J` is hidden.
  - Every mark, rated set, inner 180, rest: tagged, ingested, burst of 12, rating 5, label, `R+J`. Shown: check, ingested, `DSC_0123`, burst, label, rating. `R+J` is hidden.
  - The same set hovered: stars, check, burst, ingested, label and `R+J` show; no file name form fits.
  - The same set at inner 428: everything shows with the whole name.
  - Clean frame with rating 3 at inner 121 (a 141 px cell): rest shows the whole name and the rating; hover shows the stars and `…C_0123`.
  - Inner 53 (a 73 px cell), tagged, burst of 12, rating 3: check and burst show; hovered gives the same result because the stars need 63.
  - Inner 0 and inner 10, a tagged frame with no label: nothing shows and the result still carries the fill.
  - Name forms: `a.jpg` at inner 20 shows `a`; `abc.jpg` at inner 15 shows no name, since the whole name and the stem are too wide and no tail of 4 exists; a stem that fits exactly is shown whole.
  - State mapping: the six rows of the Caption states table, including tagged with rejected (AE1) and partial with and without rejected (AE2).
  - Hover on a collapsed burst (AE3): the fit result holds the burst control; a press on it yields `Event::BurstToggle` and no `Event::CellClicked`.
  - `item_at` returns the cell for a point inside its caption band, so hover reaches the stars.
  - Headless layout of the caption with fonts loaded at inner 53, 121, 180 and 428: no child passes the caption's inner edge and no two children overlap.
- **Verification:** `cargo test -p ferrocull-ui caption` and `status` pass; captions are checked in the running app against the corpus of the Verification Contract.

### U6. Side panels, settings, shortcuts, failures dialog

- **Goal:** every remaining control in the main window and its modals comes from the kit, and stray amber is gone.
- **Requirements:** R2, R4, R5, R6, R11.
- **Dependencies:** U1, U2.
- **Files:** `crates/ferrocull-ui/src/views/sources.rs`, `date_tree.rs`, `section.rs`, `destination.rs`, `rename.rs`, `jobcode.rs`, `backup.rs`, `hooks.rs`, `profiles.rs`, `delete.rs`, `settings.rs`, `app/shortcuts.rs`, `app.rs` (`ingest_failures_overlay`, `settings_overlay`, `config_panel`).
- **Approach:** swap each widget for its kit constructor. Date tree rows and the settings rail are list rows. Section chevrons are secondary ink. Mount, Browse, Add, Save and Load are standard buttons; only Retry failed stays primary. The `X` text buttons become remove buttons. Source and hook checkboxes become on/offs. The storage meter is neutral. The rename preview is ink. The confirm callout loses its amber border and takes the well fill. The delete warning and the disabled-section note take the warning text token, and the saved-profile note the success text token. Error text takes the error text token. `section_divider` and the settings hairlines go. `keycap` takes the well fill with a 1 px line border and radius 4. Both dialogs use the floating card.
- **Test scenarios:** Test expectation: none beyond U1's style tests, because this unit only swaps constructors and removes dividers. Each panel and dialog is driven in the running app in both themes.
- **Verification:** the gate passes; no control in these files shows amber except Retry failed.

### U7. Preview and compare

- **Goal:** the full-screen views use the new surfaces and nothing covers the photograph.
- **Requirements:** R2, R23, R24, R25.
- **Dependencies:** U1, U5.
- **Files:** `crates/ferrocull-ui/src/views/preview.rs`, `views/compare.rs`, `views/status.rs`, `views/info.rs`, `views/rating.rs`, `app.rs` (`preview_overlay`, `compare_overlay`).
- **Approach:** both `compose` functions put a table container with 8 px padding and 8 px spacing around sheet bars. The chip (KTD7) is 22 px high with radius 4 and padding 0 6: state icons, then the file name in Plex Mono. Preview's `top_bar` shows position, chip, close. Compare's `top_bar` drops both names and keeps position, the lock as a selectable icon button, and close. `image_pane` heads each pane with its label, a quiet button that still sends `PaneEvent::Clicked`, followed by the chip; the pane has a 2 px outline of radius 6, ink on table when active and transparent otherwise. H and V are a choice group. In `item_controls`, the kit label swatch of U1 replaces `color_label_row`, filled stars are ink and hollow ones secondary ink, and the reject button is danger when the group is rejected and standard otherwise. `info::strip` uses ink on table for differing fields and secondary ink on table for equal ones; the strip's burst control is a standard button. `styles::preview_bar` and `preview_background` are no longer called.
- **Test scenarios:**
  - Headless layout of preview's `top_bar` for a clean frame and for a rejected, tagged, ingested frame: the bar height and the chip's y position are equal.
  - The chip for a tagged frame takes the amber fill; for a tagged and rejected frame the rejected fill with both icons; it never takes a partial row.
  - Compare: the inactive pane's outline is transparent and 2 px wide, so both panes have equal content bounds.
  - In the running app: open preview with Space, Enter and double click; tag and reject and watch the chip change without the photograph moving; in compare, click each pane label and toggle lock, H and V.
- **Verification:** `cargo test -p ferrocull-ui preview` and `compare` pass; both views are checked in both themes.

### U8. Docs and final sweep

- **Goal:** the docs describe what shipped, and nothing dead or unstyled remains.
- **Requirements:** R4, R26.
- **Dependencies:** U1 to U7.
- **Files:** `DESIGN.md`, `CONCEPTS.md`, and any `crates/ferrocull-ui/src` file the sweep finds.
- **Approach:** rewrite `DESIGN.md` to the shipped system. In `CONCEPTS.md`, Thumbnail size becomes the width of a grid cell. `CODING_STANDARDS.md` changes only if review of this work establishes a rule under its own "Maintaining this file" section. Search `crates/ferrocull-ui/src` for iced's `button`, `checkbox`, `pick_list`, `text_input`, `tooltip`, `scrollable`, `slider` and `progress_bar` constructors outside `kit.rs`, and for `theme::palette()` and `extended_palette()`; convert whatever is left.
- **Test scenarios:** Test expectation: none, this unit changes docs and leftovers the earlier units' tests already cover.
- **Verification:** the full gate passes with no `dead_code` expectation left; both searches come back empty; `DESIGN.md` and the PR description list the changed rules.

## Verification Contract

- **Gate:** all five commands of `CONTRIBUTING.md`, section "Before you push", green after every unit.
- **Focused runs while working:** `cargo test -p ferrocull-ui <filter>` with the filters each unit names.
- **Running app (KD3):** drive the app with the `gui-testing` skill after U2, U3, U5, U6 and U7, in both themes, at 1400 x 900 and at the default 1024 x 768. The corpus holds tagged, rejected, tagged and rejected, ingested, a partially tagged collapsed burst, an expanded burst, a RAW with its JPEG, every color label, every rating and portraits. Report what was exercised and what could not be.
- **Screenshots in the PR** (`CONTRIBUTING.md` requires one for a UI change): grid, preview and compare in each theme, and the grid at 1024 x 768 with the filter bar wrapped.
- **PR description** names the changed `DESIGN.md` rules: square panels with 1 px borders; the status bar shadow; the Safelight Rule; filter pills; thumbnail washes, badges and the ingested dim; full-screen badges; "no cool grays anywhere" (the table is a true neutral); icon buttons tinting amber; the radius list; focus blue switching on a rejected card.

## Definition of Done

- Every requirement R1 to R26 holds, and each acceptance example was seen in the running app.
- Each unit is one commit that passes the gate, and its named tests fail without its change.
- No control is built outside `kit.rs`.
- No view reads `theme::palette()` or `Theme::extended_palette()`.
- Old styles, constants and icon roles with no caller are deleted, and code from abandoned attempts is removed from the diff.
- `DESIGN.md` and `CONCEPTS.md` match what shipped, and any planner-added colour that changed during U1 is recorded in `DESIGN.md`.
- The PR carries the screenshots and the list of changed rules, and its title and description follow the Angular commit rules of `CONTRIBUTING.md`.
