use super::{BLUE, GREEN, icons::Icon, popup};
use crate::update::{self, CURRENT, Offer, Package, Prepared};
use egui::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::Duration,
};

enum Status {
    Idle,
    Checking,
    Latest,
    Available(Offer),
    Downloading(Offer),
    Ready(Offer, Prepared),
    Error(String),
}
struct Job {
    receive: mpsc::Receiver<anyhow::Result<Status>>,
    cancel: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}
pub(super) struct Updates {
    package: Option<Package>,
    state: Status,
    job: Option<Job>,
    automatic: bool,
    initial: bool,
    pub visible: bool,
    preference_error: bool,
}

impl Updates {
    pub fn new() -> Self {
        let automatic = super::config()
            .ok()
            .and_then(|p| std::fs::read(p.with_file_name("check-updates.json")).ok())
            .and_then(|data| serde_json::from_slice::<bool>(&data).ok())
            .unwrap_or(false);
        Self {
            package: Package::current(),
            state: Status::Idle,
            job: None,
            automatic,
            initial: true,
            visible: false,
            preference_error: false,
        }
    }
    fn start(&mut self, ctx: &Context, offer: Option<Offer>) {
        let Some(package) = self.package else { return };
        self.state = match &offer {
            Some(o) => Status::Downloading(o.clone()),
            None => Status::Checking,
        };
        let (send, receive) = mpsc::channel();
        let job = Job {
            receive,
            cancel: Arc::default(),
            bytes: Arc::default(),
        };
        let cancel = job.cancel.clone();
        let bytes = job.bytes.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = if let Some(o) = offer {
                o.download(package, |n| {
                    bytes.store(n, Relaxed);
                    !cancel.load(Relaxed)
                })
                .map(|p| Status::Ready(o, p))
            } else {
                update::check(package).map(|item| item.map_or(Status::Latest, Status::Available))
            };
            if send.send(result).is_ok() {
                ctx.request_repaint();
            }
        });
        self.job = Some(job);
    }

    pub fn poll(&mut self, ctx: &Context) {
        if std::mem::take(&mut self.initial) && self.automatic {
            self.start(ctx, None);
        }
        let Some(job) = &self.job else { return };
        match job.receive.try_recv() {
            Ok(Ok(status)) => self.state = status,
            Ok(Err(e)) => self.state = Status::Error(format!("{e:#}")),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.state = Status::Error("更新任务已中断".to_string())
            }
            Err(mpsc::TryRecvError::Empty) => {
                if self.visible {
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                return;
            }
        }
        self.job = None;
    }

    pub fn menu(&mut self, ui: &mut Ui) {
        if self.package.is_none() {
            return;
        }
        let item = match &self.state {
            Status::Available(o) => format!("发现新版本  {}", o.version),
            Status::Ready(o, _) => format!("安装更新  {}", o.version),
            _ => "检查更新…".to_owned(),
        };
        if ui.button(item).clicked() {
            self.visible = true;
            if matches!(self.state, Status::Idle | Status::Latest | Status::Error(_)) {
                self.start(ui.ctx(), None);
            }
            ui.close_menu();
        }
        ui.separator();
    }
    pub fn badge(&mut self, ui: &mut Ui) {
        if let Status::Available(o) | Status::Ready(o, _) = &self.state
            && ui.link(format!("新版本 {}", o.version)).clicked()
        {
            self.visible = true;
        }
    }
    fn contents(
        &self,
        ui: &mut Ui,
        package: Package,
        busy: bool,
        tabs: bool,
    ) -> (&'static str, &'static str) {
        match &self.state {
            Status::Idle | Status::Checking => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("正在检查 GitHub 上的最新正式版…");
                });
                ("", "取消")
            }
            Status::Latest => {
                ui.colored_label(GREEN, "已是最新版本");
                ("", "完成")
            }
            Status::Available(o) => {
                ui.heading(format!("可更新至 QueryDesk {}", o.version));
                ui.label(format!(
                    "{}   ·   {:.1} MiB",
                    o.name,
                    o.size as f64 / 1048576.
                ));
                popup::note(
                    ui,
                    "从 GitHub 的 yidashi/QueryDesk 下载。校验通过后由你确认安装。",
                    false,
                );
                ("下载更新", "稍后")
            }
            Status::Downloading(o) => {
                let n = self.job.as_ref().map_or(0, |j| j.bytes.load(Relaxed));
                ui.label(if n == o.size {
                    "正在校验并准备安装…"
                } else {
                    "正在下载更新…"
                });
                ui.add(ProgressBar::new(n as f32 / o.size as f32).show_percentage());
                ui.weak(format!(
                    "{:.1} / {:.1} MiB",
                    n as f64 / 1048576.,
                    o.size as f64 / 1048576.
                ));
                ("", "取消下载")
            }
            Status::Ready(o, _) => {
                ui.colored_label(GREEN, format!("版本 {} 已通过 SHA-256 校验", o.version));
                ui.label(match package {
                    Package::Setup => "退出后请按 Windows 安装向导完成更新。",
                    Package::Portable => "将替换当前目录中的 QueryDesk.exe 并重新启动。",
                    _ => "将替换当前 QueryDesk.app 并重新启动。",
                });
                if busy {
                    popup::note(ui, "请等待数据库任务结束后再安装。", true);
                } else if tabs {
                    popup::note(
                        ui,
                        "安装会关闭所有标签，未保存的查询、设计草稿和会话历史会丢失。请先保存需要的内容。",
                        true,
                    );
                }
                ("退出并安装", "稍后")
            }
            Status::Error(e) => {
                popup::feedback(ui, e, false);
                ("重试", "关闭")
            }
        }
    }
    // Returns true only after explicit installation and successful handoff.
    pub fn dialog(&mut self, ctx: &Context, busy: bool, tabs: bool) -> bool {
        let Some(package) = self.package else {
            return false;
        };
        if !self.visible {
            return false;
        }
        let subtitle = format!("当前版本 {CURRENT}   ·   {}", package.label());
        let mut action = false;
        let mut cancel = false;
        let popup = popup::Popup::new("检查更新", &subtitle, Icon::Refresh, 428.);
        let close = popup.show(ctx, Id::new("updates"), |ui| {
            let (primary, secondary) = self.contents(ui, package, busy, tabs);
            ui.add_space(5.);
            if ui.checkbox(&mut self.automatic, "启动时检查更新").changed() {
                self.preference_error = super::config()
                    .and_then(|p| {
                        super::write_json(p.with_file_name("check-updates.json"), &self.automatic)
                    })
                    .is_err();
                if self.preference_error {
                    self.automatic = !self.automatic;
                }
            }
            if self.preference_error {
                ui.colored_label(Color32::DARK_RED, "无法保存启动检查设置");
            }
            popup::divider(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !primary.is_empty() {
                    action = popup::button(
                        ui,
                        primary,
                        Some(BLUE),
                        !(busy && matches!(self.state, Status::Ready(..))),
                    );
                }
                cancel = popup::button(ui, secondary, None, true);
            });
        });
        if close || cancel {
            self.visible = false;
            self.job = None;
            if let Status::Downloading(o) = &self.state {
                self.state = Status::Available(o.clone());
            } else if matches!(self.state, Status::Checking) {
                self.state = Status::Idle;
            }
        } else if action {
            match std::mem::replace(&mut self.state, Status::Idle) {
                Status::Available(o) => self.start(ctx, Some(o)),
                Status::Ready(_, prepared) => match prepared.install() {
                    Ok(()) => {
                        self.visible = false;
                        return true;
                    }
                    Err(err) => self.state = Status::Error(format!("{err:#}")),
                },
                _ => self.start(ctx, None),
            }
        }
        false
    }
}
