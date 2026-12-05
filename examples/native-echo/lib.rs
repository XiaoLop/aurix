use aurix_plugin_sdk::{
    HostContext, PanelMode, PluginUi, RpcEvent, RpcTask, UiDirective,
    egui::{Ui, ViewportId},
    serde_json::json,
};

#[derive(Default)]
struct EchoUi {
    text: String,
    output: String,
    task: Option<RpcTask>,
}

pub fn create() -> Box<dyn PluginUi> {
    Box::new(EchoUi::default())
}

impl PluginUi for EchoUi {
    fn title(&self) -> &str {
        "原生回显"
    }

    fn set_viewport(&mut self, viewport: ViewportId) {
        if let Some(task) = &self.task {
            task.set_viewport(viewport);
        }
    }

    fn draw(&mut self, ui: &mut Ui, _: PanelMode, host: &mut HostContext<'_>) -> UiDirective {
        if let Some(task) = &self.task {
            for event in task.events.try_iter() {
                match event {
                    RpcEvent::Progress(message) | RpcEvent::Error(message) => self.output = message,
                    RpcEvent::Stream(chunk) => {
                        self.output = format!("字符数 {}", chunk["characters"])
                    }
                    RpcEvent::Success(data) => {
                        self.output = data["text"].as_str().unwrap_or("").into()
                    }
                    RpcEvent::Cancelled => self.output = "已取消".into(),
                }
            }
        }
        ui.text_edit_singleline(&mut self.text);
        if ui.button("发送").clicked() {
            match host
                .backend
                .call("echo", json!({"text": self.text}), host.ctx.clone())
            {
                Ok(task) => self.task = Some(task),
                Err(error) => self.output = error,
            }
        }
        ui.label(&self.output);
        if host.can_detach && ui.button("在新窗口打开").clicked() {
            return UiDirective::Detach;
        }
        if host.can_reattach && ui.button("返回命令面板").clicked() {
            return UiDirective::Reattach;
        }
        if ui.button("关闭").clicked() {
            return UiDirective::ClosePanel;
        }
        UiDirective::None
    }
}
