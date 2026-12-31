# Concepts

Shared domain vocabulary for this project: entities, named processes, and status concepts with project-specific meaning. Seeded with core domain vocabulary, then accretes as ce-compound captures and refreshes learnings; direct edits are fine. Glossary only, not a spec or catch-all.

Ferrocull is a culling tool in the Photo Mechanic tradition: fast triage of thousands of images, not a catalog and not an editor. Wherever Photo Mechanic has a word for a concept, the term below is that word, with one exception: **Color label**.

## Media

### Media file
One photo or video as the photographer culls it: a primary file with any **Paired files** and **Sidecars** that share its basename, and the unit every culling decision and every **Ingest** acts on.
*Avoid:* Item, asset

### Paired file
A photo or video file that shares its folder and basename with a **Media file**'s primary file, the canonical case being the JPEG a camera writes beside a RAW.
*Avoid:* Sibling, RAW+JPEG (when speaking generically)

The scan makes the RAW the primary (else the video, else the photo), so a paired file has no culling state of its own: it shares the decisions of its media file and travels with it on **Ingest**.

### Sidecar
A non-media file that shares its basename with a **Media file** and travels with it on **Ingest**, such as a thumbnail or audio note the camera wrote.
*Avoid:* Companion file, auxiliary file

The XMP sidecar is the one kind Ferrocull reads and writes rather than carrying along: it holds the **Rating** and **Color label** other photo tools read. Ferrocull reads it as a fallback for decisions it has not stored itself, and **Ingest** writes a new one at the destination instead of copying it, only when the media file has a rating or color label. Ingest never overwrites or deletes an XMP sidecar another tool wrote. It is named after the basename (`IMG_0001.xmp`) or after one file in full (`IMG_0001.cr2.xmp`, the name **Ingest** writes); when a media file has several, Ferrocull reads the one named after the primary file, then the basename one, then one named after a paired file.

## Culling decisions

### Rating
A media file's single verdict on the star scale: rejected, unrated (the default), or one to five stars.
*Avoid:* Rank, score; "star" for anything but a rating

Rejection is a rating value, not a separate flag: a media file is rejected or unrated or starred, exactly one at a time.

### Color label
A single named color attached to a **Media file**, from a fixed palette shared with other photo tools.
*Avoid:* Color tag

Photo Mechanic calls this a color class; Ferrocull's UI says color label, the XMP field's name. A media file has one color label or none; "no label" is the absence of a value, not one more color.

### Tag
The action of putting a **Media file** into the **Selection**; a media file in it is **Tagged**.
*Avoid:* Pick, star, mark

A tag is durable: it persists across sessions and remounts until the photographer untags the media file or **Ingest** clears it.

### Selection
The set of **Tagged** media files across everything loaded, the set batch operations act on.
*Avoid:* Pickset, selected files

Filters change what is visible, not what is tagged: a hidden media file stays in the selection. Distinct from **Focus**, which is one cursor position rather than a set.

Tag all adds the media files the grid shows, so it skips a loaded one that a filter hides. Untag all empties the whole selection, hidden media files included. While a scan runs, each also covers every media file that arrives later, hidden or not; the last of the two pressed decides.

## Viewing

### Focus
The single **Media file** under the keyboard cursor, the one rating, labelling, tagging and rejecting act on; at most one media file has focus at a time.
*Avoid:* Active item, current item

### Burst
A run of consecutive **Media files**, each captured within a short threshold of the previous one, long enough that a pair alone never counts as a burst.
*Avoid:* Sequence, series

A collapsed burst behaves as one photo everywhere the grid's order is navigated, the **Preview** included: it is shown as its representative, the earliest-captured member, and rating, labelling or tagging any member applies to all of them. Clicking a star or a color label, or rejecting, gives every member that value, and clears it only when every member already has it. The tag toggle works the same way: it tags every member, and untags them only when all are already tagged.

### Blurred
What the background check says of a photo that is obviously out of focus or shaken, or clearly softer than the sharpest of its **Burst**. It is a measurement, not a decision: it never rejects, tags or rates anything, and is not written to XMP.
*Avoid:* Soft, bad, unusable

For this check a burst is made of all loaded photos that one camera took into one folder in quick succession, whatever the filters show. The photos of a burst also have a **Sharpness**: a percentage of its sharpest photo, measured on the same person when one is followed through the burst. Photos too close to tell apart all have 100%. A photo that cannot be judged, such as a video or one with a small embedded preview, gets neither.

### Preview
The full-size single-photo view opened from the grid, navigating the same filtered, sorted order the grid shows.
*Avoid:* Loupe, viewer

### Thumbnail size
The width of a grid cell, chosen by the user.
*Avoid:* Grid zoom, cell size, zoom (zoom means the **Preview** and **Compare mode** zoom)

Thumbnail size applies to the grid only. It is not the resolution of the cached thumbnail image, which is a storage preference.

### Compare mode
A side-by-side view that narrows a run of photos down to one keeper by pairwise elimination: the select, the photo currently kept, is held against one candidate at a time, and promoting makes the candidate the new select.
*Avoid:* Winner, champion or pick (for the select); challenger (for the candidate); choose (for promote)

The select starts as the photo that had **Focus**, or the one in the **Preview**, and the candidate as the photo after it in the grid's order; after a promotion the next photo becomes the candidate.

### Following
What the zoom does once it is on the eyes of a person: it stays on them as the photo shown changes. In the **Preview** it follows from one photo to the next as long as they are taken in quick succession, and starts again on the largest face after a longer gap. In **Compare mode** the candidate shows the person of the select, whatever the gap.
*Avoid:* Tracking, face lock, eye lock

A person is the face nearest in position and size to the last one seen. Nobody is recognized or identified.

## Ingest

### Ingest
The operation that copies **Media files**, with their **Paired files** and **Sidecars**, from a source to its destination (one for photos, one for videos) and any backup destinations in one pass, renaming them by a **Rename pattern**, checksumming the copies, and then running the post-ingest hooks; the central workflow alongside culling.
*Avoid:* Download, import, copy

Ingest records every ingested media file, which is how a later scan knows the frame is not new, and clears its **Tag**.

### Rename pattern
The template that names and places each ingested **Media file** under its destination, built from tokens such as capture date, original filename, a per-run sequence number and the **Job code**.
*Avoid:* Naming scheme, filename template

### Job code
A short user-entered label for a shoot, inserted into **Rename patterns** and remembered across ingests for reuse.
*Avoid:* Project name, shoot ID

## Flagged ambiguities

- "Select" (the **Compare mode** keeper) and "**Selection**" (the set of **Tagged** media files) are distinct; say "compare select" when context does not settle it.
- "Star" means a **Rating**, never a **Tag**; "pick" is used for neither.
- "Zoom" means the **Preview** and **Compare mode** zoom, never **Thumbnail size**.
- "Lock" means **Compare mode**'s Lock scrolling, which gives both panes the same zoom, never **Following** a person.
- A **Paired file** is itself a photo or video and a **Sidecar** is not, though both share a basename with a **Media file** and travel with it; neither carries culling state of its own.
- "Representative" is a role within a **Burst**, not a separate concept.
- "Color class" is Photo Mechanic's name for a **Color label**.
