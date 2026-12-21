use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, FontId, Galley, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, UiBuilder,
    vec2,
};

use super::{CORAL, CYAN, Icon, MUTED, TEXT, icon, label, pill_button};

const LEFT: f32 = 40.0;
const RIGHT: f32 = 44.0;
const TITLE_HEIGHT: f32 = 20.0;
const MAX_DETAIL_HEIGHT: f32 = 54.0;

pub(super) enum Feedback {
    CommandError(String),
    Error(String),
    Info(String),
}

pub(super) struct Banner {
    detail: Arc<Galley>,
    title: Option<&'static str>,
    glyph: Icon,
    tint: Color32,
}

impl Feedback {
    pub fn layout(&self, painter: &Painter, width: f32) -> Banner {
        let (message, title, glyph, tint) = match self {
            Self::CommandError(text) => (text, Some("命令执行失败"), Icon::Alert, CORAL),
            Self::Error(text) => (text, None, Icon::Alert, CORAL),
            Self::Info(text) => (text, None, Icon::Info, CYAN),
        };
        let detail = painter.layout(
            message.clone(),
            FontId::proportional(13.0),
            TEXT,
            (width - LEFT - RIGHT).max(1.0),
        );
        Banner {
            detail,
            title,
            glyph,
            tint,
        }
    }
}

pub(super) fn surface(painter: &Painter, rect: Rect, tint: Color32, selected: bool) {
    let (fill, outline) = if selected { (0.12, 0.48) } else { (0.07, 0.25) };
    painter.rect(
        rect,
        11,
        tint.gamma_multiply(fill),
        Stroke::new(1.0_f32, tint.gamma_multiply(outline)),
        StrokeKind::Inside,
    );
}

impl Banner {
    fn title_height(&self) -> f32 {
        if self.title.is_some() {
            TITLE_HEIGHT
        } else {
            0.0
        }
    }

    pub fn height(&self) -> f32 {
        20.0 + self.title_height() + self.detail.size().y.clamp(18.0, MAX_DETAIL_HEIGHT)
    }

    pub fn show(self, ui: &mut Ui, origin: Pos2, width: f32, enabled: bool) -> bool {
        let rect = Rect::from_min_size(origin, vec2(width, self.height()));
        let painter = ui.painter();
        surface(painter, rect, self.tint, false);
        icon(
            painter,
            self.glyph,
            origin + vec2(21.0, 19.0),
            19.0,
            self.tint,
        );
        if let Some(title) = self.title {
            label(
                painter,
                origin + vec2(LEFT, 19.0),
                Align2::LEFT_CENTER,
                title,
                13.0,
                self.tint,
            );
        }

        let detail = Rect::from_min_max(
            origin + vec2(LEFT, 10.0 + self.title_height()),
            rect.max - vec2(RIGHT, 10.0),
        );
        ui.scope_builder(UiBuilder::new().max_rect(detail), |ui| {
            ui.shrink_clip_rect(detail.expand2(vec2(2.0, 0.0)));
            let text = egui::Label::new(self.detail.clone()).selectable(true);
            if self.detail.size().y > detail.height() {
                egui::ScrollArea::vertical()
                    .id_salt(("palette-feedback", self.detail.text()))
                    .auto_shrink([false, true])
                    .max_height(detail.height())
                    .show(ui, |ui| ui.add(text));
            } else {
                ui.add(text);
            }
        });

        let close = Rect::from_center_size(rect.right_top() + vec2(-20.0, 19.0), vec2(26.0, 26.0));
        let response =
            pill_button(ui, close, "关闭提示", enabled, false, 8).on_hover_text("关闭提示");
        let color = if response.hovered() { TEXT } else { MUTED };
        icon(ui.painter(), Icon::Close, close.center(), 12.0, color);
        response.clicked()
    }
}
