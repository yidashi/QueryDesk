//! Keep light-theme text contrast consistent across the two egui renderers.
use egui::{FontImage, ecolor::linear_f32_from_gamma_u8};
use std::sync::OnceLock;

pub(super) fn adjust_font(image: &mut FontImage) {
    // egui_glow blends gamma-adjusted coverage in sRGB. egui-directx11
    // uploads raw coverage and blends in linear light. Match the former
    // using our standard dark text on white as the reference, without
    // changing the font's metrics. Precompute once for all atlas updates.
    const LEVELS: usize = 1024;
    static COVERAGE: OnceLock<[f32; LEVELS + 1]> = OnceLock::new();
    let table = COVERAGE.get_or_init(|| {
        let ramp = FontImage {
            size: [LEVELS + 1, 1],
            pixels: (0..=LEVELS).map(|i| i as f32 / LEVELS as f32).collect(),
        };
        let ink = 49;
        let mut values = [0.; LEVELS + 1];
        for (value, color) in values.iter_mut().zip(ramp.srgba_pixels(None)) {
            let reference = 255. - (255 - ink) as f32 * (color.a() as f32 / 255.);
            *value = (1. - linear_f32_from_gamma_u8(reference.round() as u8))
                / (1. - linear_f32_from_gamma_u8(ink));
        }
        values
    });
    for alpha in &mut image.pixels {
        *alpha = table[((*alpha * LEVELS as f32).round() as usize).min(LEVELS)];
    }
}
