use super::*;
use popup::{button, input, label};

impl Form {
    pub(super) fn remember_ui(&mut self, ui: &mut Ui) {
        if cfg!(windows) {
            ui.checkbox(
                &mut self.remember,
                if self.p.ssh.enabled {
                    "记住两端凭据"
                } else {
                    "记住密码"
                },
            )
            .on_hover_text("仅保存到本机 Windows 凭据管理器，私钥文件保留在原处");
        }
    }

    pub(super) fn settings_changed(&mut self, previous: &Profile) {
        self.probing = false;
        let old = &previous.ssh;
        let ssh = &mut self.p.ssh;
        let changed = old.host != ssh.host || old.port != ssh.port;
        if changed || old.enabled != ssh.enabled {
            self.candidate = None;
        }
        if changed {
            ssh.fingerprint.clear()
        }
        if old != ssh {
            self.has_saved = false;
            let rotated = !old.fingerprint.is_empty() && old.fingerprint != ssh.fingerprint;
            if changed
                || rotated
                || old.enabled != ssh.enabled
                || old.user != ssh.user
                || old.private_key != ssh.private_key
                || old.key_file != ssh.key_file
            {
                self.p.ssh_secret.zeroize();
            }
            if rotated || (self.original.is_some() && (changed || old.enabled != ssh.enabled)) {
                self.p.password.zeroize();
            }
        }
    }

    pub(super) fn receive(&mut self, r: Response) {
        self.waiting = None;
        self.ok = r.result.is_ok();
        let probing = std::mem::take(&mut self.probing);
        self.msg = match r.result {
            Ok(Reply::Message(pin)) if probing => {
                if self.p.ssh.fingerprint == pin {
                    self.candidate = None;
                    "主机指纹与已信任的记录一致".into()
                } else {
                    self.candidate = Some(pin);
                    String::new()
                }
            }
            Ok(_) => format!("连接成功    {} ms", r.ms),
            Err(e) => e,
        };
    }

    fn fetch_pin(&mut self, ctx: &Context, worker: &mut Worker) {
        self.candidate = None;
        self.ok = false;
        let ssh = Ssh {
            enabled: true,
            host: self.p.ssh.host.trim().into(),
            port: self.p.ssh.port,
            ..Default::default()
        };
        match worker.send(
            ctx,
            Profile {
                ssh,
                ..Default::default()
            },
            Job::SshFingerprint,
        ) {
            Ok(id) => {
                self.waiting = Some(id);
                self.probing = true;
                self.msg.clear();
            }
            Err(e) => self.msg = e,
        }
    }

    pub(super) fn ssh_ui(&mut self, ui: &mut Ui, ctx: &Context, worker: &mut Worker) {
        ui.checkbox(
            &mut self.p.ssh.enabled,
            RichText::new("使用 SSH 隧道").strong(),
        );
        ScrollArea::vertical()
            .id_salt("ssh-settings")
            .max_height((ctx.screen_rect().height() - 312.).max(145.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(12., 5.);
                popup::note(
                    ui,
                    "「常规」填跳板机可访问的数据库地址。同机可填 127.0.0.1。",
                    false,
                );
                ui.add_enabled_ui(self.p.ssh.enabled, |ui| {
                    let ssh = &mut self.p.ssh;
                    let width = ui.available_width();
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(width - 120.);
                            label(ui, "SSH 主机 / IP");
                            ui.add(input(&mut ssh.host, "跳板机地址"));
                        });
                        ui.vertical(|ui| {
                            ui.set_width(106.);
                            label(ui, "端口");
                            ui.add_sized(
                                [106., 31.],
                                DragValue::new(&mut ssh.port).range(1..=65535),
                            );
                        });
                    });
                    ui.columns(2, |cols| {
                        label(&mut cols[0], "SSH 用户名");
                        cols[0].add(input(&mut ssh.user, "远程登录账号"));
                        label(&mut cols[1], "验证方式");
                        cols[1].horizontal(|ui| {
                            ui.radio_value(&mut ssh.private_key, false, "密码");
                            ui.radio_value(&mut ssh.private_key, true, "私钥");
                        });
                    });
                    if ssh.private_key {
                        label(ui, "私钥文件");
                        ui.horizontal(|ui| {
                            let path = input(&mut ssh.key_file, "本机私钥文件路径");
                            #[cfg(windows)]
                            let path = path.desired_width(width - 119.);
                            ui.add(path);
                            #[cfg(windows)]
                            if button(ui, "浏览…", None, true)
                                && let Some(path) = rfd::FileDialog::new()
                                    .set_title("选择 SSH 私钥")
                                    .pick_file()
                            {
                                ssh.key_file = path.display().to_string();
                            }
                        });
                    }
                    label(
                        ui,
                        if ssh.private_key {
                            "私钥口令"
                        } else {
                            "SSH 密码"
                        },
                    );
                    let hint = if self.has_saved {
                        "已保存，留空沿用"
                    } else if ssh.private_key {
                        "私钥没有口令时留空"
                    } else {
                        "请输入 SSH 密码"
                    };
                    password_field(ui, &mut self.p.ssh_secret, hint, f32::INFINITY);
                    self.remember_ui(ui);
                    popup::divider(ui);
                    let trusted = !self.p.ssh.fingerprint.is_empty();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("主机指纹").strong());
                        if trusted {
                            ui.colored_label(GREEN, "已信任");
                        } else {
                            ui.colored_label(MUTED, "首次连接需核对");
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(
                                ui,
                                if self.probing {
                                    "获取中…"
                                } else {
                                    "获取指纹"
                                },
                                None,
                                self.waiting.is_none() && self.p.ssh.validate_host().is_ok(),
                            ) {
                                self.fetch_pin(ctx, worker);
                            }
                        });
                    });
                    if trusted {
                        ui.monospace(&self.p.ssh.fingerprint);
                    }
                    if let Some(pin) = &self.candidate {
                        if trusted {
                            ui.colored_label(popup::RED, "主机指纹已变化，请先联系管理员核实。");
                        }
                        ui.monospace(pin);
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(MUTED, "请与管理员提供的 SHA256 指纹核对");
                            if button(ui, "核对并信任", Some(GREEN), true) {
                                self.p.ssh.fingerprint = self.candidate.take().unwrap();
                            }
                        });
                    }
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_needs_confirmation_and_changing_gateway_resets_trust() {
        let mut f = Form::new(Profile::default(), None);
        f.p.ssh.enabled = true;
        f.p.ssh.host = "first.test".into();
        f.probing = true;
        f.waiting = Some(1);
        f.receive(Response {
            id: 1,
            ms: 3,
            result: Ok(Reply::Message("SHA256:first".into())),
        });
        assert!(f.p.ssh.fingerprint.is_empty() && f.candidate.is_some());
        f.p.ssh.fingerprint = f.candidate.take().unwrap();
        f.p.ssh_secret = "old".into();
        f.has_saved = true;
        let old = f.p.clone();
        f.p.ssh.port = 2222;
        f.settings_changed(&old);
        assert!(!f.has_saved && f.p.ssh_secret.is_empty() && f.p.ssh.fingerprint.is_empty());
        assert!(f.resolved(&[]).is_err());
    }
}
