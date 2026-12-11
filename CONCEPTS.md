# Concepts

Shared domain vocabulary for this project: entities, named processes, and status concepts with project-specific meaning. Seeded with core domain vocabulary, then accretes as ce-compound captures and refreshes learnings; direct edits are fine. Glossary only, not a spec or catch-all.

Ferrocull is a culling tool in the Photo Mechanic tradition: fast triage of thousands of images, not a catalog and not an editor. Wherever Photo Mechanic has a word for a concept, the term below is that word.

## Media

### Media file
A photo or video file Ferrocull recognizes, and the unit every culling decision and every ingest acts on.
*Avoid:* Item, asset

Each media file has a **Fingerprint**, may have **Paired files** and **Sidecars**, and carries one **Culling state**.

### Paired file
A media file that shares its basename with another media file, the canonical case being the RAW and JPEG a camera writes for one press of the shutter.
*Avoid:* Sibling, RAW+JPEG (when speaking generically)

Both files of a pair are first-class **Media files**: the pair groups them for display, not for metadata.

### Sidecar
A non-media file that shares its basename with a **Media file** and travels with it on **Ingest**, such as a thumbnail or audio note the camera wrote; unlike a **Paired file**, a sidecar is never a media file itself.
*Avoid:* Companion file, auxiliary file

### XMP sidecar
The one kind of **Sidecar** Ferrocull reads and writes rather than carrying along opaquely: it holds the **Rating** and **Color label** other photo tools read.
*Avoid:* XMP file, metadata file

Ferrocull reads an XMP sidecar as a fallback for culling decisions it has not stored itself, and writes one at the **Destination** during **Ingest**, not on every edit.

### Fingerprint
The identity of a **Media file** independent of where it currently sits, derived from its basename, its size and its capture time, never from its path or mount point.
*Avoid:* File ID, path key

The fingerprint answers "is this the same frame?" across remounts, card readers and drive letters. **Ingest** records each ingested media file under it, and **Culling state** is stored under it, so a frame ingested under one mount point reads as ingested under any other.

## Culling decisions

### Culling state
The photographer's decisions about one **Media file**: its **Rating**, its **Color label** and whether it is **Tagged**.

Culling state is stored under the media file's **Fingerprint**, so it follows the frame rather than the path it was scanned from.

### Rating
A media file's single verdict on the star scale: rejected, unrated (the default), or one to five stars.
*Avoid:* Rank, score; "star" for anything but a rating

Rejection is a rating value, not a separate flag: a media file is rejected or unrated or starred, exactly one at a time.

### Color label
A single named color attached to a **Media file**, from a fixed palette shared with other photo tools.
*Avoid:* Color class, color tag

A media file has one color label or none; "no label" is the absence of a value, not one more color.

### Tag
The action of putting a **Media file** into the **Selection**; a media file in it is **Tagged**.
*Avoid:* Pick, star, mark

A tag is durable: it persists across sessions and remounts until the photographer untags the media file or **Ingest** clears it.

### Selection
The set of **Tagged** media files across everything loaded, the set batch operations act on.
*Avoid:* Pickset, selected files

Filters change what is visible, not what is tagged: a hidden media file stays in the selection. Distinct from **Focus**, which is one cursor position rather than a set.

### Arrivals window
The period after Tag All or Untag All is pressed while a scan is still streaming media files in, during which every arriving media file is **Tagged** or untagged to match the press.
*Avoid:* Pending tag, deferred tag

Both commands mean "the whole scan", not "the media files loaded at press time", and the active filter does not narrow that. The window closes when the scan settles, and only one direction is open at a time: the most recent press wins. Arrivals record no undo entry, so an undo restores only the media files present at the press.

## Viewing

### Focus
The single **Media file** under the keyboard cursor, the one rating, labelling, tagging and rejecting act on; at most one media file has focus at a time.
*Avoid:* Active item, current item

### Burst
A run of consecutive **Media files**, each captured within a short threshold of the previous one, long enough that a pair alone never counts as a burst.
*Avoid:* Sequence, series

A collapsed burst behaves as one photo everywhere the grid's order is navigated, the **Preview** included: it is shown as its representative, the earliest-captured member, and rating, labelling or tagging any member applies to all of them. The grid and the preview share one expansion state, whose default is a durable preference rather than always collapsed. "Representative" names that role within a burst, not a separate concept.

### Preview
The full-size single-photo view opened from the grid, navigating the same filtered, sorted order the grid shows.
*Avoid:* Loupe, viewer

### Thumbnail size
The edge length of a grid cell, chosen by the user: each step changes the number of columns by one, and the chosen size is kept across window sizes by mapping to the nearest column count.
*Avoid:* Grid zoom, cell size, zoom (zoom means the **Preview** zoom)

Thumbnail size applies to the grid only. It is not the resolution of the cached thumbnail image, which is a storage preference.

### Info strip
A retractable readout beneath a photo showing its capture settings and capture time, present in **Compare mode** and the **Preview**.
*Avoid:* Exposure strip, EXIF panel, metadata bar

Named "info" rather than "exposure" because capture time and focal length are not exposure data.

## Compare mode

### Compare mode
A side-by-side view that narrows a run of photos down to one keeper by pairwise elimination: a **Select** is held against one **Candidate** at a time.

### Select
In **Compare mode**, the photo currently being kept, the reigning winner of the comparison.
*Avoid:* Winner, champion, pick

Compare mode opens with the photo that had **Focus**, or the one in the **Preview**, as the select.

### Candidate
In **Compare mode**, the challenger shown alongside the **Select**; it starts as the photo after the select in the grid's order.
*Avoid:* Challenger, other

### Promote
The **Compare mode** action by which the **Candidate** beats the **Select**: the candidate becomes the new select, and the photo after it becomes the new candidate.
*Avoid:* Choose, pick

## Ingest

### Source
Anything Ferrocull can scan and **Ingest** from, of one of three kinds:

- **Storage source**: a block device (SD card, USB stick, internal disk) with a mount point.
- **Camera source**: a tethered camera accessed directly, with no mount point.
- **Directory source**: a folder the user added explicitly rather than one Ferrocull detected.

*Avoid:* Device, origin, input

### Ingest
The operation that copies **Media files**, with their **Paired files** and **Sidecars**, from a **Source** to one or more **Destinations**, renaming them by a **Rename pattern**, checksumming the copies, and then running **Post-ingest hooks**; the central workflow alongside culling.
*Avoid:* Download, import, copy

Ingest records every ingested media file under its **Fingerprint**, which is how a later scan knows the frame is not new, and clears its **Tag**.

### Destination
A folder on local storage that **Ingest** writes to: one primary destination plus any number of backup destinations, all written in the same pass.
*Avoid:* Target, output folder

### Profile
A named, saved **Ingest** configuration (its **Destinations** and **Rename patterns**) the user can switch between.
*Avoid:* Preset, template

### Rename pattern
The template that names and places each ingested **Media file** under its **Destination**, built from tokens such as capture date, original filename, camera, exposure settings, a per-run sequence number and the **Job code**.
*Avoid:* Naming scheme, filename template

### Job code
A short user-entered label for a shoot, inserted into **Rename patterns** and remembered across ingests for reuse.
*Avoid:* Project name, shoot ID

### Post-ingest hook
A user-configured command Ferrocull runs after an **Ingest**, given the list of ingested files.
*Avoid:* Script, action

## Flagged ambiguities

- "Select" (the **Compare mode** keeper) and "**Selection**" (the set of **Tagged** media files) are distinct; say "compare select" when context does not settle it.
- "Star" means a **Rating**, never a **Tag**; "pick" is used for neither.
- "Zoom" means the **Preview** zoom, never **Thumbnail size**.
- A **Paired file** is a media file and a **Sidecar** is not, though both share a basename with a media file.
- "Representative" is a role within a **Burst**, not a separate concept.
