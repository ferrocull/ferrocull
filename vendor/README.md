# Vendored crates

## iced_wgpu 0.14.0

The published crate, MIT licensed ([`LICENSE`](iced_wgpu/LICENSE)), with one
change marked `FERROCULL` in `src/window/compositor.rs`: the window surface is
also created as a copy source when the platform allows it.

The glass surfaces (`crates/ferrocull-ui/src/widgets/glass.rs`) blur what is
already drawn beneath them, and iced gives no way to read it back. Without the
change they still work and are drawn as solid sheets.

To upgrade iced, replace this directory with the matching `iced_wgpu`, apply the
change again, and drop the directory and the `[patch.crates-io]` entry once iced
can blur a backdrop itself.
