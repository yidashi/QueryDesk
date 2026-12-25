//! Best effort, even if the current user cannot write to the profile.
//! Only record startup stages and graphics errors, never profiles or SQL.
use std::{fs, io::Write, path::PathBuf, sync::OnceLock};

fn path() -> Option<&'static PathBuf> {
    static LOG: OnceLock<Option<PathBuf>> = OnceLock::new();
    LOG.get_or_init(|| {
        let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("QueryDesk");
        fs::create_dir_all(&folder).ok()?;
        Some(folder.join("startup.log"))
    })
    .as_ref()
}

pub(super) fn record(stage: &str) {
    let Some(path) = path() else { return };
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        if file.metadata().is_ok_and(|m| m.len() > 64 * 1024) {
            let _ = file.set_len(0);
        }
        let _ = writeln!(
            file,
            "{} pid={} {}",
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            std::process::id(),
            stage
        );
    }
}

pub(super) fn init() {
    record(concat!("QueryDesk ", env!("CARGO_PKG_VERSION"), " start"));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        // Panic text can contain application data. Log the source location only.
        if let Some(at) = panic.location() {
            record(&format!("panic at {}:{}", at.file(), at.line()));
        } else {
            record("panic");
        }
        default(panic);
    }));
}
