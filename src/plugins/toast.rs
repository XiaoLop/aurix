use super::{CommandId, Registry};
use aurix_plugin_sdk::{ToastKind, ToastRequest, ToastSender};

pub(super) struct Pending {
    command: CommandId,
    revision: u64,
    request: ToastRequest,
}

impl Registry {
    pub(crate) fn toast_sender(&self, id: &CommandId) -> ToastSender {
        if !self.permits(id, "notification") {
            return ToastSender::default();
        }
        let command = id.clone();
        let revision = self.worker_revision(id);
        let pending = self.pending_toast.clone();
        let wake = self.launcher_wake.clone();
        ToastSender::new(move |request| {
            if request.kind == ToastKind::Color
                && request
                    .detail
                    .as_deref()
                    .and_then(crate::ui::toast::parse_color)
                    .is_none()
            {
                return false;
            }
            // Keep only the latest feedback between launcher frames.
            let previous = pending.lock().unwrap().replace(Pending {
                command: command.clone(),
                revision,
                request,
            });
            if previous.is_none()
                && let Some(wake) = &wake
            {
                wake();
            }
            true
        })
    }

    pub fn take_toast(&self) -> Option<ToastRequest> {
        let pending = self.pending_toast.lock().unwrap().take()?;
        (pending.revision == self.worker_revision(&pending.command)
            && self.permits(&pending.command, "notification"))
        .then_some(pending.request)
    }
}
