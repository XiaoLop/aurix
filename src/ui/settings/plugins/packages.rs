use super::*;
use crate::plugins::install::{Preview, Store};
use std::sync::mpsc;

pub(super) enum Review {
    Install(Preview),
    Rollback(String, String, String, Vec<String>, String),
    Remove(String, bool),
}
impl Review {
    pub(super) fn id(&self) -> &str {
        match self {
            Self::Install(p) => p.id(),
            Self::Rollback(id, ..) | Self::Remove(id, _) => id,
        }
    }
}

enum Response {
    Review(Option<Review>),
    Finished(String),
}
pub(super) struct Packages {
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    review: Option<Review>,
    trusted: bool,
    pending: Option<mpsc::Receiver<Result<Response, String>>>,
    pub changing: Option<String>,
    pub queued: std::collections::VecDeque<PathBuf>,
    pub confirmed: Option<Review>,
    message: Option<Result<String, String>>,
}
fn store() -> Result<Store, String> {
    platform::data_dir()
        .map(Store::new)
        .ok_or("数据目录不可用".into())
}
impl Packages {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            wake: std::sync::Arc::new(wake),
            review: None,
            trusted: false,
            pending: None,
            changing: None,
            queued: Default::default(),
            confirmed: None,
            message: None,
        }
    }

    pub fn take_message(&mut self) -> Option<Result<String, String>> {
        self.message.take()
    }
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    fn start(&mut self, job: impl FnOnce() -> Result<Response, String> + Send + 'static) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.message = None;
        self.trusted = false;
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            wake();
        });
    }
    pub fn cancel_review(&mut self) -> bool {
        self.trusted = false;
        self.review.take().is_some()
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.review.is_some()
    }
    pub fn preview(&mut self, path: Option<PathBuf>) {
        if self.busy() {
            return;
        }
        self.start(move || {
            let path = match path {
                Some(p) => Some(p),
                None => platform::packages::choose()?,
            };
            Ok(Response::Review(
                path.map(|p| store()?.preview(&p).map(Review::Install))
                    .transpose()?,
            ))
        });
    }
    pub fn poll(&mut self) -> Option<String> {
        let response = match self.pending.as_ref()?.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err("后台操作中断，请重新扫描".into()),
        };
        self.pending = None;
        match response {
            Ok(Response::Review(review)) => self.review = review,
            Ok(Response::Finished(message)) => self.message = Some(Ok(message)),
            Err(e) => self.message = Some(Err(e)),
        }
        self.changing.take()
    }
    pub fn controls(&mut self, ui: &mut Ui, id: &str) {
        if secondary_button(ui, "回退", !self.busy()).clicked() {
            ui.close();
            let id = id.to_string();
            self.start(move || {
                let (version, origin, permissions, sha) = store()?.previous(&id)?;
                Ok(Response::Review(Some(Review::Rollback(
                    id,
                    version,
                    origin,
                    permissions,
                    sha,
                ))))
            });
        }
        if ui
            .button(RichText::new("卸载").color(super::super::CORAL))
            .clicked()
        {
            ui.close();
            self.trusted = false;
            self.review = Some(Review::Remove(id.into(), false));
        }
    }
    pub fn draw(&mut self, ui: &mut Ui, registry: &Registry) {
        if self.pending.is_some() {
            ui.label("正在处理插件包…");
        }
        let Some(review) = &mut self.review else {
            return;
        };
        let conflict = registry
            .discoveries
            .iter()
            .any(|d| d.source != Source::Installed && d.id.as_deref() == Some(review.id()));
        let title = match review {
            Review::Install(p) => {
                ui.strong(format!(
                    "{} · {} · {} → {}",
                    p.name(),
                    p.id(),
                    p.current.as_deref().unwrap_or("新安装"),
                    p.version()
                ));
                ui.label(format!("来源  {}", p.origin));
                if let Some(old) = p.old_origin() {
                    ui.small(format!("原来源  {old}"));
                }
                ui.small(format!("SHA-256  {}", p.sha()));
                if p.wheels().next().is_some() {
                    ui.label("离线依赖（可能包含本机代码，不联网安装）");
                    ui.collapsing("依赖明细", |ui| {
                        for file in p.wheels() {
                            ui.small(file);
                        }
                    });
                }
                if p.permissions()
                    .iter()
                    .any(|v| p.old_permissions.contains(v))
                {
                    ui.collapsing("已有权限", |ui| {
                        for name in p
                            .permissions()
                            .iter()
                            .filter(|v| p.old_permissions.contains(v))
                        {
                            ui.label(name);
                        }
                    });
                }
                for permission in p
                    .permissions()
                    .iter()
                    .filter(|v| !p.old_permissions.contains(v))
                {
                    ui.colored_label(AMBER, format!("新增  {permission}"));
                }
                for permission in p
                    .old_permissions
                    .iter()
                    .filter(|v| !p.permissions().contains(v))
                {
                    ui.small(format!("移除  {permission}"));
                }
                if p.retained {
                    ui.colored_label(AMBER,"确认后将复用此 ID 的设置及已保存密钥。已撤销或未授予的权限请在配置页核对。");
                }
                if p.current.is_some() {
                    "确认更新"
                } else {
                    "确认安装"
                }
            }
            Review::Rollback(id, version, origin, permissions, sha) => {
                ui.label(format!("回退 {id} 至 {version}，保留当前配置和密钥。"));
                ui.label(format!("来源  {origin} · 权限  {}", permissions.join("、")));
                ui.small(format!("SHA-256  {sha}"));
                "确认回退"
            }
            Review::Remove(id, purge) => {
                ui.label(format!("卸载 {id} 的当前和上一版本，默认保留配置及密钥。"));
                if style::checkbox(ui, purge, "同时永久清除插件数据、日志和密钥")
                    .changed()
                {
                    self.trusted = false;
                }
                if *purge {
                    "确认卸载并清除数据"
                } else {
                    "确认卸载"
                }
            }
        };
        let conflict = conflict && matches!(review, Review::Install(_));
        let blocked = conflict || !registry.package_changes_ready();
        if !registry.package_changes_ready() {
            ui.colored_label(AMBER, "插件列表尚未加载或设置只读，暂时无法更改。");
        } else if conflict {
            ui.colored_label(AMBER, "存在同 ID 内置插件或开发目录，请先处理冲突。");
        }
        if matches!(review, Review::Remove(..)) {
            style::checkbox(ui, &mut self.trusted, "我确认以上卸载范围");
        } else {
            ui.colored_label(
                AMBER,
                "未签名，发布者未经验证。Python 无沙箱，可直接访问系统。安装后可能自动预览。",
            );
            style::checkbox(ui, &mut self.trusted, "信任此来源并允许执行及所列权限");
        }
        let enabled = self.trusted && !blocked;
        let confirm = if matches!(review, Review::Remove(..)) {
            style::danger_button(ui, title, enabled)
        } else {
            primary_button(ui, title, enabled)
        };
        if confirm.clicked() {
            self.confirmed = self.review.take();
        } else if secondary_button(ui, "取消", true).clicked() {
            self.review = None;
            self.trusted = false;
        }
        ui.separator();
    }
    pub fn commit(&mut self, review: Review) {
        self.changing = Some(review.id().to_owned());
        self.start(move || {
            let store = store()?;
            match review {
                Review::Install(p) => store.install(p),
                Review::Rollback(id, .., sha) => store.rollback(&id, &sha),
                Review::Remove(id, purge) => store.uninstall(&id, purge),
            }
            .map(Response::Finished)
        });
    }
}

#[cfg(test)]
#[test]
fn package_result_is_ready_when_launcher_wakes() {
    let (tx, rx) = mpsc::channel();
    let mut packages = Packages::new(move || tx.send(()).unwrap());
    packages.start(|| Err("preview failed".into()));
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    packages.poll();
    assert!(!packages.waiting());
    assert_eq!(packages.message, Some(Err("preview failed".into())));
}
