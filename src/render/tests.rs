use super::*;
#[test]
fn remote_and_forced_sessions_skip_hardware_entirely() {
    for (remote, forced) in [(true, false), (false, true), (true, true)] {
        let mut calls = vec![];
        let selected = choose(remote, forced, |mode| {
            calls.push(mode);
            Ok(mode)
        })
        .unwrap();
        assert_eq!(selected, Driver::Warp);
        assert_eq!(calls, [Driver::Warp]);
    }
}
#[test]
fn local_prefers_hardware_and_retries_once_on_failure() {
    assert_eq!(choose(false, false, Ok).unwrap(), Driver::Hardware);
    let mut calls = vec![];
    let selected = choose(false, false, |mode| {
        calls.push(mode);
        anyhow::ensure!(mode != Driver::Hardware, "unsupported adapter");
        Ok(mode)
    })
    .unwrap();
    assert_eq!(selected, Driver::Warp);
    assert_eq!(calls, [Driver::Hardware, Driver::Warp]);
}
#[test]
fn failed_software_initialization_does_not_loop() {
    let mut attempts = 0;
    let result = choose(false, false, |mode| -> anyhow::Result<()> {
        attempts += 1;
        anyhow::bail!("missing {mode:?}")
    });
    assert_eq!(attempts, 2);
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("Hardware") && error.contains("Warp"));
}

#[test]
fn only_software_frames_are_limited_and_never_delay_close() {
    let now = std::time::Instant::now();
    let due = now + std::time::Duration::from_millis(34);
    assert!(defer_frame(Driver::Warp, false, now, due));
    assert!(!defer_frame(Driver::Warp, false, due, due));
    assert!(!defer_frame(Driver::Warp, true, now, due));
    assert!(!defer_frame(Driver::Hardware, false, now, due));
}

use super::damage::{Damage, History};
use egui::{Color32, Rect, Shape, epaint::ClippedShape, pos2, vec2};
fn tile(x: f32) -> ClippedShape {
    ClippedShape {
        clip_rect: Rect::EVERYTHING,
        shape: Shape::rect_filled(
            Rect::from_min_size(pos2(x, 10.), vec2(20., 15.)),
            0.,
            Color32::LIGHT_BLUE,
        ),
    }
}
#[test]
fn unchanged_frames_skip_but_scale_texture_and_restore_require_full_redraw() {
    let mut history = History::default();
    let shapes = [tile(40.)];
    assert_eq!(history.update(&shapes, 1., false), Damage::Full);
    assert_eq!(history.update(&shapes, 1., false), Damage::None);
    assert_eq!(history.update(&shapes, 1.5, false), Damage::Full);
    assert_eq!(history.update(&shapes, 1.5, true), Damage::Full);
    history.invalidate();
    assert_eq!(history.update(&shapes, 1.5, false), Damage::Full);
}

#[test]
fn damage_covers_both_positions_and_deletions_without_unrelated_content() {
    let mut history = History::default();
    history.update(&[tile(0.), tile(50.), tile(900.)], 2., false);
    let Damage::Region(r) = history.update(&[tile(0.), tile(100.), tile(900.)], 2., false) else {
        panic!()
    };
    assert!(r.contains(pos2(49., 9.)) && r.contains(pos2(121., 26.)));
    assert!(r.left() > 20. && r.right() < 150.);
    let Damage::Region(r) = history.update(&[tile(0.), tile(900.)], 2., false) else {
        panic!()
    };
    assert!(r.contains(pos2(100., 10.)) && r.right() < 150.);
}

#[test]
fn changing_clip_clears_old_pixels_and_limits_new_damage() {
    let mut history = History::default();
    let mut t = tile(40.);
    t.clip_rect = Rect::from_min_max(pos2(45., 0.), pos2(49., 40.));
    history.update(&[t.clone()], 1., false);
    t.clip_rect = t.clip_rect.translate(vec2(6., 0.));
    let Damage::Region(r) = history.update(&[t], 1., false) else {
        panic!()
    };
    assert!(r.contains(pos2(45., 10.)) && r.contains(pos2(55., 21.)));
    assert!(!r.contains(pos2(39., 10.)));
}

#[test]
fn d3d_glyph_edges_match_the_previous_light_theme_contrast() {
    let coverage = vec![0., 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 1.];
    let mut image = egui::FontImage {
        size: [coverage.len(), 1],
        pixels: coverage,
    };
    let expected: Vec<_> = image
        .srgba_pixels(None)
        .map(|p| p.a() as f32 / 255.)
        .collect();
    super::text::adjust_font(&mut image);
    assert_eq!(image.pixels[0], 0.);
    assert_eq!(*image.pixels.last().unwrap(), 1.);
    assert!(image.pixels.windows(2).all(|a| a[0] <= a[1]));
    for (&alpha, opacity) in image.pixels.iter().zip(expected) {
        let ink = egui::ecolor::linear_f32_from_gamma_u8(49);
        let displayed = egui::ecolor::gamma_u8_from_linear_f32(1. - alpha * (1. - ink));
        let reference = 255. - (255. - 49.) * opacity;
        assert!((displayed as f32 - reference).abs() <= 2.);
    }
}
