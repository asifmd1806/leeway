# Cutlass in Leeway

This folder holds part of Cutlass, a video editor written in Rust:

- Source: https://github.com/1mrnewton/cutlass
- Commit: c11b163 (version 0.8.0, 9 December 2026)
- License: MIT OR Apache-2.0, at the user's choice. The texts are `LICENSE-MIT` and `LICENSE-APACHE` here.
- Copyright: the Cutlass authors.

Leeway's Studio workbench uses it as its video engine through `crates/leeway-studio`.

## What is here

The engine crates under `crates/`, as they were at that commit: the timeline model and undo stack, drawing and
effects, every codec and container, sound, export, and the on-device models. One change: in `crates/editor`, the
pen's free drawing is named "hand-drawn" (`hand_drawn`, `HAND_DRAWN_TOLERANCE`), to keep one word out of Leeway's
code. And in `crates/color/src/convert.rs`, a picture's conversion to the working space runs in bands of rows on
several threads, and 8-bit Y'CbCr with no colour change goes through lookup tables of the same sums; the pixels are
the same either way (its tests check that), only quicker, so Studio plays on the CPU in time.

Left out: Cutlass's desktop, iOS and Android apps, `agent-cloud`, `content` (downloads from Cutlass's own server),
`ffi`, `ffi-bindings`, `icons`, `update`, and its tools, benches, fuzz targets and docs. `Cargo.toml` here is a new
workspace file listing the crates kept; its lint and package settings are Cutlass's. The build profiles for these
crates are in Leeway's root `Cargo.toml`.

## Other notices carried

- Fonts in `crates/fonts/assets/`: see `crates/fonts/assets/NOTICE` and each font's license next to it.
- Model data notices in `crates/licenses/models/`, and the third-party crate notices in
  `crates/licenses/third_party.json`.

## Code that reaches the network

Some crates name download addresses for on-device models (Hugging Face and others) and Cutlass's own server
(assets.cutlass.sh). Leeway does not call Cutlass's server: model files come only from their authors' addresses
(`cutlass_download::fetch_model` skips Cutlass's mirror), and Whisper's Core ML encoder, which only Cutlass's
server has, is off (`WHISPER_COREML_HOSTED`). Studio keeps models in Leeway's own model folder and
downloads them only from Settings.
