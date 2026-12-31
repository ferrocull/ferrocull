<p align="center">
  <img src="logo.svg" alt="" width="96">
</p>

<h1 align="center">Ferrocull</h1>

<p align="center">
  Cull thousands of frames on deadline.<br>
  Open source, keyboard-driven, Photo Mechanic shortcuts.
</p>

<p align="center">
  <a href="https://github.com/ferrocull/ferrocull/actions/workflows/ci.yml"><img src="https://github.com/ferrocull/ferrocull/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License: Apache-2.0"></a>
</p>

![Ferrocull's contact sheet, showing a card of images with ratings, color labels, rejects and a collapsed burst](assets/screenshots/grid.jpg)

## What it does

**Culling.** A contact sheet of the whole card, star ratings and color labels on the number keys, tagging to build up the selection, RAW and JPEG shown as one item, bursts detected and collapsed to a single frame, and a full-screen preview that carries the same shortcuts.

![The full-screen preview, with the info strip showing shutter, aperture, ISO, focal length and capture time](assets/screenshots/preview.jpg)

Compare mode puts two frames side by side and locks zoom and pan together.

![Compare mode, two frames of the same scene side by side, both zoomed to the same region](assets/screenshots/compare.jpg)

Once the thumbnails are there, Ferrocull checks every photo for missed focus and motion blur, on your machine. Blurred photos get a mark and a filter, and the photos of a burst show how sharp they are next to the sharpest one. It never rejects a photo for you.

**Ingest.** Copy from a card or a folder to a primary destination plus as many backups as you want, renamed by pattern, verified with SHA256, videos routed somewhere of their own, post-copy hooks, and XMP sidecars written on the way out.

A hook is a shell command that runs after an ingest. It gets the photo destination in `FERROCULL_DEST_DIR` and the video destination in `FERROCULL_VIDEOS_DEST_DIR`, which is set even when the ingest had no videos. `FERROCULL_FILE_LIST` is the path of a text file that names the copied photos and videos, one per line, and `FERROCULL_FILE_COUNT` is their number. Only the primary file of each is listed, not a JPEG paired with a RAW or a sidecar. A photo or video that missed a destination or a backup is left out, and hooks do not run when none is left.

Shortcuts and vocabulary follow Photo Mechanic, so there is nothing to relearn. Press `?` in the app for the full list.

## How it compares

Ferrocull is a culling tool, so these are the tools worth comparing it against.

- [Photo Mechanic](https://home.camerabits.com/) is the tool Ferrocull is modelled on. Proprietary.
- [FastRawViewer](https://www.fastrawviewer.com/) does RAW-first culling with focus peaking and exposure aids. Proprietary.
- [Narrative Select](https://narrative.so/select) and [AfterShoot](https://aftershoot.com/) cull with AI assistance: blink detection, focus scoring, duplicate grouping. Proprietary.

None of them run on Linux. None of them are open source.

A few open source projects cover part of the same ground. [PhotoSort](https://github.com/duartebarbosadev/PhotoSort) culls with blur detection and near-duplicate grouping and writes XMP, but does not ingest. [Facet](https://github.com/ncoevoet/facet) scores and culls into XMP as well, as a local web app rather than a native one. [CullSnap](https://github.com/Abhishekmitra-slg/CullSnap) does import from cards, but keeps ratings in its own database instead of XMP. None of them put keyboard-first culling, XMP sidecars and verified ingest in one native application, which is the gap Ferrocull aims at.

## Status

Alpha. There are no tagged releases yet, so Ferrocull is built from source. It is developed and used on Linux and macOS.

What is not there yet:

- RAW previews come from the JPEG the camera embedded in the file. That makes a card load fast, and the cost is that zoom stops where the camera's preview stops.
- The blur check is cautious, so it misses part of the blurred photos. It does not judge a photo whose embedded preview is under 1600 pixels.
- Videos are copied and renamed on ingest, but they are not thumbnailed and they do not play.
- Tethered cameras are not detected. A camera plugged in over USB is listed on its own only when it shows up as a removable drive, the way a card does.
- The app is untested on Windows. CI builds and tests the device backend and the culling engine there, but not the UI.
- It is not a digital asset manager and not an editor, by design.

Everything in flight is on the [issue tracker](https://github.com/ferrocull/ferrocull/issues).

## Install

Ferrocull builds against stable Rust, at the version `rust-toolchain.toml` pins for you, plus libjpeg-turbo 3 or newer and, on Linux, libgphoto2.

Watch the libjpeg-turbo version: several distributions still ship 2.1, which is too old. Arch and Fedora carry 3.x; on Debian and Ubuntu you may need the upstream release, which is what [CI](.github/workflows/ci.yml) installs.

### Linux

```sh
sudo apt install libgphoto2-dev      # or your distribution's equivalent
make install prefix=$HOME/.local
```

That builds the release binary and installs it with a desktop entry and hicolor icons, so Ferrocull appears in the application launcher. `prefix` follows the GNU install layout, so `sudo make install` puts it in `/usr/local` instead. Run `make build` as your own user first: under `sudo`, `make install` installs the binary that is already there and never compiles, because that would leave root-owned artifacts in `target/`.

The per-user install needs `~/.local/bin` on your `PATH`. `PREFIX` works as an alias for `prefix`, and the usual `bindir` and `datadir` overrides are honoured. `make uninstall` takes the same variables and removes what was installed.

Packagers can stage the tree with `make install prefix=/usr DESTDIR=$pkgdir`. `DESTDIR` also suppresses the desktop and icon cache refresh.

### macOS

```sh
brew install jpeg-turbo pkgconf
make app
```

That builds the release binary and wraps it in `target/release/osx/Ferrocull.app`. Drag it to `/Applications` and launch it from there.

The bundle is for the Mac that built it. It loads libjpeg-turbo from that machine's Homebrew and is not signed for distribution, so do not expect a copy to run on another Mac. macOS ties the access you grant, such as to a memory card, to that exact build, so it may ask again after you rebuild.

An app launched from Finder does not get your shell's `PATH`. In an ingest hook, give the full path of a Homebrew tool, such as `/opt/homebrew/bin/exiftool`.

To also have a `ferrocull` command in the terminal, link to the binary inside the installed app:

```sh
ln -s /Applications/Ferrocull.app/Contents/MacOS/ferrocull "$(brew --prefix)/bin/ferrocull"
```

### Packages

None are published yet. For Arch, [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD) builds a `ferrocull-git` package from the main branch with `makepkg`. It fetches that branch from GitHub, so uncommitted or unmerged changes are not in the result.

The first tagged release will carry a prebuilt x86_64 Linux tarball, with the libraries it needs at runtime listed in the release notes.

## Development

Written in Rust, which by tradition requires calling it blazingly fast.

| Crate               | What it is                                                          |
| ------------------- | ------------------------------------------------------------------- |
| `ferrocull`         | binary entry point                                                  |
| `ferrocull-core`    | the culling engine: ingest, copy and verify, caches, metadata store |
| `ferrocull-media`   | media file types and extension categorization                       |
| `ferrocull-devices` | device and volume discovery, one backend per platform               |
| `ferrocull-ui`      | the iced UI                                                         |

The UI follows The Elm Architecture on [iced](https://iced.rs/).

Setting up, running the tests and the pre-push gate are covered in [CONTRIBUTING.md](CONTRIBUTING.md).

## Built to be read by agents

The markdown in this repository is the shared understanding humans and coding agents work from. If you point an agent at Ferrocull, point it at these first:

| File                                         | What it holds                                                |
| -------------------------------------------- | ------------------------------------------------------------ |
| [`AGENTS.md`](AGENTS.md)                     | how agents work here: toolchain, layout, where things live   |
| [`CODING_STANDARDS.md`](CODING_STANDARDS.md) | the rules code in this repository follows, checked in review |
| [`REVIEW.md`](REVIEW.md)                     | how review behaves: what not to flag, what a finding needs   |
| [`CONCEPTS.md`](CONCEPTS.md)                 | the glossary: what burst, select, or paired file mean here   |
| [`PRODUCT.md`](PRODUCT.md)                   | who Ferrocull is for and what it refuses to become           |
| [`DESIGN.md`](DESIGN.md)                     | the visual system, down to the color tokens                  |
| [`docs/solutions/`](docs/solutions/)         | why the significant calls were made                          |

The workflow around them is built on the [Compound Engineering](https://github.com/EveryInc/compound-engineering-plugin) plugin.

## Contributing

Bug reports, feature requests and pull requests are all welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers getting set up, the pre-push gate, and what a mergeable pull request looks like.

## Trademarks

Photo Mechanic is a trademark of Camera Bits, Inc. Ferrocull is an independent project, not affiliated with, sponsored by, or endorsed by Camera Bits. The name is used only to describe where Ferrocull's keyboard shortcuts and vocabulary come from.

## License

[Apache-2.0](./LICENSE). The bundled fonts and the face detection model carry their own licenses, listed in [THIRD-PARTY-NOTICES.md](./THIRD-PARTY-NOTICES.md).
