use std::path::{Path, PathBuf};

use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, Rgba, RgbaImage};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use subako_function_sdk::{Answer, Content, ToolError, function, package};

mod cutout;

const MAX_SIDE: u32 = 8192;
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;
/// Slack refuses emoji larger than this.
const SLACK_MAX_BYTES: usize = 128 * 1024;

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
enum Method {
    /// `color` when the image's edges are one flat color, `model` otherwise.
    #[default]
    Auto,
    /// A segmentation model (U²-Net) finds the main subject. For photos.
    Model,
    /// Removes the flat color that touches the image's edges, as in logos,
    /// icons, illustrations and screenshots.
    Color,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CutoutInput {
    /// Volume path of the image: PNG, JPEG, WebP, GIF or BMP.
    path: String,
    /// Where the PNG with a transparent background goes. Defaults to the
    /// input's name with `-cutout.png`, next to it.
    #[serde(default)]
    output: Option<String>,
    /// How to find the background: `model` for photos, `color` for a flat
    /// color around a logo or illustration, `auto` (the default) to choose.
    #[serde(default)]
    method: Method,
    /// For `color`: how far, from 0 to 255, a pixel's color may be from the
    /// background's and still count as background. Defaults to 32.
    #[serde(default = "default_tolerance")]
    tolerance: f64,
}

fn default_tolerance() -> f64 {
    32.0
}

#[derive(Serialize, JsonSchema)]
struct Cutout {
    path: String,
    /// `model` or `color`: the method used.
    method: &'static str,
    width: u32,
    height: u32,
    /// The box around what was kept, as fractions of the width and height.
    subject: Option<Region>,
    /// The preview shown after this result: the cutout on a checkerboard.
    preview: String,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug)]
#[serde(deny_unknown_fields)]
struct Region {
    /// Left edge, from 0 (the image's left) to 1 (its right).
    left: f64,
    /// Top edge, from 0 (the image's top) to 1 (its bottom).
    top: f64,
    right: f64,
    bottom: f64,
}

/// Remove an image's background, leaving its main subject on transparency.
/// `model` finds the subject with a segmentation model, for photos of
/// people, animals and things; `color` removes the flat color around a logo,
/// icon or illustration; `auto` picks between them. Writes a PNG and shows
/// it on a checkerboard so you can see what was kept.
#[function]
fn remove_background(input: CutoutInput) -> Result<Answer<Cutout>, ToolError> {
    let cutout = cut(input, Path::new("/package"))?;
    let preview = cutout.preview.clone();
    Ok(Answer::new(cutout).with_image_file(preview))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EmojiInput {
    /// Volume path of the image: PNG, JPEG, WebP, GIF or BMP. Usually the
    /// output of `remove_background`.
    path: String,
    /// Where the emoji PNG goes. Defaults to the input's name with
    /// `-emoji.png`, next to it.
    #[serde(default)]
    output: Option<String>,
    /// The part of the image to use, as fractions of its width and height.
    /// Leave out to use the whole image.
    #[serde(default)]
    crop: Option<Region>,
    /// Cut away transparent or flat-colored margins around the subject
    /// before fitting it. Defaults to true.
    #[serde(default = "yes")]
    trim: bool,
    /// Empty space left around the subject, as a fraction of the emoji's
    /// side. Defaults to 0.04. Use 0 for a subject that should fill the
    /// square.
    #[serde(default = "default_padding")]
    padding: f64,
    /// The emoji's side in pixels. Defaults to 128, which Slack recommends.
    #[serde(default = "default_size")]
    size: u32,
    /// Draw an outline this many pixels wide around the subject, so dark
    /// subjects stay visible on Slack's dark theme and light ones on its
    /// light theme. Defaults to 0, no outline.
    #[serde(default)]
    outline: u32,
    /// The outline's color as `#rrggbb`. Defaults to white.
    #[serde(default = "default_outline_color")]
    outline_color: String,
}

fn default_outline_color() -> String {
    "#ffffff".to_string()
}

fn yes() -> bool {
    true
}
fn default_padding() -> f64 {
    0.04
}
fn default_size() -> u32 {
    128
}

#[derive(Serialize, JsonSchema)]
struct Emoji {
    path: String,
    width: u32,
    height: u32,
    bytes: usize,
    /// The preview shown after this result.
    preview: String,
}

/// Make a square PNG for a Slack custom emoji: crop, trim the margins, fit
/// the subject in a transparent square (128 × 128 by default) and keep it
/// under Slack's 128 KB. Shows a preview of the emoji at full size and at
/// the sizes Slack draws it in messages, on light and dark themes. The
/// preview is for you: the person sees neither it nor the emoji until you
/// attach the emoji's file to your response.
#[function]
fn make_emoji(input: EmojiInput) -> Result<Answer<Emoji>, ToolError> {
    let emoji = emoji(input)?;
    let preview = emoji.preview.clone();
    let reminder = format!(
        "The person hasn't seen this emoji yet. Once it looks right, attach {} to your response.",
        emoji.path
    );
    Ok(Answer::new(emoji).with_image_file(preview).with(Content::text(reminder)))
}

package! {
    name: "emoji",
    description: "Turns images into Slack custom emoji: removes backgrounds, crops, trims and fits them in a small square PNG.",
    functions: [remove_background, make_emoji],
}

fn cut(input: CutoutInput, models: &Path) -> Result<Cutout, ToolError> {
    let source = absolute(&input.path);
    let image = load(&source)?.to_rgba8();
    let output = output_path(&source, input.output.as_deref(), "cutout")?;

    if cutout::has_transparency(&image) && input.method != Method::Model {
        return Err(ToolError::new(
            "the image already has a transparent background; pass it to make_emoji as it is",
        ));
    }
    let method = match input.method {
        Method::Auto if cutout::flat_border(&image, input.tolerance as f32).is_some() => Method::Color,
        Method::Auto => Method::Model,
        other => other,
    };
    let result = match method {
        Method::Color => cutout::by_color(&image, input.tolerance as f32),
        _ => cutout::by_model(&image, &models.join("u2netp.onnx")).map_err(ToolError::new)?,
    };
    save(&result, &output)?;
    let preview = preview_path(&output);
    save(&on_checkerboard(&result, 8), &preview)?;
    let subject = cutout::opaque_bounds(&result).map(|(x0, y0, x1, y1)| Region {
        left: round3(f64::from(x0) / f64::from(result.width())),
        top: round3(f64::from(y0) / f64::from(result.height())),
        right: round3(f64::from(x1) / f64::from(result.width())),
        bottom: round3(f64::from(y1) / f64::from(result.height())),
    });
    Ok(Cutout {
        path: display(&output),
        method: if method == Method::Color { "color" } else { "model" },
        width: result.width(),
        height: result.height(),
        subject,
        preview: display(&preview),
    })
}

fn emoji(input: EmojiInput) -> Result<Emoji, ToolError> {
    if !(16..=512).contains(&input.size) {
        return Err(ToolError::new("size must be between 16 and 512"));
    }
    if !(0.0..0.5).contains(&input.padding) {
        return Err(ToolError::new("padding must be at least 0 and less than 0.5"));
    }
    let source = absolute(&input.path);
    let mut image = load(&source)?.to_rgba8();
    let output = output_path(&source, input.output.as_deref(), "emoji")?;

    if let Some(region) = input.crop {
        image = crop(&image, region)?;
    }
    if input.trim {
        image = cutout::trim(&image);
    }

    let side = input.size;
    let inner = ((f64::from(side) * (1.0 - 2.0 * input.padding)).round() as u32)
        .saturating_sub(2 * input.outline)
        .max(1);
    let scale = inner as f32 / image.width().max(image.height()) as f32;
    let (w, h) = (
        ((image.width() as f32 * scale).round() as u32).max(1),
        ((image.height() as f32 * scale).round() as u32).max(1),
    );
    let mut fitted = imageops::resize(&image, w, h, FilterType::Lanczos3);
    if input.outline > 0 {
        if input.outline > 16 {
            return Err(ToolError::new("outline must be at most 16 pixels"));
        }
        let color = parse_color(&input.outline_color)?;
        fitted = outlined(&fitted, input.outline, color);
    }
    let (w, h) = fitted.dimensions();
    let mut square = RgbaImage::from_pixel(side, side, Rgba([0, 0, 0, 0]));
    imageops::overlay(&mut square, &fitted, ((side - w) / 2) as i64, ((side - h) / 2) as i64);

    let bytes = save(&square, &output)?;
    if bytes > SLACK_MAX_BYTES {
        return Err(ToolError::new(format!(
            "the emoji came out {bytes} bytes, over Slack's 128 KB; try a smaller size"
        )));
    }
    let preview = preview_path(&output);
    let sheet = slack_preview(&square);
    let sheet = imageops::resize(&sheet, sheet.width() * 2, sheet.height() * 2, FilterType::Nearest);
    save(&sheet, &preview)?;
    Ok(Emoji {
        path: display(&output),
        width: side,
        height: side,
        bytes,
        preview: display(&preview),
    })
}

/// The image on a copy of its shape grown by `width` pixels, in `color`.
/// The result is `width` pixels larger on each side. Where the subject runs
/// into the image's edge, as a crop through it leaves it, the outline doesn't
/// follow the cut.
fn outlined(image: &RgbaImage, width: u32, color: [u8; 3]) -> RgbaImage {
    let r = width as i64;
    let (w, h) = (image.width() as i64, image.height() as i64);
    let mut out = RgbaImage::new((w + 2 * r) as u32, (h + 2 * r) as u32);
    for y in 0..h + 2 * r {
        for x in 0..w + 2 * r {
            let (ix, iy) = (x - r, y - r);
            if !(0..w).contains(&ix) || !(0..h).contains(&iy) {
                let edge = image.get_pixel(ix.clamp(0, w - 1) as u32, iy.clamp(0, h - 1) as u32);
                if edge.0[3] > 128 {
                    continue;
                }
            }
            // The most opaque pixel within the radius, with the distance
            // past the radius softening the outline's edge.
            let mut best = 0f32;
            for dy in -r..=r {
                for dx in -r..=r {
                    let d = ((dx * dx + dy * dy) as f32).sqrt();
                    let reach = (r as f32 + 0.5 - d).clamp(0.0, 1.0);
                    if reach == 0.0 {
                        continue;
                    }
                    let (sx, sy) = (x - r + dx, y - r + dy);
                    if sx < 0 || sy < 0 || sx >= w || sy >= h {
                        continue;
                    }
                    let a = image.get_pixel(sx as u32, sy as u32).0[3] as f32 / 255.0;
                    best = best.max(a * reach);
                }
            }
            out.put_pixel(x as u32, y as u32, Rgba([color[0], color[1], color[2], (best * 255.0).round() as u8]));
        }
    }
    imageops::overlay(&mut out, image, r, r);
    out
}

fn parse_color(hex: &str) -> Result<[u8; 3], ToolError> {
    let bad = || ToolError::new(format!("{hex} is not a color like #ffffff"));
    let digits = hex.strip_prefix('#').ok_or_else(bad)?;
    if digits.len() != 6 {
        return Err(bad());
    }
    let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).map_err(|_| bad());
    Ok([channel(0)?, channel(2)?, channel(4)?])
}

fn crop(image: &RgbaImage, r: Region) -> Result<RgbaImage, ToolError> {
    let ok = |v: f64| (0.0..=1.0).contains(&v);
    if !(ok(r.left) && ok(r.top) && ok(r.right) && ok(r.bottom)) || r.left >= r.right || r.top >= r.bottom {
        return Err(ToolError::new("crop needs 0 <= left < right <= 1 and 0 <= top < bottom <= 1"));
    }
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let x0 = (r.left * w).floor() as u32;
    let y0 = (r.top * h).floor() as u32;
    let x1 = ((r.right * w).ceil() as u32).min(image.width());
    let y1 = ((r.bottom * h).ceil() as u32).min(image.height());
    Ok(imageops::crop_imm(image, x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)).to_image())
}

/// The emoji on a checkerboard at full size, then as Slack draws it in
/// messages (22 px) and reactions (16 px), on its light and dark themes.
fn slack_preview(emoji: &RgbaImage) -> RgbaImage {
    const PAD: u32 = 16;
    let big = on_checkerboard(emoji, 8);
    let themes = [Rgba([255, 255, 255, 255]), Rgba([26, 29, 33, 255])];
    let small = [22u32, 32, 16];
    let panel_w = PAD + small.iter().map(|s| s + PAD).sum::<u32>();
    let width = PAD + big.width() + PAD + panel_w * 2 + PAD;
    let height = PAD * 2 + big.height();
    let mut sheet = RgbaImage::from_pixel(width, height, Rgba([240, 240, 240, 255]));
    imageops::overlay(&mut sheet, &big, PAD as i64, PAD as i64);
    let mut x = PAD * 2 + big.width();
    for theme in themes {
        let panel = RgbaImage::from_pixel(panel_w, big.height(), theme);
        imageops::overlay(&mut sheet, &panel, x as i64, PAD as i64);
        let mut sx = x + PAD;
        for s in small {
            let scaled = imageops::resize(emoji, s, s, FilterType::Lanczos3);
            let y = PAD + (big.height() - s) / 2;
            imageops::overlay(&mut sheet, &scaled, sx as i64, y as i64);
            sx += s + PAD;
        }
        x += panel_w + PAD;
    }
    sheet
}

fn on_checkerboard(image: &RgbaImage, cell: u32) -> RgbaImage {
    let mut board = RgbaImage::from_fn(image.width(), image.height(), |x, y| {
        if ((x / cell) + (y / cell)).is_multiple_of(2) {
            Rgba([255, 255, 255, 255])
        } else {
            Rgba([204, 204, 204, 255])
        }
    });
    imageops::overlay(&mut board, image, 0, 0);
    board
}

fn load(path: &Path) -> Result<DynamicImage, ToolError> {
    let fail = |e: &dyn std::fmt::Display| ToolError::new(format!("cannot read {}: {e}", path.display()));
    let mut reader = ImageReader::open(path).map_err(|e| fail(&e))?.with_guessed_format().map_err(|e| fail(&e))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| fail(&e))?;
    let orientation = decoder.orientation().map_err(|e| fail(&e))?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| fail(&e))?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// Writes a PNG and answers its size in bytes.
fn save(image: &RgbaImage, path: &Path) -> Result<usize, ToolError> {
    let fail = |e: &dyn std::fmt::Display| ToolError::new(format!("cannot write {}: {e}", path.display()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| fail(&e))?;
    }
    let mut bytes = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .map_err(|e| fail(&e))?;
    std::fs::write(path, &bytes).map_err(|e| fail(&e))?;
    Ok(bytes.len())
}

fn output_path(source: &Path, output: Option<&str>, suffix: &str) -> Result<PathBuf, ToolError> {
    let path = match output {
        Some(o) => absolute(o),
        None => {
            let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
            source.with_file_name(format!("{stem}-{suffix}.png"))
        }
    };
    if path.extension().and_then(|e| e.to_str()) != Some("png") {
        return Err(ToolError::new("output must end in .png"));
    }
    Ok(path)
}

/// Previews go next to the file they show, so they live and go with it.
fn preview_path(output: &Path) -> PathBuf {
    let stem = output.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    output.with_file_name(format!("{stem}-preview.png"))
}

fn absolute(path: &str) -> PathBuf {
    Path::new("/volume/tmp").join(path)
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repository's directories; in wasmtime, mounted where the runner
    /// in .cargo/config.toml puts them.
    fn dir(native: &str, wasm: &str) -> PathBuf {
        if cfg!(target_os = "wasi") {
            PathBuf::from(wasm)
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join(native)
        }
    }

    fn image(name: &str) -> String {
        display(&dir("tests/images", "/tests/images").join(name))
    }

    /// A path under target/, the guest's /volume/tmp in wasmtime.
    fn out(name: &str) -> String {
        display(&dir("target/test-out", "/volume/tmp/test-out").join(name))
    }

    fn cutout(name: &str, method: Method, output: &str) -> Cutout {
        let input = CutoutInput { path: image(name), output: Some(out(output)), method, tolerance: 32.0 };
        cut(input, &dir("assets", "/package")).unwrap()
    }

    fn emoji_input(path: String, output: &str) -> EmojiInput {
        EmojiInput {
            path,
            output: Some(out(output)),
            crop: None,
            trim: true,
            padding: 0.04,
            size: 128,
            outline: 0,
            outline_color: "#ffffff".into(),
        }
    }

    fn alpha(path: &str, x: u32, y: u32) -> u8 {
        load(Path::new(path)).unwrap().to_rgba8().get_pixel(x, y).0[3]
    }

    #[test]
    fn removes_a_flat_background_by_color() {
        let result = cutout("logo.png", Method::Auto, "logo-cutout.png");
        assert_eq!(result.method, "color");
        // The corners were the page's background; the check's box is kept.
        assert_eq!(alpha(&result.path, 0, 0), 0);
        assert_eq!(alpha(&result.path, 300, 300), 255);
        let subject = result.subject.unwrap();
        assert!(subject.left > 0.25 && subject.right < 0.75, "{subject:?}");
    }

    #[test]
    fn removes_a_photo_background_with_the_model() {
        let result = cutout("cat.jpg", Method::Auto, "cat-cutout.png");
        assert_eq!(result.method, "model");
        // The wall at the top left goes; the cat's face stays.
        assert!(alpha(&result.path, 40, 40) < 16);
        assert!(alpha(&result.path, 330, 220) > 240);
    }

    #[test]
    fn makes_a_square_emoji_under_slacks_limit() {
        let cut = cutout("logo.png", Method::Color, "logo-for-emoji.png");
        let answer = emoji(emoji_input(cut.path, "logo-emoji.png")).unwrap();
        let made = &answer;
        assert_eq!((made.width, made.height), (128, 128));
        assert!(made.bytes < SLACK_MAX_BYTES);
        // Trimmed and fitted: the subject reaches the padding on the sides
        // and the corners stay clear.
        assert_eq!(alpha(&made.path, 0, 0), 0);
        assert!(alpha(&made.path, 8, 64) > 0);
        assert!(Path::new(&made.preview).exists());
    }

    #[test]
    fn crops_to_a_region() {
        let mut input = emoji_input(image("logo.png"), "check.png");
        // Only the check's green box, on the left of the logo.
        input.crop = Some(Region { left: 0.28, top: 0.36, right: 0.47, bottom: 0.64 });
        let answer = emoji(input).unwrap();
        let pixel = load(Path::new(&answer.path)).unwrap().to_rgba8().get_pixel(20, 64).0;
        assert_eq!(pixel, [91, 140, 123, 255]);
    }

    #[test]
    fn draws_an_outline() {
        let cut = cutout("logo.png", Method::Color, "logo-for-outline.png");
        let mut input = emoji_input(cut.path, "outlined.png");
        input.outline = 3;
        input.outline_color = "#ff0000".into();
        let answer = emoji(input).unwrap();
        let made = load(Path::new(&answer.path)).unwrap().to_rgba8();
        assert!(made.pixels().any(|p| p.0 == [255, 0, 0, 255]));
    }

    #[test]
    fn refuses_a_bad_crop() {
        let mut input = emoji_input(image("logo.png"), "bad.png");
        input.crop = Some(Region { left: 0.6, top: 0.0, right: 0.4, bottom: 1.0 });
        let error = emoji(input).err().unwrap();
        assert!(format!("{error:?}").contains("left < right"), "{error:?}");
    }

    #[test]
    fn reports_a_missing_image() {
        let error = emoji(emoji_input("/volume/tmp/missing.png".into(), "x.png")).err().unwrap();
        assert!(format!("{error:?}").contains("cannot read /volume/tmp/missing.png"), "{error:?}");
    }
}
