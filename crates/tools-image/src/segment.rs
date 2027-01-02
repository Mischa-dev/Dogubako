//! Background removal on Dogubako's shared model runner (`dogubako-infer`):
//! rembg's U²-Net and IS-Net models, run in-process with rembg's own pre- and
//! post-processing, so results match rembg without Python.

use dogubako_core::prelude::*;
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, RgbaImage};
use std::path::Path;

/// Input size and per-channel normalization of each rembg model.
pub fn model_input(model: &str) -> Option<(u32, [f32; 3], [f32; 3])> {
    const IMAGENET: ([f32; 3], [f32; 3]) = ([0.485, 0.456, 0.406], [0.229, 0.224, 0.225]);
    const HALF: ([f32; 3], [f32; 3]) = ([0.5, 0.5, 0.5], [1.0, 1.0, 1.0]);
    Some(match model {
        "u2net" | "u2netp" | "u2net_human_seg" | "silueta" => (320, IMAGENET.0, IMAGENET.1),
        "isnet-general-use" | "isnet-anime" => (1024, HALF.0, HALF.1),
        _ => return None,
    })
}

/// NCHW float input the way rembg builds it: Lanczos resize to a square,
/// scale by the brightest value, then normalize each channel.
pub fn preprocess(img: &DynamicImage, size: u32, mean: [f32; 3], std: [f32; 3]) -> Vec<f32> {
    let rgb = img.resize_exact(size, size, FilterType::Lanczos3).to_rgb8();
    let max = rgb.as_raw().iter().copied().max().unwrap_or(0).max(1) as f32;
    let plane = (size * size) as usize;
    let mut out = vec![0f32; 3 * plane];
    for (i, p) in rgb.pixels().enumerate() {
        for c in 0..3 {
            out[c * plane + i] = (p[c] as f32 / max - mean[c]) / std[c];
        }
    }
    out
}

/// The first channel of the model's first output, stretched to 0..=255 and
/// resized back to the photo (rembg's min-max normalization).
pub fn mask_from_output(pred: &[f32], size: u32, width: u32, height: u32) -> GrayImage {
    let plane = &pred[..(size * size) as usize];
    let (mi, ma) = plane
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let span = if ma > mi { ma - mi } else { 1.0 };
    let small = GrayImage::from_fn(size, size, |x, y| {
        let v = (plane[(y * size + x) as usize] - mi) / span;
        image::Luma([(v.clamp(0.0, 1.0) * 255.0) as u8])
    });
    image::imageops::resize(&small, width, height, FilterType::Lanczos3)
}

/// Run `model_file` (a rembg model named `model`) on `img` and return its mask.
pub fn mask(model: &str, model_file: &Path, img: &DynamicImage) -> ToolResult<GrayImage> {
    let (size, mean, std) = model_input(model)
        .ok_or_else(|| ToolError::invalid("model", format!("unknown model '{model}'")))?;
    let input = dogubako_infer::Tensor32::new(
        vec![1, 3, size as usize, size as usize],
        preprocess(img, size, mean, std),
    )?;
    let out = dogubako_infer::run(model_file, vec![input])?;
    let first = out
        .first()
        .ok_or_else(|| ToolError::failed("the model returned no output"))?;
    if first.data.len() < (size * size) as usize {
        return Err(ToolError::failed(format!(
            "unexpected model output shape {:?}",
            first.shape
        )));
    }
    Ok(mask_from_output(
        &first.data,
        size,
        img.width(),
        img.height(),
    ))
}

/// The photo with the mask as its alpha channel.
pub fn cutout(img: &DynamicImage, mask: &GrayImage) -> RgbaImage {
    let mut out = img.to_rgba8();
    for (p, m) in out.pixels_mut().zip(mask.pixels()) {
        p[3] = ((p[3] as u16 * m[0] as u16) / 255) as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offered_model_has_its_input() {
        for m in [
            "u2net",
            "u2netp",
            "u2net_human_seg",
            "silueta",
            "isnet-general-use",
            "isnet-anime",
        ] {
            assert!(model_input(m).is_some(), "{m}");
        }
    }

    #[test]
    fn preprocess_matches_rembg_layout() {
        let img =
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(4, 4, image::Rgb([255, 0, 128])));
        let (size, mean, std) = model_input("u2net").unwrap();
        let t = preprocess(&img, size, mean, std);
        let plane = (size * size) as usize;
        assert_eq!(t.len(), 3 * plane);
        // Planar RGB: every red value first, scaled by the brightest value (255).
        assert!((t[0] - (1.0 - 0.485) / 0.229).abs() < 1e-3);
        assert!((t[plane] - (0.0 - 0.456) / 0.224).abs() < 1e-3);
    }

    #[test]
    fn mask_is_stretched_and_resized() {
        let pred: Vec<f32> = (0..4).map(|i| i as f32).collect();
        let m = mask_from_output(&pred, 2, 2, 2);
        assert_eq!(m.get_pixel(0, 0)[0], 0);
        assert_eq!(m.get_pixel(1, 1)[0], 255);
    }
}
