# macOS bundle assets

`make app` copies `Info.plist` and `Ferrocull.icns` into `Ferrocull.app` as they are.

## Regenerating the icon

Do this by hand when `logo.svg` changes, from the repository root. `rsvg-convert` comes with librsvg (`brew install librsvg`).

```sh
mkdir Ferrocull.iconset
for size in 16 32 128 256 512; do
  double=$((size * 2))
  rsvg-convert -w $size -h $size logo.svg -o Ferrocull.iconset/icon_${size}x${size}.png
  rsvg-convert -w $double -h $double logo.svg -o Ferrocull.iconset/icon_${size}x${size}@2x.png
done
```

On macOS, pack it with `iconutil`:

```sh
iconutil -c icns Ferrocull.iconset -o assets/macos/Ferrocull.icns
```

Anywhere else, use a throwaway program outside this workspace and the [`icns`](https://crates.io/crates/icns) crate, which is how the committed file was made. Read each PNG with `Image::read_png` and add it with `IconFamily::add_icon_with_type`, naming the type:

| Size    | 1x type          | 2x type             |
| ------- | ---------------- | ------------------- |
| 16x16   | `RGB24_16x16`    | `RGBA32_16x16_2x`   |
| 32x32   | `RGB24_32x32`    | `RGBA32_32x32_2x`   |
| 128x128 | `RGBA32_128x128` | `RGBA32_128x128_2x` |
| 256x256 | `RGBA32_256x256` | `RGBA32_256x256_2x` |
| 512x512 | `RGBA32_512x512` | `RGBA32_512x512_2x` |

The two `RGB24` types matter. `RGBA32_16x16` and `RGBA32_32x32` store a PNG in the `icp4` and `icp5` slots, which macOS [shows scrambled](https://en.wikipedia.org/wiki/Apple_Icon_Image_format#Known_issues) in an application icon. Before committing, check that the file has no `icp4`, `icp5` or `icp6` slot and look at every size.
