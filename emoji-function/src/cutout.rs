//! Background removal: by a segmentation model for photos, or by flood
//! filling the flat color around a logo or illustration.

use std::collections::VecDeque;
use std::path::Path;

use image::imageops::{self, FilterType};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use rten::Model;
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;

/// U²-Net's input side.
const SIDE: u32 = 320;

pub fn has_transparency(image: &RgbaImage) -> bool {
    image.pixels().any(|p| p.0[3] < 250)
}

/// The border's color, if nearly all of the border is that one color.
pub fn flat_border(image: &RgbaImage, tolerance: f32) -> Option<[u8; 3]> {
    let border = border_pixels(image);
    let mut channels: [Vec<u8>; 3] = Default::default();
    for &(x, y) in &border {
        let p = image.get_pixel(x, y).0;
        for c in 0..3 {
            channels[c].push(p[c]);
        }
    }
    let color = channels.map(|mut v| {
        v.sort_unstable();
        v[v.len() / 2]
    });
    let close = border.iter().filter(|&&(x, y)| distance(image.get_pixel(x, y), color) <= tolerance).count();
    (close as f32 >= border.len() as f32 * 0.9).then_some(color)
}

/// Clears the pixels connected to the border whose color is within
/// `tolerance` of the border's, and fades the ones just past it.
pub fn by_color(image: &RgbaImage, tolerance: f32) -> RgbaImage {
    let mut out = image.clone();
    let Some(color) = flat_border(image, tolerance).or_else(|| flat_border(image, f32::MAX)) else {
        return out;
    };
    let (w, h) = image.dimensions();
    let mut background = vec![false; (w * h) as usize];
    let mut queue: VecDeque<(u32, u32)> = border_pixels(image).into_iter().collect();
    while let Some((x, y)) = queue.pop_front() {
        let i = (y * w + x) as usize;
        if background[i] || distance(image.get_pixel(x, y), color) > tolerance {
            continue;
        }
        background[i] = true;
        for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
            let (nx, ny) = (x as i32 + dx, y as i32 + dy);
            if nx >= 0 && ny >= 0 && (nx as u32) < w && (ny as u32) < h {
                queue.push_back((nx as u32, ny as u32));
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let pixel = out.get_pixel_mut(x, y);
            if background[i] {
                pixel.0[3] = 0;
                continue;
            }
            // Antialiased edges blend into the background: the closer a
            // pixel next to it is to the background's color, the more it
            // fades.
            let next_to_background = [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)].iter().any(|(dx, dy)| {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                nx >= 0 && ny >= 0 && (nx as u32) < w && (ny as u32) < h && background[(ny as u32 * w + nx as u32) as usize]
            });
            if next_to_background {
                let d = distance(pixel, color);
                let alpha = ((d - tolerance) / (tolerance * 2.0)).clamp(0.0, 1.0);
                pixel.0[3] = (alpha * 255.0).round().max(64.0) as u8;
            }
        }
    }
    out
}

/// Runs U²-Net (the small u2netp) and uses its mask as alpha.
pub fn by_model(image: &RgbaImage, model: &Path) -> Result<RgbaImage, String> {
    let model = Model::load_file(model).map_err(|e| format!("cannot load the model: {e}"))?;
    let (w, h) = image.dimensions();
    let small = imageops::resize(image, SIDE, SIDE, FilterType::Triangle);
    // rembg divides by the image's brightest value, then normalizes with
    // ImageNet's mean and deviation.
    let max = small.pixels().flat_map(|p| [p.0[0], p.0[1], p.0[2]]).max().unwrap_or(255).max(1) as f32;
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
    let plane = (SIDE * SIDE) as usize;
    let mut input = vec![0.0f32; 3 * plane];
    for (i, p) in small.pixels().enumerate() {
        for c in 0..3 {
            input[c * plane + i] = (p.0[c] as f32 / max - MEAN[c]) / STD[c];
        }
    }
    let input = NdTensor::from_data([1, 3, SIDE as usize, SIDE as usize], input);
    let output: NdTensor<f32, 4> = model
        .run_one(input.into(), None)
        .map_err(|e| format!("the model failed: {e}"))?
        .try_into()
        .map_err(|e| format!("the model gave an unexpected output: {e:?}"))?;
    let mask = output.slice((0, 0)).to_vec();
    let (lo, hi) = mask.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let span = (hi - lo).max(1e-6);
    let mask = GrayImage::from_fn(SIDE, SIDE, |x, y| {
        let v = (mask[(y * SIDE + x) as usize] - lo) / span;
        Luma([(v * 255.0).round() as u8])
    });
    let mask = imageops::resize(&mask, w, h, FilterType::Triangle);
    let mut out = image.clone();
    for (pixel, m) in out.pixels_mut().zip(mask.pixels()) {
        // Sharpen the soft mask a little so the edge doesn't halo.
        let a = (m.0[0] as f32 / 255.0 - 0.1) / 0.8;
        let a = a.clamp(0.0, 1.0);
        let a = a * a * (3.0 - 2.0 * a);
        pixel.0[3] = ((pixel.0[3] as f32) * a).round() as u8;
    }
    Ok(out)
}

/// The box around pixels that aren't nearly transparent: left, top, right,
/// bottom, right and bottom exclusive.
pub fn opaque_bounds(image: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    bounds(image, |p| p.0[3] > 16)
}

/// Cuts away transparent margins, or, in an opaque image, margins of the
/// border's flat color.
pub fn trim(image: &RgbaImage) -> RgbaImage {
    let found = if has_transparency(image) {
        opaque_bounds(image)
    } else if let Some(color) = flat_border(image, 24.0) {
        bounds(image, |p| distance(p, color) > 24.0)
    } else {
        None
    };
    match found {
        Some((x0, y0, x1, y1)) => imageops::crop_imm(image, x0, y0, x1 - x0, y1 - y0).to_image(),
        None => image.clone(),
    }
}

fn bounds(image: &RgbaImage, keep: impl Fn(&Rgba<u8>) -> bool) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in image.enumerate_pixels() {
        if keep(p) {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    (x0 < x1).then_some((x0, y0, x1, y1))
}

fn border_pixels(image: &RgbaImage) -> Vec<(u32, u32)> {
    let (w, h) = image.dimensions();
    let mut v = Vec::with_capacity(2 * (w + h) as usize);
    for x in 0..w {
        v.push((x, 0));
        v.push((x, h - 1));
    }
    for y in 1..h.saturating_sub(1) {
        v.push((0, y));
        v.push((w - 1, y));
    }
    v
}

fn distance(p: &Rgba<u8>, c: [u8; 3]) -> f32 {
    let d = |i: usize| p.0[i] as f32 - c[i] as f32;
    (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt()
}
