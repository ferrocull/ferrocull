---
name: Ferrocull
description: A FOSS culling tool for photographers. Photographs on a neutral table, controls on glass above them.
colors:
  amber: "#D98E48"
  amber-hover: "#E59E58"
  amber-pressed: "#C67F3D"
  on-amber: "#2A2622"
  danger: "#CB4747"
  danger-hover: "#B93C3C"
  danger-pressed: "#9E3030"
  dark-table: "#161616"
  dark-mount: "#202020"
  dark-mount-hover: "#272727"
  dark-mount-focus: "#343434"
  dark-sheet: "#262626"
  dark-well: "#1A1A1A"
  dark-control: "#373737"
  dark-hover: "#434343"
  dark-pressed: "#121212"
  dark-selected: "#525252"
  dark-floating: "#303030"
  dark-floating-hover: "#4A4A4A"
  dark-line: "#767676"
  dark-ink: "#EDEDED"
  dark-ink-secondary: "#B0B0B0"
  dark-ink-on-table: "#D6D6D6"
  dark-focus: "#F2F2F2"
  dark-tagged: "#4B3621"
  light-table: "#C8C8C8"
  light-mount: "#D6D6D6"
  light-mount-hover: "#DFDFDF"
  light-mount-focus: "#EFEFEF"
  light-sheet: "#F2F2F2"
  light-well: "#E2E2E2"
  light-control: "#DFDFDF"
  light-hover: "#D2D2D2"
  light-pressed: "#C2C2C2"
  light-selected: "#FFFFFF"
  light-floating: "#FAFAFA"
  light-floating-hover: "#DCDCDC"
  light-line: "#7E7E7E"
  light-ink: "#1D1D1D"
  light-ink-secondary: "#555555"
  light-ink-on-table: "#262626"
  light-focus: "#1A1A1A"
  light-tagged: "#EDC79B"
  label-red: "#E8505B"
  label-gold: "#F0CC3E"
  label-green: "#5CB87A"
  label-blue: "#5A9BD9"
  label-purple: "#A87CD6"
  label-orange: "#EB6420"
  label-gray: "#9C9C9C"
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
    fontSize: "13px"
    fontWeight: 400
  note:
    fontFamily: "IBM Plex Sans"
    fontSize: "12px"
    fontWeight: 400
  mono:
    fontFamily: "IBM Plex Mono"
    fontSize: "12px"
    fontWeight: 400
rounded:
  mark: "4px"
  inner: "5px"
  control: "7px"
  mount: "8px"
  sheet: "14px"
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
    height: "28px"
  button-primary:
    backgroundColor: "{colors.amber}"
    textColor: "{colors.on-amber}"
    rounded: "{rounded.control}"
    height: "28px"
  button-danger:
    backgroundColor: "{colors.danger}"
    textColor: "#FFFFFF"
    rounded: "{rounded.control}"
    height: "28px"
  caption-tagged:
    backgroundColor: "{colors.dark-tagged}"
    textColor: "{colors.dark-ink}"
    rounded: "{rounded.mount}"
---

# Design System: Ferrocull

## 1. Overview

**Creative North Star: "The Darkroom"**

Ferrocull is a table with photographs on it. Everything around them is a true neutral grey, so nothing tints the picture being judged. The photographs run the full height of the window, and the controls float above them on glass. A frame's marks are written under it, never on it. Amber is the safelight: it says one thing, that a frame will be ingested.

This is a professional culling tool in the Photo Mechanic tradition. Every visual decision serves time-to-decision for a photographer moving through thousands of frames by keyboard.

The system rejects cluttered, dialog-heavy legacy chrome, effects that only decorate, and the unstyled GTK/Qt utility look.

**Key characteristics:**
- Dark first, with a light theme that follows the OS or the user's choice
- Neutral greys everywhere; the only colors are the photographs, amber, the color labels and errors
- Areas told apart by tone and an 8px gap, never by a line
- One layer of glass for what floats, opaque sheets for what stands beside the photographs
- No mark, badge or wash on a photograph
- Amber for tagged frames, the Tagged count and Ingest, and nowhere else
- One control kit; every control answers hover and press, selected or not
- Dense, keyboard-first layouts with 12 to 15px type

## 2. Colors

Every color is a role in `theme.rs` (`Tokens`), defined once per theme. Views read roles through the control kit and never name a color. A unit test holds every text role at 4.5:1 on each ground it is drawn on.

### Surfaces

| Role | Dark | Light | Used for |
|---|---|---|---|
| Table | #161616 | #C8C8C8 | The ground behind sheets and photographs |
| Mount | #202020 | #D6D6D6 | The board behind a grid photograph and its caption |
| Mount, hovered | #272727 | #DFDFDF | The same under the pointer |
| Mount, focused | #343434 | #EFEFEF | The same for the current photograph |
| Sheet | #262626 | #F2F2F2 | Side panels, the bars of compare mode |
| Well | #1A1A1A | #E2E2E2 | Tracks of choice groups, inset areas |
| Control | #373737 | #DFDFDF | A standard button at rest |
| Hover | #434343 | #D2D2D2 | Any control under the pointer |
| Pressed | #121212 | #C2C2C2 | Any control held down |
| Selected | #525252 | #FFFFFF | The selected choice in a track |
| Selected on a sheet | #464646 | #D2D2D2 | A selected list row or icon button |
| Floating | #303030 | #FAFAFA | Menus, tooltips and the tint of glass |
| Floating hover | #4A4A4A | #DCDCDC | The entry under the pointer in a menu |
| Line | #767676 | #7E7E7E | Borders of fields and check boxes, slider rails |
| Field | #1A1A1A | #FFFFFF | Text fields |

Controls on dark glass step up with it: the hover color becomes their resting fill, and the selected color the fill of a toggle that is on.

### Ink

| Role | Dark | Light |
|---|---|---|
| Ink | #EDEDED | #1D1D1D |
| Secondary ink | #B0B0B0 | #555555 |
| Ink on the table | #D6D6D6 | #262626 |
| Secondary ink on the table | #B4B4B4 | #484848 |

### State

- **Amber** (#D98E48, hover #E59E58, pressed #C67F3D, ink on it #2A2622): the button that leads to the ingest or starts it. As a mark it takes *amber ink* (#D98E48 dark, #7D4008 light): the check of a tagged frame and the Tagged count. The caption of a tagged frame gets a muted amber fill (#4B3621 dark, #EDC79B light), so a row of them stays quieter than the photographs.
- **Focus** (#F2F2F2 dark, #1A1A1A light): the keyboard cursor. It rings the current photograph, the active compare pane and the control that has the keys, and borders the focused text field. It has no hue, so it cannot be taken for a color label.
- **Error** (#F08080 dark, #A62C2C light): text that says something went wrong, and the cross of a rejected frame.
- **Danger** (#CB4747, hover #B93C3C, pressed #9E3030, white ink): a button that destroys.

### Color labels (data, indexed 1 to 7 to match XMP)

Red #E8505B, Gold (XMP "Yellow") #F0CC3E, Green #5CB87A, Blue #5A9BD9, Purple #A87CD6, Orange #EB6420, Gray #9C9C9C. Each hue must correspond to its XMP name; a unit test pins the palette to per-name hue windows. Orange is a true orange (about 20° hue), redder than amber and the gold label. Labels mark the user's metadata and are never used as chrome. They have the same fill in both themes; in a caption a 1px ring in the caption's ink keeps them clear of what lies behind.

### Named rules

**The Safelight Rule.** Amber means "will be ingested": tagged frames, the Tagged count, the Ingest button and the ingest's progress. Selection, active filters, focus and every other button are neutral. One amber button shows at a time: it opens the ingest panel, and once that is open it is the one that starts. If amber marks anything else, remove it. iced's own theme color is plain ink, so a widget without a style of ours cannot turn amber.

**The Clean Print Rule.** No mark is drawn on a photograph: no badge, wash, dimming or hover control. Marks go in the caption, in the file name chip, or in the bars. Bars may float over photographs that are scrolled or zoomed under them, and a photograph at rest always fits between them: a grid row can scroll clear of both bars, and the preview fits its photograph to what they leave free.

**The Neutral Rule.** Every surface and every ink is a true grey (red, green and blue equal) in both themes. A tint next to a photograph changes how its color is judged.

**The Glass Rule.** Glass is for what floats over photographs or over the whole window, and never lies on glass of the same bar. It blurs what is beneath it, keeps its color, never boosts it, and covers 80% of it, so text on it keeps 4.5:1 over any photograph. A test holds that for the brightest and the darkest one.

## 3. Typography

**UI font:** IBM Plex Sans, bundled static Regular (400) and SemiBold (600), the app's default font
**Mono font:** IBM Plex Mono, bundled static Regular (400) and SemiBold (600): file names, captions, rename patterns, shortcut key caps, anything the user must read character by character

**Character:** One quiet sans at small, dense sizes. No display font, no pairing games: the type labels, it does not perform.

Why Plex, and why statics (decided in [issue #34](https://github.com/ferrocull/ferrocull/issues/34)): the renderer decides. iced 0.14 forwards no OpenType features to the shaper, so only a font's *default* behavior is reachable. Plex Sans ships tabular figures by default (counts, ratings, and the status bar never jitter), and Plex Mono's dotted zero and distinct `1`/`l`/`I` are defaults rather than opt-in features. Sans and Mono are one designed superfamily with identical vertical metrics, so mixed sans/mono lines (status bar, rename preview) share one optical size. Variable fonts register only their default weight in this stack and silently fall back to a system font at any other, so the SemiBold statics are load-bearing, not a packaging choice. The OFL-1.1 license text ships alongside the font files.

### Hierarchy
- **Title** (600, 15px): the name of a panel or a dialog.
- **Heading** (600, 13px): the name of a section, and a date in the grid.
- **Body** (400, 13px): controls, list entries, field names. Field names and quiet text take secondary ink.
- **Note** (400, 12px): hints, paths, counts, status messages, and the text of captions (in mono).

### Named rules
**The Density Rule.** 13px is the default voice, the size desktop systems use for their own controls. Sizes above 15px must justify themselves: this is a pro tool viewed at desktop DPI, not a marketing page. 12px is the floor, and it binds text only. A mark is read as a shape and may be a step smaller.

### Iconography

**Set:** Bootstrap Icons (MIT), embedded as an icon font and drawn on a 16px grid, so glyphs are natively crisp at the 10 to 16px sizes this UI uses. The MIT notice ships in the third-party notices.

- **Icons are text.** Glyphs render through the same text pipeline as every label: sizing is the text size, and tinting is text color styling. State color follows the Safelight Rule exactly as it would on a word.
- **Roles, not glyphs.** Call sites go through the intent-named vocabulary (`icons.rs`: `reject()`, `star_filled()`, `chevron_expanded()`, ...). The glyph behind a role lives in one place, so a remap or a set swap touches one file, and one role always renders one glyph everywhere.
- **Never inside strings.** An icon-font glyph cannot ride in a format string; icon widgets sit beside text in a row. Unicode symbols in UI strings are reserved for glyphs the bundled text font covers.

| Role | Glyph |
|---|---|
| Disclosure expanded / collapsed | `chevron-down` / `chevron-right` |
| Nav previous / next | `chevron-left` / `chevron-right` |
| Control that opens a menu | `chevron-down` (shared deliberately; a menu and a disclosure indicator never share a control) |
| Sort ascending / descending | `arrow-up` / `arrow-down` |
| Rating star filled / outline | `star-fill` / `star` |
| Unrated (rating filter) | `slash-circle` |
| Compare side by side / stacked | `layout-split` / `hr` |
| Close, Remove and Reject | `x-lg` (shared deliberately; they never share a context) |
| Tag check, ticked check box | `check-lg` |
| Ingested | `download` |
| Sources panel / Ingest panel | `layout-sidebar` / `layout-sidebar-reverse` |
| Settings | `gear` |
| Undo | `arrow-counterclockwise` |
| Look for sources again / Add a directory | `arrow-clockwise` / `plus-lg` |
| Empty grid | `images` |
| Burst | `stack` |
| Storage source / Camera source / Directory source | `sd-card` / `camera` / `folder` |
| Thumbnail size small end / large end | `grid-3x3-gap` / `grid` |

Binary-size stance: the alpha ships the full font files (four Plex statics plus the icon TTF, ~1.2 MB total). Subsetting is a deferred optimization, and it must start from the `iced_fonts`-vendored TTF: upstream Bootstrap Icons distributes WOFF2 only, which this rendering stack cannot read.

## 4. Layout and elevation

The window has three layers.

1. **The table with the photographs.** The grid runs from the top of the window to the bottom.
2. **Sheets beside them.** The Sources panel on the left and the Ingest panel on the right are opaque, with 8px around and between. The Ingest panel is closed until it is wanted. The grip that resizes a panel lies in the gap and shows only while the pointer is on it or drags it. In a narrow window the panels shrink together, so the grid always keeps 420px.
3. **Glass above them.** The toolbar at the top and the status bar at the bottom of the grid, menus, dialogs, and the bars of the preview.

The smallest window is 900 by 600px.

In a side panel all text starts on one line: 12px from the sheet's edge. Rows and quiet buttons reach 8px past it, so their hover fill surrounds the text.

### Depth
A shadow means the element floats (`0 6px 20px`, black at 0.4 in the dark theme and 0.16 in the light one). Glass also catches a hairline of light along its edge, stronger at the top. A dialog dims the window by 30%, which is enough because the glass already sets it apart. The selected choice in the light theme has a `0 1px 2px` shadow, because white on the light well is too faint a step alone.

Where the graphics system cannot blur, glass is drawn as a solid sheet of the same tint.

### Corners
Corner size follows what the element is: 14px for sheets, bars, menus from the toolbar and dialogs, 8px for mounts and compare panes, 7px for controls and wells, 5px for what sits inside those (choices, list rows), 4px for check boxes and color labels. Photographs themselves have square corners, so no pixel is cut.

### Motion
Motion shows where something came from, and never makes the photographer wait.

- A side panel slides over 200ms. The grid takes its final width at once, so photographs reflow a single time.
- A menu or a dialog fades in over 140ms, and closes at once.
- Tagging, rating, rejecting, labelling, and moving from one photograph to the next never animate.
- *Reduce motion* in the settings makes the first two instant.

## 5. Components

Every control comes from `kit.rs`, which sets its size and style. A view never builds or styles one itself. Controls and list rows are 28px high, a choice in its track 24px, a bar 44px. A list row and the primary button grow when their text wraps.

### States
Each control has four states: rest, hover, pressed and disabled. A selected control answers hover and press like any other. Hover is a step lighter in the dark theme and darker in the light one; pressed sinks below the sheet. Disabled controls fade to half.

The control that has the keys shows a 2px ring in the focus color, just inside its edge so that nothing moves. On an amber button the ring takes the button's ink, because the focus color does not read on amber in the dark theme. A text field shows it as its border. A left press or a touch gives no button the keys and takes them from the control that had them; a text field takes them when a left press or a touch lands on it. The other pointer buttons change nothing. The button of an open menu is the exception: opened by key, it keeps the keys without a ring while the menu is open, and the ring is back on it once the menu closes, by a press outside too.

### Keys
Tab and Shift+Tab go from control to control through the toolbar and the status bar, and Space or Enter presses the one with the ring. This covers every control without a shortcut each, which Photo Mechanic's list leaves no room for, and Photo Mechanic does nothing with Tab outside its two-up preview.

The photographs keep the keyboard all the same. Escape gives it back to them, and any key that is theirs acts at once and takes the ring away, so that the next Space opens the preview. Key presses that reach a busy app together count as one while a menu or dialog is open, and from one that finds a control with the keys or gives them to one: the first acts and the others do nothing, since each would act on something the one before it is about to change. A click that arrives with them goes to what was on the screen: beside an open menu it only closes the menu, on a dialog it does nothing, and a card ignores it once a key has opened a view or a dialog over it.

The controls of the side panels, the thumbnail size, and the *Add Directory…* and *Clear Filters* buttons of an empty grid are not reached this way yet.

### Kit
- **Standard button:** filled with the control color. For any action that is not Ingest.
- **Primary button:** amber. Ingest, and retrying an ingest's failed files.
- **Tag and Reject:** toggles that take the color of their mark while it is on. Their fill then steps away from the ink under the pointer, so the glyph stays readable. Over a folded burst tagged only in part, Tag has the amber outline and check without the fill.
- **Menu button:** a label and a chevron. It opens a surface under it, and stays marked while what it holds is in force.
- **Danger button:** red with white text.
- **Quiet button and icon button:** no fill until the pointer reaches them. For an action that supports another.
- **Remove button:** a cross at the end of a list row that turns red under the pointer.
- **Choice group:** exclusive choices in a recessed track (file type, rating, layout). The selected one is raised, not colored.
- **On/off:** a check box with its label. The box fills with ink when on.
- **Text field:** a 1px border, since this is what the user edits. The rename pattern joins a field and a menu into one shape.
- **List row:** full width, taller when its text wraps, highlighted under the pointer; the selected one keeps a fill.
- **Section header:** a chevron and a heading; the whole row folds the section.
- **Color label swatch:** a 14px square; the chosen one gets an ink ring.

### Toolbar
One line, always. From the left: the Sources panel, the filters, then *View*, the settings and Ingest. *View* holds what is chosen once and left alone: the sort order, how bursts and RAW with JPEG are shown, and hiding rejects. When the line is too short, the filters move into a *Filter* menu that counts the ones in force, first the ratings and labels, then the file types; an open one stays when the line gains room. A test lays the toolbar out at every width from the narrowest one possible to 1400px and fails if a control is cut off.

A press outside an open menu only closes it: it never tags or focuses the photograph under it. It holds the keyboard as well: Tab and the arrows go through its controls alone, Escape or a press outside closes it and, where a key opened it, leaves the ring on the button that did, and no key reaches the photographs, since a mark must not land on one the menu hides.

### Ingest panel
Its sections fold, in the order an ingest runs. The footer stays in view: the backups made, the switch that deletes originals, and the button, which says how many files it takes and whether it deletes them. With no file tagged, or without the full path of a destination the tagged files go to, the button is disabled and says what to do. While an ingest runs, the switch is disabled, the button still says whether that ingest deletes the originals, and the backups counted are the ones that ingest makes.

### Status bar
Counts on the left, the latest message in the middle, thumbnail size on the right. When space runs short the message is cut first; the thumbnail size leaves earlier while there is an error to read.

### Empty grid
It says why it is empty and offers the one action that fills it: add a directory, or clear the filters.

### Errors
A message says what did not work and what to do instead, in the photographer's words. System error codes go to the log. A failed ingest lists each file with its reason, keeps it tagged and offers a retry.

### Grid cells and captions (signature)
A cell holds a square image area, 6px inside its mount, and under it a 24px caption that reaches the mount's edges. Around the mount 4px are kept for the focus ring. Both lie on one mount, a neutral step from the table so faint that the photographs stay the first thing seen. The square shows portrait and landscape frames at one size, so neither wins a comparison by its shape. The mount fills what a frame leaves free, so the file name visibly belongs to the picture. The caption carries, from the left: reject cross, tag check, ingested arrow, file name; then burst count, R+J, color label and rating. Pointing at a cell offers five stars in place of the rating.

| State | Caption |
|---|---|
| None | No fill: the mount shows, with the table's ink |
| Tagged | Muted amber fill, with the check in amber ink |
| Partly tagged (folded burst, RAW with a different JPEG) | Amber outline and check, no fill |
| Rejected | A red cross before the name, and the name in secondary ink |
| Rejected and tagged | The tagged fill, with both the cross and the check |
| Ingested | The arrow, in the caption's ink |

A narrow caption drops R+J first, then shortens the file name but keeps its last characters, which tell frames apart. The current photograph has a 2px ring around its mount, white in the dark theme and black in the light one, and a lighter mount, so focus and state never hide each other.

### Preview and compare
The preview gives the photograph the whole window. Its position, its file name and the close button float at the top as three pieces of glass, and one bar at the bottom holds the arrows, Tag, the stars, the labels and Reject. The photograph fits between them, and runs on beneath them once zoomed in. It never gets smaller than fitted. The capture settings, shown and hidden with *I*, lie in the bottom bar.

The file name chip carries the frame's marks. It is always there, so tagging or rejecting never moves the picture.

Compare mode keeps its two photographs between opaque bars, because here every part of both must show. Each pane has its own chip, and the active pane a 2px outline in the focus color. Values that differ between the two frames take full ink.

### Settings
One page in one dialog, as high as its content. In every dialog, Tab and the arrows go through its controls alone and Escape closes it. Changes apply at once; the two that rebuild or move files ask first, in place.

## 6. Do's and don'ts

### Do:
- **Do** build every control from the kit; add a constructor there when one is missing.
- **Do** separate areas with tone and a gap.
- **Do** use the 4/8/12/16px spacing scale and the 4/5/7/8/14px corner scale; new values need a reason.
- **Do** give every control its hover, pressed and disabled state, also while selected.
- **Do** design keyboard-first: every new action gets a shortcut and must be reachable without a mouse, matching Photo Mechanic conventions where one exists.

### Don't:
- **Don't** draw a mark on a photograph.
- **Don't** use amber for anything but tagged frames and ingest.
- **Don't** tint a surface or an ink: no warm or cool grey.
- **Don't** animate an answer to culling: a tag, a rating or a step to the next frame shows at once.
- **Don't** add divider lines, or borders on anything the user cannot edit.
- **Don't** recreate legacy desktop chrome: no dialog-heavy flows, no visual clutter, even where the workflow matches.
- **Don't** use glass, shadow or motion as decoration. Glass is for what floats over photographs, a shadow for what floats at all, motion for what opens or closes. No gradients.
- **Don't** leave a widget in iced's default look.
- **Don't** use the seven color-label hues as UI chrome; they are user data.
