#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use querydesk::{db, model};
#[cfg(any(windows, test))]
mod render;
mod runtime;
mod sql;
mod tabs;
mod ui;
mod update;
mod vault;
use egui::*;

fn appearance(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let system = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let paths = [
        format!(r"{system}\Fonts\msyh.ttc"),
        format!(r"{system}\Fonts\simhei.ttf"),
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".into(),
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf".into(),
        "/System/Library/Fonts/PingFang.ttc".into(),
        "/System/Library/Fonts/STHeiti Light.ttc".into(),
        "/System/Library/Fonts/STHeiti Medium.ttc".into(),
        "/System/Library/Fonts/Hiragino Sans GB.ttc".into(),
        "/System/Library/Fonts/Supplemental/Songti.ttc".into(),
    ];
    // Keep one shared copy for all pixel scales. Owned epaint fonts clone the whole TTC.
    static CJK: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    if let Some(bytes) = CJK.get_or_init(|| paths.iter().find_map(|p| std::fs::read(p).ok())) {
        fonts
            .font_data
            .insert("cjk".into(), FontData::from_static(bytes).into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push("cjk".into());
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(Theme::Light);
    ctx.set_visuals(Visuals::light());
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(7., 5.);
        s.spacing.button_padding = vec2(9., 4.);
        s.spacing.interact_size.y = 25.;
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(14.));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
        s.text_styles
            .insert(TextStyle::Monospace, FontId::monospace(15.));
        s.visuals.panel_fill = Color32::WHITE;
        s.visuals.window_fill = Color32::WHITE;
        s.spacing.menu_margin = Margin::same(7);
        s.visuals.menu_corner_radius = CornerRadius::same(7);
        s.visuals.window_stroke = Stroke::new(1., Color32::from_rgb(210, 221, 234));
        s.visuals.popup_shadow = epaint::Shadow {
            offset: [0, 5],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(40),
        };
        s.visuals.extreme_bg_color = Color32::from_rgb(249, 251, 253);
        s.visuals.faint_bg_color = Color32::from_rgb(246, 249, 251);
        s.visuals.selection.bg_fill = Color32::from_rgb(187, 226, 248);
        s.visuals.selection.stroke = Stroke::new(1., Color32::from_rgb(16, 91, 155));
        s.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(240, 244, 248);
        s.visuals.widgets.inactive.bg_stroke = Stroke::new(1., Color32::from_rgb(222, 229, 238));
        s.visuals.widgets.inactive.corner_radius = CornerRadius::same(4);
        s.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(224, 237, 251);
        s.visuals.widgets.hovered.bg_stroke = Stroke::new(1., Color32::from_rgb(137, 180, 226));
        s.visuals.widgets.active.bg_stroke = Stroke::new(1., Color32::from_rgb(53, 126, 205));
        s.visuals.widgets.hovered.expansion = 0.;
        s.visuals.widgets.active.expansion = 0.;
        s.visuals.widgets.noninteractive.bg_stroke =
            Stroke::new(1., Color32::from_rgb(217, 225, 233));
        s.visuals.override_text_color = Some(Color32::from_rgb(32, 49, 68));
    });
}
fn viewport() -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title("QueryDesk")
        .with_icon(IconData {
            rgba: include_bytes!(concat!(env!("OUT_DIR"), "/logo.rgba")).to_vec(),
            width: 64,
            height: 64,
        })
        .with_inner_size([1150., 730.])
        .with_min_inner_size([890., 540.])
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    render::run()
}

#[cfg(not(windows))]
fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: viewport(),
        ..Default::default()
    };
    eframe::run_native(
        "QueryDesk",
        options,
        Box::new(|cc| {
            appearance(&cc.egui_ctx);
            Ok(Box::new(ui::App::new()))
        }),
    )
}

#[test]
fn late_response_is_ignored() {
    let mut counter = runtime::Counter::default();
    let old = counter.next();
    let new = counter.next();
    assert_ne!(old, new);
    assert!(!runtime::matches(Some(new), old));
    assert!(runtime::matches(Some(new), new));
    assert!(!runtime::matches(None, new));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_renders_chinese_labels() {
    let ctx = Context::default();
    appearance(&ctx);
    let _ = ctx.run(RawInput::default(), |ctx| {
        assert!(ctx.fonts(|fonts| {
            fonts.has_glyphs(&FontId::proportional(14.), "新建连接对象查询字段注释")
        }));
    });
}
