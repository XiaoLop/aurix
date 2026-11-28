use super::widgets::{Icon, icon};
use super::{AMBER, CYAN, ISLAND_BG, MINT, VIOLET};
use eframe::egui::{Color32, CornerRadius, Painter, Pos2, Rect, Vec2};

pub(super) struct Item {
    pub(super) name: &'static str,
    pub(super) kind: &'static str,
    icon: Icon,
    pub(super) color: Color32,
}

pub(super) const WORKBENCH: Item = Item {
    name: "Workbench",
    kind: "App",
    icon: Icon::Mark,
    color: MINT,
};
pub(super) const EDITOR: Item = Item {
    name: "Code Editor",
    kind: "App",
    icon: Icon::Code,
    color: VIOLET,
};
pub(super) const TERMINAL: Item = Item {
    name: "Terminal",
    kind: "App",
    icon: Icon::Terminal,
    color: CYAN,
};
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
pub(super) const NOTES: Item = Item {
    name: "Notes",
    kind: "App",
    icon: Icon::Document,
    color: AMBER,
};
pub(super) const CALCULATOR: Item = Item {
    name: "Calculator",
    kind: "App",
    icon: Icon::Calculator,
    color: MINT,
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

pub(super) const ITEMS: &[&Item] = &[
    &WORKBENCH,
    &PROJECTS,
    &SOURCE,
    &SPEC,
    &EDITOR,
    &TERMINAL,
    &NOTES,
    &CALCULATOR,
    &DESKTOP,
    &DOWNLOADS,
    &README,
];

pub(super) fn tile(painter: &Painter, item: &Item, center: Pos2, size: f32) {
    let accent = matches!(item.icon, Icon::Mark);
    let fill = if accent {
        MINT
    } else {
        ISLAND_BG.lerp_to_gamma(item.color, 0.16)
    };
    let ink = if accent { ISLAND_BG } else { item.color };
    painter.rect_filled(
        Rect::from_center_size(center, Vec2::splat(size)),
        CornerRadius::same((size * 0.28) as u8),
        fill,
    );
    icon(painter, item.icon, center, size * 0.58, ink);
}
