# emoji-function

The source of the `emoji` Function this agent uses: a Subako function package that turns images into Slack custom emoji. It removes the background from a photo or a logo, crops and trims it, and fits it in a small transparent square PNG under Slack's 128 KB. Photos are cut out by [U²-Net](https://github.com/xuebinqin/U-2-Net)'s small model running in [RTen](https://github.com/robertknight/rten), a machine learning runtime written in Rust that loads ONNX models, so the module needs nothing but WASI.

The model decides what to keep, and the function does the pixels. Both tools show the model what they made, so it can look and try again: a tighter crop, an outline, a different method.

With attachments on, an agent takes a photo a person attached, copies it to the Volume with `copy_to_volume`, runs these tools, and hands the emoji back with `attach`.

## Functions

### `remove_background`

| Input | |
| --- | --- |
| `path` | Volume path of the image: PNG, JPEG, WebP, GIF or BMP |
| `output` | Optional. Where the PNG goes; the input's name with `-cutout.png` by default |
| `method` | Optional. `model`, `color`, or `auto` (the default) |
| `tolerance` | Optional. For `color`: how far, from 0 to 255, a pixel's color may be from the background's; 32 by default |

```json
{ "path": "/volume/tmp/cat.jpg" }
```

returns

```json
{
  "path": "/volume/tmp/cat-cutout.png",
  "method": "model",
  "width": 800,
  "height": 528,
  "subject": { "left": 0.053, "top": 0.0, "right": 1.0, "bottom": 0.888 },
  "preview": "/volume/tmp/cat-cutout-preview.png"
}
```

then shows the model the preview: the cutout on a checkerboard.

- `model` runs U²-Net, which finds the main subject: people, animals, things. For photos.
- `color` removes the flat color around a logo, icon, illustration or screenshot. It flood fills from the image's edges, so the same color inside the subject stays.
- `auto` takes `color` when nearly all of the image's edges are one color, and `model` otherwise.
- `subject` is the box around what was kept, as fractions of the width and height, which `make_emoji`'s `crop` takes.

An image that already has a transparent background is refused, unless `method` is `model`: pass it to `make_emoji` as it is.

### `make_emoji`

| Input | |
| --- | --- |
| `path` | Volume path of the image, usually `remove_background`'s output |
| `output` | Optional. Where the PNG goes; the input's name with `-emoji.png` by default |
| `crop` | Optional. The part of the image to use, as `left`, `top`, `right` and `bottom` fractions from 0 to 1 |
| `trim` | Optional. Cut away transparent or flat-colored margins first; true by default |
| `padding` | Optional. Space left around the subject, as a fraction of the side; 0.04 by default |
| `size` | Optional. The side in pixels, from 16 to 512; 128 by default, as Slack recommends |
| `outline` | Optional. An outline this many pixels wide around the subject, up to 16; 0 by default |
| `outline_color` | Optional. The outline's color as `#rrggbb`; white by default |

```json
{ "path": "/volume/tmp/cat-cutout.png", "crop": { "left": 0.03, "top": 0, "right": 0.6, "bottom": 0.72 } }
```

returns

```json
{
  "path": "/volume/tmp/cat-cutout-emoji.png",
  "width": 128,
  "height": 128,
  "bytes": 20544,
  "preview": "/volume/tmp/cat-cutout-emoji-preview.png"
}
```

then shows the model the preview: the emoji at full size on a checkerboard, and at the sizes Slack draws it in messages and reactions, on its light and dark themes. A dark subject that disappears on the dark theme wants an outline; text that can't be read at 22 pixels wants a tighter crop.

## How it works

`src/cutout.rs` holds both ways to remove a background.

- **Model.** The image is scaled to 320 × 320 and normalized as [rembg](https://github.com/danielgatis/rembg) does it. U²-Net's first output, a mask of the subject, is stretched between its lowest and highest values, scaled back to the image's size, and sharpened a little so the edge doesn't halo. It becomes the alpha channel.
- **Color.** The background's color is the median of the image's edge pixels. Pixels connected to the edges within `tolerance` of it are cleared, and the pixels next to them fade by how close they are to it, which keeps antialiased edges smooth.

`src/main.rs` opens the image, applies its EXIF orientation, and does the rest: cropping, trimming, fitting with Lanczos resampling, outlining, and drawing the previews.

The module is built with WebAssembly SIMD (`.cargo/config.toml`), which Subako supports. Cutting out a 1600 × 1600 photo takes about 1.5 seconds; making the emoji, a few milliseconds. Times are from an M-series Mac.

## Build

```sh
./fetch-assets.sh                              # once; package.sh also runs it
cargo test                                     # the tests, on this machine
cargo test --target wasm32-wasip1              # the same tests in wasmtime
./package.sh                                   # ../functions/emoji, which main.tf deploys
```

`fetch-assets.sh` downloads `u2netp.onnx` (4.6 MB), U²-Net's small model as rembg converted it to ONNX, into `assets/` and checks its hash. The package is about 8.6 MB. Run `terraform apply` in the repository's root afterwards to push the new version.

To try the package on this machine:

```sh
mkdir -p volume/tmp && cp tests/images/cat.jpg volume/tmp/
subako function run --volume volume ../functions/emoji remove_background '{"path":"/volume/tmp/cat.jpg"}'
subako function run --volume volume ../functions/emoji make_emoji '{"path":"/volume/tmp/cat-cutout.png"}'
```

U²-Net is under the Apache License 2.0. RTen is under the MIT or Apache 2.0 license. `tests/images/cat.jpg` is [Cat public domain dedication.jpg](https://commons.wikimedia.org/wiki/File:Cat_public_domain_dedication.jpg) from Wikimedia Commons, in the public domain, scaled down. `tests/images/logo.png` was drawn for these tests.
