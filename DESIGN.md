---
name: Ferrocull
description: A FOSS culling tool for photographers. Warm sheets on a neutral table.
colors:
  amber: "#D98E48"
  amber-hover: "#E59E58"
  amber-pressed: "#C67F3D"
  on-amber: "#2A2622"
  rejected: "#7A2B2B"
  danger: "#CB4747"
  danger-hover: "#B93C3C"
  danger-pressed: "#9E3030"
  dark-table: "#171717"
  dark-mount: "#1E1E1E"
  dark-sheet: "#2B2826"
  dark-well: "#1D1B19"
  dark-control: "#3B3733"
  dark-hover: "#48433E"
  dark-pressed: "#191715"
  dark-selected: "#544E48"
  dark-floating: "#36322E"
  dark-floating-hover: "#57514B"
  dark-line: "#80756A"
  dark-ink: "#F0EBE5"
  dark-ink-secondary: "#B3A28F"
  dark-ink-on-table: "#D6D1CB"
  dark-focus: "#5A9BD9"
  light-table: "#CFCFCF"
  light-mount: "#D9D9D9"
  light-sheet: "#FAF8F5"
  light-well: "#E9E4DD"
  light-control: "#EEEAE4"
  light-hover: "#E0DAD2"
  light-pressed: "#CFC7BD"
  light-selected: "#FFFFFF"
  light-floating: "#FFFFFF"
  light-line: "#958777"
  light-ink: "#2A2622"
  light-ink-secondary: "#6B5D4E"
  light-ink-on-table: "#332D28"
  light-focus: "#2C5F98"
  label-red: "#D94F4F"
  label-gold: "#E5C04D"
  label-green: "#5CB87A"
  label-blue: "#5A9BD9"
  label-purple: "#9B6BC9"
  label-orange: "#E56A2E"
  label-gray: "#ADA69C"
typography:
  title:
    fontFamily: "IBM Plex Sans"
    fontSize: "15px"
    fontWeight: 600
  heading:
    fontFamily: "IBM Plex Sans"
    fontSize: "13px"
    fontWeight: 600
  body:
    fontFamily: "IBM Plex Sans"
    fontSize: "12px"
    fontWeight: 400
  note:
    fontFamily: "IBM Plex Sans"
    fontSize: "11px"
    fontWeight: 400
  mono:
    fontFamily: "IBM Plex Mono"
    fontSize: "12px"
    fontWeight: 400
rounded:
  mark: "3px"
  inner: "4px"
  control: "6px"
  sheet: "10px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
components:
  button-standard:
    backgroundColor: "{colors.dark-control}"
    textColor: "{colors.dark-ink}"
    rounded: "{rounded.control}"
    height: "26px"
  button-primary:
    backgroundColor: "{colors.amber}"
    textColor: "{colors.on-amber}"
    rounded: "{rounded.control}"
    height: "28px"
  button-danger:
    backgroundColor: "{colors.danger}"
    textColor: "#FFFFFF"
    rounded: "{rounded.control}"
    height: "26px"
  caption-tagged:
    backgroundColor: "{colors.amber}"
    textColor: "{colors.on-amber}"
    rounded: "{rounded.inner}"
  caption-rejected:
    backgroundColor: "{colors.rejected}"
    textColor: "#FFFFFF"
    rounded: "{rounded.inner}"
---

# Design System: Ferrocull

## 1. Overview

**Creative North Star: "The Darkroom"**

Ferrocull is a table with photographs on it. The table is a true neutral grey, so nothing tints the picture being judged. Tools lie around the photographs as warm, rounded sheets with a gap between them. A frame's marks are written under it, never on it. Amber is the safelight: it says one thing, that a frame will be ingested.

This is a professional culling tool in the Photo Mechanic tradition. Every visual decision serves time-to-decision for a photographer moving through thousands of frames by keyboard.

The system rejects cluttered, dialog-heavy legacy chrome, trendy web-app gloss (glassmorphism, gradients, marketing polish), and the unstyled GTK/Qt utility look.

**Key characteristics:**
- Dark first, with a light theme that follows the OS or the user's choice
- Areas told apart by tone and an 8px gap, never by a line
- Nothing drawn over a photograph, in the grid, the preview or compare mode
- Amber for tagged frames, the Tagged count and Ingest, and nowhere else
- One control kit; every control answers hover and press, selected or not
- Dense, keyboard-first layouts with 11 to 15px type

## 2. Colors

Every color is a role in `theme.rs` (`Tokens`), defined once per theme. Views read roles through the control kit and never name a color. A unit test holds every text role at 4.5:1 on each ground it is drawn on.

### Surfaces

| Role | Dark | Light | Used for |
|---|---|---|---|
| Table | #171717 | #CFCFCF | The ground behind sheets and photographs |
| Mount | #1E1E1E | #D9D9D9 | The board behind a grid photograph and its caption |
| Sheet | #2B2826 | #FAF8F5 | Panels, the filter bar, the status bar, the bars of preview and compare |
| Well | #1D1B19 | #E9E4DD | Tracks of choice groups, inset areas |
| Control | #3B3733 | #EEEAE4 | A standard button at rest |
| Hover | #48433E | #E0DAD2 | Any control under the pointer |
| Pressed | #191715 | #CFC7BD | Any control held down |
| Selected | #544E48 | #FFFFFF | The selected choice in a track |
| Selected on a sheet | #544E48 | #E0DAD2 | A selected list row or icon button, where white would not show |
| Floating | #36322E | #FFFFFF | Menus, dialog cards, tooltips |
| Floating hover | #57514B | #E0DAD2 | The entry under the pointer in a menu |
| Line | #80756A | #958777 | Borders of fields and check boxes, slider rails |
| Field | #1D1B19 | #FFFFFF | Text fields and drop-downs |

Controls on a dark dialog card step up with it: the hover color becomes their resting fill. Controls in a light well are white.

### Ink

| Role | Dark | Light |
|---|---|---|
| Ink | #F0EBE5 | #2A2622 |
| Secondary ink | #B3A28F | #6B5D4E |
| Ink on the table | #D6D1CB | #332D28 |
| Secondary ink on the table | #B3A28F | #5C4F42 |

### State

- **Amber** (#D98E48, hover #E59E58, pressed #C67F3D, ink on it #2A2622): the caption of a tagged frame and the Ingest button. As a mark on a sheet or the table it takes *amber ink* (#D98E48 dark, #8A490C light): the Tagged count, the check and outline of a partial tag.
- **Rejected** (#7A2B2B, white ink): the caption of a rejected frame. The reject glyph on the Hide toggle takes the error color.
- **Focus blue** (#5A9BD9 dark, #2C5F98 light): the keyboard cursor. It rings the focused frame and borders the focused text field.
- **Danger** (#CB4747, hover #B93C3C, pressed #9E3030, white ink): a button that destroys, and Unmark on a rejected frame.
- **Error** (#F08080 dark, #A62C2C light), **warning** (#E5A853 dark, #7A5200 light) and **success** (#5CB87A dark, #3F6B3A light) are inks for text, and error also for the reject glyph on the Hide toggle. On a button that text takes full ink while the pointer is on it, because the error color is too faint on a hover fill.

### Color labels (data, indexed 1 to 7 to match XMP)

Red #D94F4F, Gold (XMP "Yellow") #E5C04D, Green #5CB87A, Blue #5A9BD9, Purple #9B6BC9, Orange #E56A2E, Gray #ADA69C. Each hue must correspond to its XMP name; a unit test pins the palette to per-name hue windows. Orange is a true orange (about 20° hue), redder than amber and the gold label. Labels mark the user's metadata and are never used as chrome. They have the same fill in both themes; in a caption a 1px ring in the caption's ink keeps them clear of what lies behind.

### Named rules

**The Safelight Rule.** Amber means "will be ingested": tagged frames, the Tagged count, the Ingest button and the ingest's progress. Selection, active filters, focus and every other button are neutral or blue. If amber marks anything else, remove it. iced's own theme color is plain ink, so a widget without a style of ours cannot turn amber.

**The Clean Print Rule.** Nothing is drawn over a photograph: no badge, wash, dimming or hover control. Marks go in the caption, in the file name chip, or in the bars.

**The Neutral Table Rule.** The ground around photographs, the mount in the grid included, is a true grey in every view. Warmth belongs to the sheets.

## 3. Typography

**UI font:** IBM Plex Sans, bundled static Regular (400) and SemiBold (600), the app's default font
**Mono font:** IBM Plex Mono, bundled static Regular (400) and SemiBold (600): file names, captions, rename patterns, shortcut key caps, anything the user must read character by character

**Character:** One quiet sans at small, dense sizes. No display font, no pairing games: the type labels, it does not perform.

Why Plex, and why statics (decided in [issue #34](https://github.com/ferrocull/ferrocull/issues/34)): the renderer decides. iced 0.14 forwards no OpenType features to the shaper, so only a font's *default* behavior is reachable. Plex Sans ships tabular figures by default (counts, ratings, and the status bar never jitter), and Plex Mono's dotted zero and distinct `1`/`l`/`I` are defaults rather than opt-in features. Sans and Mono are one designed superfamily with identical vertical metrics, so mixed sans/mono lines (status bar, rename preview) share one optical size. Variable fonts register only their default weight in this stack and silently fall back to a system font at any other, so the SemiBold statics are load-bearing, not a packaging choice. The OFL-1.1 license text ships alongside the font files.

### Hierarchy
- **Title** (600, 15px): the name of a panel or a dialog.
- **Heading** (600, 13px): the name of a section, and a date in the grid.
- **Body** (400, 12px): controls, list entries, field names. Field names and quiet text take secondary ink.
- **Note** (400, 11px): hints, paths, counts, status messages, and the text of captions (in mono).

### Named rules
**The Density Rule.** 12px is the default voice. Sizes above 15px must justify themselves: this is a pro tool viewed at desktop DPI, not a marketing page. 11px is the floor, and it binds text only, since below it a word stops being readable at that DPI. A mark is read as a shape and may be a step smaller.

### Iconography

**Set:** Bootstrap Icons (MIT), embedded as an icon font and drawn on a 16px grid, so glyphs are natively crisp at the 10 to 16px sizes this UI uses. The MIT notice ships in the third-party notices.

- **Icons are text.** Glyphs render through the same text pipeline as every label: sizing is the text size, and tinting is text color styling. State color follows the Safelight Rule exactly as it would on a word.
- **Roles, not glyphs.** Call sites go through the intent-named vocabulary (`icons.rs`: `reject()`, `star_filled()`, `chevron_expanded()`, ...). The glyph behind a role lives in one place, so a remap or a set swap touches one file, and one role always renders one glyph everywhere.
- **Never inside strings.** An icon-font glyph cannot ride in a format string; icon widgets sit beside text in a row. Unicode symbols in UI strings are reserved for glyphs the bundled text font covers.

| Role | Glyph |
|---|---|
| Disclosure expanded / collapsed | `chevron-down` / `chevron-right` |
| Nav previous / next | `chevron-left` / `chevron-right` |
| Dropdown handle | `chevron-down` (shared deliberately; a menu strip and a disclosure indicator never share a control) |
| Sort ascending / descending | `arrow-up` / `arrow-down` |
| Rating star filled / outline | `star-fill` / `star` |
| Unrated (rating filter) | `slash-circle` |
| Scroll locked / unlocked (compare mode) | `lock` / `unlock` |
| Close, Remove and Reject | `x-lg` (shared deliberately; they never share a context) |
| Tag check, ticked check box | `check-lg` |
| Ingested | `download` |
| Sources panel / Config panel | `layout-sidebar` / `layout-sidebar-reverse` |
| Settings | `gear` |
| Undo | `arrow-counterclockwise` |
| Burst | `stack` |
| Storage source / Camera source / Directory source | `sd-card` / `camera` / `folder` |
| Thumbnail size small end / large end | `grid-3x3-gap` / `grid` |

Binary-size stance: the alpha ships the full font files (four Plex statics plus the icon TTF, ~1.2 MB total). Subsetting is a deferred optimization, and it must start from the `iced_fonts`-vendored TTF: upstream Bootstrap Icons distributes WOFF2 only, which this rendering stack cannot read.

## 4. Layout and elevation

The window is the table with 8px around and between its sheets. The sources panel, the filter bar, the config panel and the status bar are sheets; photographs lie on the table, in the grid each on its own mount. A hidden side panel leaves nothing behind: two buttons in the filter bar bring the panels back. The grip that resizes a panel lies in the gap and shows only while the pointer is on it or drags it.

In a side panel all text starts on one line: 12px from the sheet's edge. Rows and quiet buttons reach 8px past it, so their hover fill surrounds the text.

A shadow means the element floats over the window for a moment.

- **Dialog card** (`0 8px 32px rgba(0,0,0,0.45)`): settings, shortcuts, failures, over a warm-black scrim at 0.62 alpha. The settings card is 620 by 440px at most.
- **Menus and tooltips** (`0 6px 20px rgba(0,0,0,0.4)`).
- **The selected choice in the light theme** (`0 1px 2px` of ink at 0.25): the one shadow on something that does not float, because white on the light well is too faint a step alone.

### Corners
Corner size follows what the element is: 10px for sheets and cards, 6px for controls, wells, menus and compare panes, 4px for what sits inside those (choices, list rows, captions, mounts, the ring around a frame), 3px for check boxes and color labels. Photographs themselves have square corners, so no pixel is cut.

## 5. Components

Every control comes from `kit.rs`, which sets its size and style. A view never builds or styles one itself. Controls are 26px high (Ingest 28px, a choice in its track 22px, a list row 24px).

### States
Each control has four states: rest, hover, pressed and disabled. A selected control answers hover and press like any other. Hover is a step lighter in the dark theme and darker in the light one; pressed sinks below the sheet. Disabled controls fade to half.

Keyboard focus shows on text fields only, as a blue border: iced 0.14 gives buttons and drop-downs no focus, so none pretends to have it.

### Kit
- **Standard button:** filled with the control color. For any action that is not Ingest.
- **Primary button:** amber. Ingest, and retrying an ingest's failed files.
- **Danger button:** red with white text.
- **Quiet button and icon button:** no fill until the pointer reaches them. For an action that supports another.
- **Remove button:** a cross at the end of a list row that turns red under the pointer.
- **Choice group:** exclusive choices in a recessed track (file type, rating, layout). The selected one is raised, not colored.
- **On/off:** a check box with its label. The box fills with ink when on.
- **Drop-down and text field:** a 1px border, since these are what the user edits. The rename pattern joins both into one shape.
- **List row:** full width, taller when its text wraps, highlighted under the pointer; the selected one keeps a fill.
- **Section header:** a chevron and a heading; the whole row folds the section.
- **Color label swatch:** a 14px square; the chosen one gets an ink ring.

### Filter bar
Groups wrap onto more lines when the window narrows, so no control is ever cut off. A test lays the bar out at widths from 334px, what the default window leaves with both panels open, to 1400px and fails if one is.

### Status bar
Counts on the left, the latest message in the middle, thumbnail size and Ingest on the right. When space runs short the middle gives way first.

### Grid cells and captions (signature)
A cell holds a square image area and, 3px under it, a 22px caption, with a 4px inset for the focus ring. Both lie on one mount, a neutral step from the table so faint that the photographs stay the first thing seen. The square shows portrait and landscape frames at one size, so neither wins a comparison by its shape. The mount fills what a frame leaves free, so the file name visibly belongs to the picture. The caption carries, from the left: reject cross, tag check, ingested arrow, file name; then burst count, R+J, color label and rating. Pointing at a cell offers five stars in place of the rating.

| State | Caption |
|---|---|
| None | No fill: the mount shows, with the table's ink |
| Tagged | Amber fill |
| Partly tagged (folded burst, RAW with a different JPEG) | Amber outline and check, no fill |
| Rejected | Dark red fill, white ink |
| Rejected and tagged | Dark red fill, with both the cross and the check |
| Ingested | The arrow, in the caption's ink |

A narrow caption drops R+J first, then shortens the file name but keeps its last characters, which tell frames apart. The focused cell has a 2px blue ring that lies outside the caption's fill, so focus and state never hide each other.

### Preview and compare
The photograph lies on the table between two bar sheets. The file name chip carries the frame's marks with the same fills as a caption. It is always there, so tagging or rejecting never moves the picture. In compare mode each pane has its own chip, and the active pane has a 2px outline in ink. The info strip lies under the photograph; in compare mode the values that differ between the frames take full ink.

## 6. Do's and don'ts

### Do:
- **Do** build every control from the kit; add a constructor there when one is missing.
- **Do** separate areas with tone and a gap.
- **Do** use the 4/8/12/16px spacing scale and the 3/4/6/10px corner scale; new values need a reason.
- **Do** give every control its hover, pressed and disabled state, also while selected.
- **Do** design keyboard-first: every new action gets a shortcut and must be reachable without a mouse, matching Photo Mechanic conventions where one exists.

### Don't:
- **Don't** draw anything over a photograph.
- **Don't** use amber for anything but tagged frames and ingest.
- **Don't** tint the table or a mount, or put a warm or cool grey next to a photograph.
- **Don't** add divider lines, or borders on anything the user cannot edit.
- **Don't** recreate legacy desktop chrome: no dialog-heavy flows, no visual clutter, even where the workflow matches.
- **Don't** add trendy web-app gloss: no glassmorphism, no gradients, no marketing-page polish inside the tool.
- **Don't** leave a widget in iced's default look.
- **Don't** use the seven color-label hues as UI chrome; they are user data.
