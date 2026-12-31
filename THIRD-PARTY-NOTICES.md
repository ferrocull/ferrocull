# Third-party notices

Ferrocull is licensed under [Apache-2.0](./LICENSE). The binary embeds the
third-party assets below, each under its own license.

## IBM Plex Sans, IBM Plex Mono

Copyright © 2017 IBM Corp. with Reserved Font Name "Plex", licensed under the
SIL Open Font License, Version 1.1.

The font files ship in `crates/ferrocull-ui/assets/fonts/`, with the full
license text in
[`LICENSE-IBM-Plex.txt`](./crates/ferrocull-ui/assets/fonts/LICENSE-IBM-Plex.txt)
beside them.

## Fira Sans

Digitized data copyright 2012-2016, The Mozilla Foundation and Telefonica S.A.,
licensed under the SIL Open Font License, Version 1.1.

The font is vendored by the
[`iced_graphics`](https://crates.io/crates/iced_graphics) crate and compiled into
the binary. The full license text is the one in
[`LICENSE-IBM-Plex.txt`](./crates/ferrocull-ui/assets/fonts/LICENSE-IBM-Plex.txt),
below IBM's copyright line.

## Cantarell

Copyright (c) 2009-2011, Understanding Limited (dave@understandinglimited.com),
Copyright (c) 2010-2011, Jakub Steiner (jimmac@gmail.com), licensed under the
SIL Open Font License, Version 1.1.

The font is vendored by the
[`sctk-adwaita`](https://crates.io/crates/sctk-adwaita) crate and compiled into
the Linux binary. The full license text is the one in
[`LICENSE-IBM-Plex.txt`](./crates/ferrocull-ui/assets/fonts/LICENSE-IBM-Plex.txt),
below IBM's copyright line.

## Bootstrap Icons

The icon font is vendored by the [`iced_fonts`](https://crates.io/crates/iced_fonts)
crate and compiled into the binary.

```
The MIT License (MIT)

Copyright (c) 2019-2024 The Bootstrap Authors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## YuNet

The face detection model `face_detection_yunet_2026may.onnx` ships in
`crates/ferrocull-core/assets/` and is compiled into the binary. Its sha256 is
`ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0`. It comes from
[OpenCV Zoo](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet),
where its files are published under the MIT license below.

The model was trained on [WIDER FACE](http://shuoyang1213.me/WIDERFACE/), a set of
photos licensed under CC BY-NC-ND 4.0, which does not allow commercial use. Whether
that limits the use of a model trained on them is not known: as of 2026-12-30, the
publisher had not answered the questions about it in issues
[320](https://github.com/opencv/opencv_zoo/issues/320) and
[332](https://github.com/opencv/opencv_zoo/issues/332).

```
MIT License

Copyright (c) 2020 Shiqi Yu <shiqi.yu@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
