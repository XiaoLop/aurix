use super::widgets::{Icon, icon};
use super::{AMBER, CYAN, ISLAND_BG, VIOLET};
use eframe::egui::{Color32, CornerRadius, Painter, Pos2, Rect, Vec2};

pub(super) struct Item {
    pub(super) name: &'static str,
    pub(super) kind: &'static str,
    icon: Icon,
    pub(super) color: Color32,
}

pub(super) const PROJECTS: Item = Item {
    name: "Projects",
    kind: "Folder",
    icon: Icon::Folder,
    color: CYAN,
};
pub(super) const DESKTOP: Item = Item {
    name: "Desktop",
    ..PROJECTS
};
pub(super) const DOWNLOADS: Item = Item {
    name: "Downloads",
    ..PROJECTS
};
pub(super) const README: Item = Item {
    name: "README.md",
    kind: "Markdown",
    icon: Icon::Document,
    color: AMBER,
};
pub(super) const SOURCE: Item = Item {
    name: "main.rs",
    kind: "Rust",
    icon: Icon::Code,
    color: VIOLET,
};
pub(super) const SPEC: Item = Item {
    name: "spec.pdf",
    kind: "PDF",
    icon: Icon::Document,
    color: CYAN,
};

pub(super) const ITEMS: &[&Item] = &[&PROJECTS, &SOURCE, &SPEC, &DESKTOP, &DOWNLOADS, &README];

pub(super) fn tile(painter: &Painter, item: &Item, center: Pos2, size: f32) {
    let fill = ISLAND_BG.lerp_to_gamma(item.color, 0.16);
    painter.rect_filled(
        Rect::from_center_size(center, Vec2::splat(size)),
        CornerRadius::same((size * 0.28) as u8),
        fill,
    );
    icon(painter, item.icon, center, size * 0.58, item.color);
}
