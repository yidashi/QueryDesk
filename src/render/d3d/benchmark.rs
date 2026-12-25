//! Run separately on an interactive Windows desktop with --ignored --nocapture.
use super::*;
use egui::{Color32, Rect, pos2, vec2};
use std::time::Instant;
use winit::{
    application::ApplicationHandler,
    event_loop::{ActiveEventLoop, EventLoop},
    platform::windows::EventLoopBuilderExtWindows,
};

fn frame(
    ctx: &egui::Context,
    window: &Window,
    row: i32,
    scroll: i32,
) -> egui_directx11::RendererOutput {
    let size = window.inner_size();
    let dpi = window.scale_factor() as f32;
    let area = Rect::from_min_size(
        pos2(0., 0.),
        vec2(size.width as f32, size.height as f32) / dpi,
    );
    let mut input = egui::RawInput {
        screen_rect: Some(area),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(dpi);
    let output = ctx.run(input, |ctx| {
        let p = ctx.layer_painter(egui::LayerId::background());
        p.rect_filled(area, 0., Color32::WHITE);
        for i in 0..(area.height() / 24.).ceil() as i32 {
            let y = i as f32 * 24.;
            let fill = if i == row {
                Color32::LIGHT_BLUE
            } else if i % 2 == 0 {
                Color32::LIGHT_GRAY
            } else {
                Color32::WHITE
            };
            p.rect_filled(Rect::from_min_size(pos2(0., y), vec2(210., 24.)), 0., fill);
            p.text(
                pos2(5., y + 2.),
                egui::Align2::LEFT_TOP,
                format!("table_{:03}", scroll + i),
                egui::FontId::proportional(15.),
                Color32::BLACK,
            );
        }
    });
    egui_directx11::split_output(output).0
}

fn sample(events: &ActiveEventLoop) -> Result<()> {
    let window = events.create_window(
        Window::default_attributes()
            .with_title("QueryDesk WARP test")
            .with_inner_size(winit::dpi::PhysicalSize::new(1920, 1080)),
    )?;
    let ctx = egui::Context::default();
    let mut graphics = Graphics::open(&window, Driver::Warp)?;
    println!(
        "WARP {:?} dpi={}",
        window.inner_size(),
        window.scale_factor()
    );
    for kind in ["unchanged", "hover", "scroll"] {
        for i in 0..12 {
            graphics.paint(&window, &ctx, frame(&ctx, &window, i, i))?;
        }
        let start = Instant::now();
        for i in 0..90 {
            let (row, scroll) = match kind {
                "hover" => (i % 12, 0),
                "scroll" => (-1, i),
                _ => (-1, 0),
            };
            graphics.paint(&window, &ctx, frame(&ctx, &window, row, scroll))?;
        }
        println!(
            "{kind}: {:.2} ms/frame",
            start.elapsed().as_secs_f64() * 1000. / 90.
        );
    }
    verify_pixels(&window, &ctx, &mut graphics)
}

#[test]
#[ignore = "Requires an interactive Windows desktop"]
fn warp_redraw() -> Result<()> {
    struct Probe;
    impl ApplicationHandler for Probe {
        fn resumed(&mut self, events: &ActiveEventLoop) {
            sample(events).unwrap();
            events.exit();
        }
        fn window_event(
            &mut self,
            _: &ActiveEventLoop,
            _: winit::window::WindowId,
            _: winit::event::WindowEvent,
        ) {
        }
    }
    EventLoop::builder()
        .with_any_thread(true)
        .build()?
        .run_app(&mut Probe)?;
    Ok(())
}

// The sequential buffer survives Present. Copy only its real pixel bytes,
// ignoring row padding, so comparison also works at odd window widths.
fn pixels(graphics: &Graphics) -> Result<Vec<u8>> {
    // SAFETY: source and staging texture have identical dimensions and format.
    // The mapped pointer is only read until Unmap on this same context.
    unsafe {
        let source = graphics.chain.GetBuffer::<ID3D11Texture2D>(0)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.MiscFlags = 0;
        let mut staging = None;
        graphics
            .device
            .CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.unwrap();
        graphics.context.CopyResource(&staging, &source);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        graphics
            .context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let mut bytes = Vec::with_capacity((desc.Height * desc.Width * 4) as usize);
        for row in 0..desc.Height {
            let ptr = mapped
                .pData
                .cast::<u8>()
                .add((row * mapped.RowPitch) as usize);
            bytes.extend_from_slice(std::slice::from_raw_parts(ptr, desc.Width as usize * 4));
        }
        graphics.context.Unmap(&staging, 0);
        Ok(bytes)
    }
}

fn verify_pixels(window: &Window, ctx: &egui::Context, graphics: &mut Graphics) -> Result<()> {
    for (row, scroll) in [(0, 0), (1, 0), (4, 0), (-1, 0), (-1, 5), (2, 2)] {
        graphics.paint(window, ctx, frame(ctx, window, row, scroll))?;
        assert!(graphics.partial.is_some(), "partial updates disabled");
        let actual = pixels(graphics)?;
        assert!(actual.contains(&255) && actual.iter().any(|v| *v < 50));
        graphics.invalidate();
        graphics.paint(window, ctx, frame(ctx, window, row, scroll))?;
        let full = pixels(graphics)?;
        let different = actual.iter().zip(full).filter(|(a, b)| **a != *b).count();
        assert_eq!(
            different, 0,
            "partial vs full frame (row={row}, scroll={scroll})"
        );
    }
    println!("Pixel comparisons passed");
    Ok(())
}
