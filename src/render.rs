//! Windows uses one D3D11 presentation path for both the GPU and WARP.
//! Pick a device before creating the application or opening any connections.
use anyhow::{Context, Result};

#[cfg(windows)]
mod d3d;
mod damage;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod diagnostics;
mod text;
#[cfg(windows)]
pub(crate) use desktop::run;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Driver {
    Hardware,
    Warp,
}

fn choose<T>(remote: bool, forced: bool, mut open: impl FnMut(Driver) -> Result<T>) -> Result<T> {
    if remote || forced {
        return open(Driver::Warp).context("无法启动 WARP 软件渲染");
    }
    match open(Driver::Hardware) {
        Ok(device) => Ok(device),
        Err(gpu) => open(Driver::Warp)
            .with_context(|| format!("硬件渲染失败 ({gpu:#})，WARP 软件渲染也未能启动")),
    }
}

fn defer_frame(
    driver: Driver,
    closing: bool,
    now: std::time::Instant,
    due: std::time::Instant,
) -> bool {
    driver == Driver::Warp && !closing && now < due
}

#[cfg(test)]
mod tests;
