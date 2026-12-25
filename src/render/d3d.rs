use super::{
    Driver,
    damage::{Damage, History},
};
use anyhow::{Context, Result, bail};
use windows::{
    Win32::{
        Foundation::{DXGI_STATUS_OCCLUDED, HWND, RECT},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{BOOL, Interface},
};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

struct PartialPaint {
    ctx: ID3D11DeviceContext1,
    chain: IDXGISwapChain1,
    history: History,
}

pub(super) struct Graphics {
    partial: Option<PartialPaint>,
    pub driver: Driver,
    renderer: egui_directx11::Renderer,
    target: Option<ID3D11RenderTargetView>,
    chain: IDXGISwapChain,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    size: [u32; 2],
}

impl Graphics {
    pub fn open(window: &Window, driver: Driver) -> Result<Self> {
        if driver == Driver::Warp {
            // A single sequential buffer keeps all undamaged pixels between presents.
            // Retain the original discard path on desktops without this support.
            if let Ok(graphics) = Self::create(window, driver, DXGI_SWAP_EFFECT_SEQUENTIAL) {
                return Ok(graphics);
            }
        }
        Self::create(window, driver, DXGI_SWAP_EFFECT_DISCARD)
    }

    fn create(window: &Window, driver: Driver, effect: DXGI_SWAP_EFFECT) -> Result<Self> {
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            bail!("缺少 Win32 窗口句柄");
        };
        let hwnd = HWND(handle.hwnd.get() as _);
        let size = window.inner_size();
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Width: size.width.max(1),
                Height: size.height.max(1),
                Format: DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
                ..Default::default()
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 1,
            OutputWindow: hwnd,
            Windowed: BOOL(1),
            SwapEffect: effect,
            ..Default::default()
        };
        let kind = match driver {
            Driver::Hardware => D3D_DRIVER_TYPE_HARDWARE,
            Driver::Warp => D3D_DRIVER_TYPE_WARP,
        };
        let (mut device, mut context, mut chain) = (None, None, None);
        // SAFETY: the application owns this HWND until after Graphics drops.
        // All output slots live through the call and are checked before use.
        unsafe {
            D3D11CreateDeviceAndSwapChain(
                None,
                kind,
                Default::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&desc),
                Some(&mut chain),
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.context("无法创建 D3D11 设备")?;
        let context = context.context("无法创建 D3D11 上下文")?;
        let chain = chain.context("无法创建 DXGI 交换链")?;
        // SAFETY: use the factory that owns this window's swap chain.
        unsafe {
            chain
                .GetParent::<IDXGIFactory>()?
                .MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
        }
        let target = Some(Self::target(&chain, &device)?);
        let partial = if effect == DXGI_SWAP_EFFECT_SEQUENTIAL {
            Some(PartialPaint {
                ctx: context.cast()?,
                chain: chain.cast()?,
                history: History::default(),
            })
        } else {
            None
        };
        Ok(Self {
            partial,
            driver,
            renderer: egui_directx11::Renderer::new(&device)?,
            target,
            chain,
            context,
            device,
            size: [desc.BufferDesc.Width, desc.BufferDesc.Height],
        })
    }

    fn target(chain: &IDXGISwapChain, device: &ID3D11Device) -> Result<ID3D11RenderTargetView> {
        let mut view = None;
        // SAFETY: back buffer zero belongs to this device. Create a matching view.
        unsafe {
            let buffer = chain.GetBuffer::<ID3D11Texture2D>(0)?;
            device.CreateRenderTargetView(&buffer, None, Some(&mut view))?;
        }
        view.context("无法创建绘制目标")
    }

    pub fn invalidate(&mut self) {
        if let Some(p) = &mut self.partial {
            p.history.invalidate();
        }
    }

    pub fn paint(
        &mut self,
        window: &Window,
        ctx: &egui::Context,
        mut output: egui_directx11::RendererOutput,
    ) -> Result<()> {
        let size = window.inner_size();
        if self.size != [size.width, size.height] {
            // SAFETY: unbind and release all back-buffer references before resize.
            unsafe {
                self.context.ClearState();
                self.target.take();
                self.chain.ResizeBuffers(
                    0,
                    size.width,
                    size.height,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            self.target = Some(Self::target(&self.chain, &self.device)?);
            self.size = [size.width, size.height];
            self.invalidate();
        }
        let target = self.target.as_ref().context("绘制目标不可用")?;
        let mut dirty = None;
        if let Some(p) = &mut self.partial {
            let scale = output.pixels_per_point;
            match p
                .history
                .update(&output.shapes, scale, !output.textures_delta.is_empty())
            {
                Damage::None => return Ok(()),
                Damage::Full => {}
                Damage::Region(area) => {
                    dirty = clip_to_damage(&mut output, area, self.size);
                }
            }
        }
        // SAFETY: both views refer to this device. The scissor and clear use
        // the same integral pixel bounds, including at fractional display DPI.
        unsafe {
            if let (Some(p), Some(rect)) = (&self.partial, dirty) {
                p.ctx.ClearView(target, &[1.; 4], Some(&[rect]));
            } else {
                self.context.ClearRenderTargetView(target, &[1.; 4]);
            }
        }
        // Adjust only the upload copy, including partial glyph additions
        // and the complete atlas supplied after device recovery.
        for (_, delta) in &mut output.textures_delta.set {
            if let egui::ImageData::Font(font) = &mut delta.image {
                super::text::adjust_font(font);
            }
        }
        self.renderer.render(
            &self.context,
            target,
            ctx,
            output,
            window.scale_factor() as f32,
        )?;
        // WARP is already paced by the event loop. Avoid a second wait for vsync.
        let sync = u32::from(self.driver == Driver::Hardware);
        // SAFETY: the rectangle remains alive for the synchronous API call.
        let status = unsafe {
            if let (Some(p), Some(mut rect)) = (&self.partial, dirty) {
                let params = DXGI_PRESENT_PARAMETERS {
                    DirtyRectsCount: 1,
                    pDirtyRects: &mut rect,
                    ..Default::default()
                };
                let result = p.chain.Present1(sync, DXGI_PRESENT(0), &params);
                if result.is_err() {
                    // The preserved buffer is still complete if the remote
                    // display driver rejects dirty rectangle presentation.
                    self.partial = None;
                    self.chain.Present(sync, DXGI_PRESENT(0))
                } else {
                    result
                }
            } else {
                self.chain.Present(sync, DXGI_PRESENT(0))
            }
        };
        status.ok()?;
        if status == DXGI_STATUS_OCCLUDED {
            self.invalidate();
        }
        Ok(())
    }
}

#[cfg(test)]
impl Graphics {
    pub(super) fn remove_target(&mut self) {
        self.target = None;
    }
}

#[cfg(test)]
mod benchmark;

// egui-directx11 truncates scissor coordinates after applying DPI and zoom.
// Bias toward the middle of each pixel to tolerate floating-point roundoff.
fn clip_to_damage(
    output: &mut egui_directx11::RendererOutput,
    area: egui::Rect,
    size: [u32; 2],
) -> Option<RECT> {
    let scale = output.pixels_per_point;
    let pixels = area * scale;
    let rect = RECT {
        left: pixels.left().floor().max(0.) as i32,
        top: pixels.top().floor().max(0.) as i32,
        right: pixels.right().ceil().min(size[0] as f32) as i32,
        bottom: pixels.bottom().ceil().min(size[1] as f32) as i32,
    };
    if rect.left >= rect.right
        || rect.top >= rect.bottom
        || (rect.left == 0
            && rect.top == 0
            && rect.right == size[0] as i32
            && rect.bottom == size[1] as i32)
    {
        return None;
    }
    let point = |x, y| egui::pos2((x as f32 + 0.25) / scale, (y as f32 + 0.25) / scale);
    let clip = egui::Rect::from_min_max(point(rect.left, rect.top), point(rect.right, rect.bottom));
    output.shapes.retain_mut(|item| {
        item.clip_rect = item.clip_rect.intersect(clip);
        item.clip_rect.is_positive()
    });
    Some(rect)
}
