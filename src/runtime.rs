use crate::{db, model::*};
use eframe::egui::Context;
use std::time::{Duration, Instant};
use tokio::{
    runtime::{Builder, Runtime},
    sync::mpsc,
};

#[derive(Default)]
pub struct Counter(u64);
impl Counter {
    pub fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}
pub fn matches(expected: Option<u64>, incoming: u64) -> bool {
    expected == Some(incoming)
}

pub struct Response {
    pub id: u64,
    pub result: Result<Reply, String>,
    pub ms: u128,
}
pub struct Worker {
    rt: Runtime,
    counter: Counter,
    tx: mpsc::Sender<Response>,
    rx: mpsc::Receiver<Response>,
    pub pending: usize,
}
impl Default for Worker {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel(4);
        Self {
            rt: Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap(),
            counter: Counter::default(),
            tx,
            rx,
            pending: 0,
        }
    }
}
impl Worker {
    pub fn has_capacity(&self) -> bool {
        self.pending < self.tx.max_capacity()
    }
    pub fn send(&mut self, ctx: &Context, p: Profile, job: Job) -> Result<u64, String> {
        if !self.has_capacity() {
            return Err("已有 4 项任务运行中，请稍候".into());
        }
        let id = self.counter.next();
        self.pending += 1;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let start = Instant::now();
            let timeout = match job {
                Job::Export(..) | Job::Transfer(_) => 3600,
                Job::Test | Job::Databases if p.ssh.enabled => 35,
                Job::SshFingerprint | Job::Test | Job::Databases => 15,
                _ => 120,
            };
            let write = matches!(
                job,
                Job::ApplyDesign(_)
                    | Job::Transfer(_)
                    | Job::Update(_)
                    | Job::Change(..)
                    | Job::Sql(_)
                    | Job::Export(..)
            );
            let task = tokio::spawn(async move {
                tokio::time::timeout(Duration::from_secs(timeout), db::run(p, job)).await
            });
            let result = match task.await {
                Ok(Ok(result)) => result.map_err(|e| format!("{e:#}")),
                Ok(Err(_)) => Err(if write {
                    "请求超时，执行状态未知。请先核实数据库，避免重复执行。"
                } else {
                    "连接或读取超时，请检查地址与端口。"
                }
                .into()),
                Err(_) => Err("后台任务意外终止，请核实执行状态。".into()),
            };
            let _ = tx
                .send(Response {
                    id,
                    result,
                    ms: start.elapsed().as_millis(),
                })
                .await;
            ctx.request_repaint();
        });
        Ok(id)
    }
    pub fn poll(&mut self) -> Option<Response> {
        let response = self.rx.try_recv().ok()?;
        self.pending -= 1;
        Some(response)
    }
}
