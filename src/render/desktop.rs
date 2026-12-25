//! Single-window integration. A disconnected desktop can lose its DXGI device;
//! the window, editor state and database workers outlive that device.
use super::diagnostics::{self, record};
use super::{Driver, choose, d3d::Graphics};
use anyhow::Result;
use egui::{Context, ViewportCommand, ViewportEvent, ViewportId};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        System::RemoteDesktop::*,
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION},
    },
    core::PWSTR,
};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

const WARP_TITLE: &str = "QueryDesk  ·  软件渲染 (WARP)";

fn software_ui(window: &Window, ctx: &Context) {
    window.set_title(WARP_TITLE);
    // Avoid a sequence of intermediate hover and focus-scroll frames on RDP.
    ctx.style_mut(|style| {
        style.animation_time = 0.001;
        style.scroll_animation = egui::style::ScrollAnimation::none();
    });
}

fn remote_session() -> bool {
    // SAFETY: WTS returns a USHORT, not a string, for WTSClientProtocolType.
    // Read only the current session and free the system allocation once.
    unsafe {
        let mut buffer = PWSTR::null();
        let mut len = 0;
        if WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSClientProtocolType,
            &mut buffer,
            &mut len,
        )
        .is_ok()
            && !buffer.is_null()
        {
            let remote = len >= 2 && buffer.0.read_unaligned() != 0;
            WTSFreeMemory(buffer.0.cast());
            if remote {
                return true;
            }
        }
        GetSystemMetrics(SM_REMOTESESSION) != 0
    }
}

struct Desktop {
    graphics: Option<Graphics>,
    input: egui_winit::State,
    ctx: Context,
    app: crate::ui::App,
    window: Window,
    closing: bool,
    presented: bool,
    retry_at: Option<Instant>,
}

impl Desktop {
    fn open(events: &ActiveEventLoop, ctx: Context) -> Result<Self> {
        let window = egui_winit::create_window(&ctx, events, &crate::viewport())?;
        window.set_maximized(true);
        let forced = std::env::args_os().any(|arg| arg == "--software");
        let remote = remote_session();
        record(&format!("window ready remote={remote} forced={forced}"));
        let graphics = choose(remote, forced, |mode| {
            record(&format!("opening {mode:?}"));
            Graphics::open(&window, mode).inspect_err(|e| record(&format!("{mode:?} error {e:#}")))
        })?;
        if graphics.driver == Driver::Warp {
            software_ui(&window, &ctx);
        }
        let input = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        window.request_redraw();
        Ok(Self {
            graphics: Some(graphics),
            ctx,
            input,
            app: crate::ui::App::new(),
            window,
            closing: false,
            presented: false,
            retry_at: None,
        })
    }

    fn redraw(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let size = self.window.inner_size();
        if (size.width == 0 || size.height == 0 || self.window.is_minimized() == Some(true))
            && !self.closing
        {
            return Ok(());
        }
        let info = self
            .input
            .egui_input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default();
        egui_winit::update_viewport_info(info, &self.ctx, &self.window, !self.presented);
        let closing = std::mem::take(&mut self.closing);
        if closing {
            info.events.push(ViewportEvent::Close);
        }
        let raw = self.input.take_egui_input(&self.window);
        let output = self.ctx.run(raw, |ctx| self.app.draw(ctx));
        let (mut paint, platform, viewports) = egui_directx11::split_output(output);
        self.input.handle_platform_output(&self.window, platform);
        let commands = &viewports[&ViewportId::ROOT].commands;
        if closing && !commands.contains(&ViewportCommand::CancelClose) {
            events.exit();
            return Ok(());
        }
        // A menu exit goes through the same unsaved-work check as the title bar.
        if commands.contains(&ViewportCommand::Close) {
            self.closing = true;
            self.window.request_redraw();
        }
        if self.window.is_minimized() == Some(true) || size.width == 0 || size.height == 0 {
            self.window.set_minimized(false);
            self.window.request_redraw();
            return Ok(());
        }
        let recovering = self.graphics.is_none();
        if recovering {
            if self.retry_at.is_some_and(|at| at > Instant::now()) {
                return Ok(());
            }
            self.graphics = Some(Graphics::open(&self.window, Driver::Warp)?);
            software_ui(&self.window, &self.ctx);
            // QueryDesk draws vector primitives and the managed font atlas only.
            // A replacement device needs the whole atlas, not just new glyphs.
            let atlas = self.ctx.fonts(|fonts| fonts.image());
            paint.textures_delta.set = vec![(
                egui::TextureId::default(),
                egui::epaint::ImageDelta::full(atlas, egui::TextureOptions::LINEAR),
            )];
        }
        let graphics = self.graphics.as_mut().expect("device initialized");
        graphics.paint(&self.window, &self.ctx, paint)?;
        if !self.presented || recovering {
            record(&format!("frame presented {:?}", graphics.driver));
        }
        if !self.presented {
            crate::update::cleanup_after_update();
        }
        self.presented = true;
        self.retry_at = None;
        Ok(())
    }
}

#[derive(Default)]
struct Runner {
    ctx: Context,
    desktop: Option<Desktop>,
    next: Option<Instant>,
    failure: Option<anyhow::Error>,
    frame_due: Option<Instant>,
    cursor: Option<winit::dpi::PhysicalPosition<f64>>,
}

impl ApplicationHandler<Instant> for Runner {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.desktop.is_some() {
            return;
        }
        match Desktop::open(events, self.ctx.clone()) {
            Ok(d) => self.desktop = Some(d),
            Err(err) => {
                self.failure = Some(err);
                events.exit();
            }
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(d) = self.desktop.as_mut().filter(|d| d.window.id() == id) else {
            return;
        };
        if matches!(event, WindowEvent::RedrawRequested) {
            // Keep the newest input while coalescing busy RDP mouse streams.
            // No timer runs when there is nothing to draw.
            let now = Instant::now();
            if let (Some(due), Some(graphics)) = (self.frame_due, &d.graphics)
                && super::defer_frame(graphics.driver, d.closing, now, due)
            {
                self.next = Some(due);
                return;
            }
            self.frame_due = Some(now + Duration::from_secs_f64(1. / 30.));
            if let Err(err) = d.redraw(events) {
                let hardware = d
                    .graphics
                    .as_ref()
                    .is_some_and(|g| g.driver == Driver::Hardware);
                if d.retry_at.is_none() {
                    record(&format!("render error {err:#}"));
                }
                d.graphics = None;
                if hardware {
                    d.window.request_redraw();
                } else if d.presented {
                    // A remote reconnect can temporarily make even WARP unavailable.
                    d.window.set_title("QueryDesk  ·  正在恢复软件渲染…");
                    let retry = Instant::now() + Duration::from_secs(1);
                    d.retry_at = Some(retry);
                    self.next = Some(retry);
                } else {
                    self.failure = Some(err);
                    events.exit();
                }
            }
            return;
        }
        if matches!(
            event,
            WindowEvent::Focused(true)
                | WindowEvent::Resized(_)
                | WindowEvent::Occluded(false)
                | WindowEvent::ScaleFactorChanged { .. }
        ) && let Some(graphics) = &mut d.graphics
        {
            graphics.invalidate();
        }
        match &event {
            WindowEvent::CloseRequested => d.closing = true,
            // A click, keystroke or IME commit should not have to wait for
            // the next hover frame. Continuous motion remains rate limited.
            WindowEvent::MouseInput { .. }
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::Ime(winit::event::Ime::Commit(_)) => self.frame_due = None,
            WindowEvent::CursorMoved { position, .. } => {
                if self.cursor.replace(*position) == Some(*position) {
                    return;
                }
            }
            WindowEvent::CursorLeft { .. }
            | WindowEvent::CursorEntered { .. }
            | WindowEvent::ScaleFactorChanged { .. }
            | WindowEvent::Focused(_) => {
                self.cursor = None;
            }
            _ => {}
        }
        if matches!(event, WindowEvent::Focused(true))
            && d.graphics
                .as_ref()
                .is_some_and(|g| g.driver == Driver::Hardware)
            && remote_session()
        {
            record("remote session detected, switching to Warp");
            d.graphics = None;
            d.window.request_redraw();
        }
        if d.input.on_window_event(&d.window, &event).repaint {
            d.window.request_redraw();
        }
    }
    fn user_event(&mut self, _: &ActiveEventLoop, at: Instant) {
        self.next = Some(self.next.map_or(at, |old| old.min(at)));
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let Some(d) = &self.desktop else { return };
        let now = Instant::now();
        if self.next.is_some_and(|next| next <= now) {
            self.next = None;
            d.window.request_redraw();
        }
        if let Some(retry) = d.retry_at
            && retry > now
        {
            self.next = Some(self.next.map_or(retry, |old| old.min(retry)));
        }
        events.set_control_flow(self.next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

fn start() -> Result<()> {
    let events = EventLoop::<Instant>::with_user_event().build()?;
    let proxy = events.create_proxy();
    let mut runner = Runner::default();
    record("event loop ready");
    crate::appearance(&runner.ctx);
    runner.ctx.set_request_repaint_callback(move |info| {
        if let Some(at) = Instant::now().checked_add(info.delay) {
            let _ = proxy.send_event(at);
        }
    });
    events.run_app(&mut runner)?;
    if let Some(err) = runner.failure {
        return Err(err);
    }
    Ok(())
}

pub(crate) fn run() -> std::process::ExitCode {
    diagnostics::init();
    if let Err(err) = start() {
        record(&format!("startup error {err:#}"));
        rfd::MessageDialog::new().set_title("QueryDesk · 启动失败")
            .set_level(rfd::MessageLevel::Error)
            .set_description(format!("无法打开 QueryDesk。请确认当前会话具有 Windows 桌面体验，且 Direct3D 11 和 WARP 可用。\n\n{err:#}")).show();
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::platform::windows::EventLoopBuilderExtWindows;

    #[test]
    #[ignore = "Needs an interactive Windows desktop"]
    fn lost_target_restores_draft_in_warp_and_preserves_exit_confirmation() -> Result<()> {
        struct Probe(Runner);
        impl ApplicationHandler<Instant> for Probe {
            fn resumed(&mut self, events: &ActiveEventLoop) {
                self.0.resumed(events);
                let d = self.0.desktop.as_mut().expect("create test window");
                let id = d.window.id();
                d.app.seed_draft();
                d.redraw(events).unwrap();
                assert!(d.presented);
                let initial = d.graphics.as_mut().unwrap();
                println!("First frame: {:?}", initial.driver);
                initial.remove_target();
                self.0
                    .window_event(events, id, WindowEvent::RedrawRequested);
                let d = self.0.desktop.as_mut().unwrap();
                assert!(d.graphics.is_none());
                d.retry_at = None;
                d.redraw(events).unwrap();
                assert_eq!(d.graphics.as_ref().unwrap().driver, Driver::Warp);
                assert!(
                    d.ctx
                        .fonts(|f| f.has_glyphs(&egui::FontId::proportional(14.), "查询草稿"))
                );
                // Exercise a real buffer resize while running on WARP.
                d.window.set_maximized(false);
                let _ = d
                    .window
                    .request_inner_size(winit::dpi::LogicalSize::new(1050., 650.));
                d.redraw(events).unwrap();
                assert!(!events.exiting());
                self.0.window_event(events, id, WindowEvent::CloseRequested);
                self.0
                    .window_event(events, id, WindowEvent::RedrawRequested);
                assert!(
                    !events.exiting(),
                    "the open query must block an unconfirmed exit"
                );
                assert!(self.0.failure.is_none());
                events.exit();
            }
            fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        }
        let events = EventLoop::<Instant>::with_user_event()
            .with_any_thread(true)
            .build()?;
        let mut probe = Probe(Runner::default());
        crate::appearance(&probe.0.ctx);
        events.run_app(&mut probe)?;
        Ok(())
    }
}
