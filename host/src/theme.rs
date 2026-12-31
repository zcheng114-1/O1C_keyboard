//! Design tokens and global egui styling for O1C Studio.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke,
    TextStyle, Visuals,
};

pub const BG_WINDOW: Color32 = Color32::from_rgb(0x0A, 0x0D, 0x12);
pub const BG_PANEL: Color32 = Color32::from_rgb(0x11, 0x16, 0x21);
pub const BG_CARD: Color32 = Color32::from_rgb(0x16, 0x1C, 0x2A);
pub const BG_CARD_ALT: Color32 = Color32::from_rgb(0x1B, 0x23, 0x34);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x0E, 0x13, 0x1D);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x23, 0x2D, 0x42);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x32, 0x40, 0x5C);

pub const ACCENT_MINT: Color32 = Color32::from_rgb(0x2D, 0xD4, 0xBF);
pub const ACCENT_MINT_DIM: Color32 = Color32::from_rgb(0x13, 0x4E, 0x4A);
pub const ACCENT_CORAL: Color32 = Color32::from_rgb(0xFB, 0x71, 0x85);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(0x60, 0xA5, 0xFA);
pub const ACCENT_VIOLET: Color32 = Color32::from_rgb(0xA7, 0x8B, 0xFA);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xE8, 0xEE, 0xF8);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x8E, 0x9B, 0xB5);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x59, 0x65, 0x7E);

pub const CH_COLORS: [Color32; 4] = [ACCENT_MINT, ACCENT_BLUE, ACCENT_VIOLET, ACCENT_CORAL];
pub const TRAVEL_MAX_MM: f32 = 3.5;

pub fn hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn prop(size: f32) -> FontId {
    FontId::proportional(size)
}

fn read_font(names: &[&str]) -> Option<Vec<u8>> {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(windir) = std::env::var("WINDIR") {
        dirs.push(std::path::PathBuf::from(windir).join("Fonts"));
    }
    dirs.push(std::path::PathBuf::from(r"C:\Windows\Fonts"));
    for dir in dirs {
        for name in names {
            if let Ok(bytes) = std::fs::read(dir.join(name)) {
                return Some(bytes);
            }
        }
    }
    None
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let mut add_font = |key: &str, names: &[&str]| -> bool {
        if let Some(bytes) = read_font(names) {
            fonts
                .font_data
                .insert(key.to_owned(), FontData::from_owned(bytes).into());
            true
        } else {
            false
        }
    };

    // The Python app requests "Segoe UI, Microsoft YaHei UI, sans-serif" and
    // "Cascadia Mono, Consolas, Courier New". Load the same Windows families and
    // keep egui's bundled fonts as final fallbacks for missing glyphs.
    let segoe = add_font("o1c-segoe", &["segoeui.ttf"]);
    let yahei = add_font("o1c-yahei", &["msyh.ttc", "msyh.ttf"]);
    let cascadia = add_font("o1c-cascadia", &["CascadiaMono.ttf", "CascadiaCode.ttf"]);
    let consolas = add_font("o1c-consolas", &["consola.ttf"]);

    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    let defaults = prop.clone();
    prop.clear();
    if segoe {
        prop.push("o1c-segoe".into());
    }
    if yahei {
        prop.push("o1c-yahei".into());
    }
    prop.extend(defaults);

    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    let defaults = mono.clone();
    mono.clear();
    if cascadia {
        mono.push("o1c-cascadia".into());
    }
    if consolas {
        mono.push("o1c-consolas".into());
    }
    if yahei {
        mono.push("o1c-yahei".into());
    }
    mono.extend(defaults);

    ctx.set_fonts(fonts);
}

fn wv(
    bg_fill: Color32,
    weak_bg_fill: Color32,
    bg_stroke: Stroke,
    fg_color: Color32,
    corner: u8,
    expansion: f32,
) -> egui::style::WidgetVisuals {
    egui::style::WidgetVisuals {
        bg_fill,
        weak_bg_fill,
        bg_stroke,
        corner_radius: CornerRadius::same(corner),
        fg_stroke: Stroke::new(1.0_f32, fg_color),
        expansion,
    }
}

/// Install the dark instrument theme and bundle-equivalent system fonts.
pub fn apply_theme(ctx: &egui::Context) {
    // Pin the theme before replacing the active style: otherwise egui-winit's
    // first System theme report can swap in the stock light style and make
    // TextEdit/DragValue/combo controls render with white backgrounds.
    ctx.set_theme(egui::ThemePreference::Dark);
    install_fonts(ctx);

    let mut style = (*ctx.style()).clone();

    style.text_styles = [
        (TextStyle::Body, prop(12.0)),
        (TextStyle::Button, prop(12.0)),
        (TextStyle::Small, prop(10.5)),
        (TextStyle::Heading, prop(14.0)),
        (TextStyle::Monospace, mono(12.0)),
    ]
    .into_iter()
    .collect();

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size = egui::vec2(32.0, 25.0);
    style.spacing.slider_width = 140.0;
    style.spacing.slider_rail_height = 4.0;
    style.spacing.icon_width = 16.0;
    style.spacing.icon_width_inner = 10.0;
    style.spacing.icon_spacing = 8.0;
    style.spacing.combo_width = 100.0;
    style.spacing.window_margin = Margin::same(10);
    style.spacing.indent = 12.0;
    style.spacing.scroll.floating = false;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.bar_inner_margin = 2.0;
    style.spacing.scroll.bar_outer_margin = 2.0;
    style.animation_time = 0.06;

    let mut v: Visuals = Visuals::dark();
    v.dark_mode = true;
    v.override_text_color = Some(TEXT_PRIMARY);
    v.weak_text_color = Some(TEXT_MUTED);
    v.weak_text_alpha = 0.85;
    v.panel_fill = BG_WINDOW;
    v.window_fill = BG_CARD;
    v.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = BG_INPUT;
    v.text_edit_bg_color = Some(BG_INPUT);
    v.faint_bg_color = Color32::from_rgb(0x16, 0x1C, 0x2A);
    v.code_bg_color = BG_INPUT;
    v.hyperlink_color = ACCENT_MINT;
    v.warn_fg_color = ACCENT_AMBER;
    v.error_fg_color = ACCENT_CORAL;
    v.selection = egui::style::Selection {
        bg_fill: ACCENT_MINT,
        stroke: Stroke::new(1.0_f32, ACCENT_MINT),
    };
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    v.button_frame = true;
    v.indent_has_left_vline = false;
    v.striped = false;
    v.disabled_alpha = 0.45;
    v.slider_trailing_fill = true;

    v.widgets.noninteractive = wv(
        BG_CARD,
        BG_CARD,
        Stroke::new(1.0_f32, BORDER_SUBTLE),
        TEXT_PRIMARY,
        7,
        0.0,
    );
    v.widgets.inactive = wv(
        BG_CARD_ALT,
        BG_CARD_ALT,
        Stroke::new(1.0_f32, BORDER_STRONG),
        TEXT_PRIMARY,
        7,
        0.0,
    );
    v.widgets.hovered = wv(
        Color32::from_rgb(0x23, 0x2D, 0x44),
        Color32::from_rgb(0x23, 0x2D, 0x44),
        Stroke::new(1.0_f32, Color32::from_rgb(0x42, 0x54, 0x78)),
        TEXT_PRIMARY,
        7,
        0.0,
    );
    v.widgets.active = wv(
        Color32::from_rgb(0x14, 0x1A, 0x26),
        Color32::from_rgb(0x14, 0x1A, 0x26),
        Stroke::new(1.0_f32, BORDER_STRONG),
        TEXT_PRIMARY,
        7,
        0.0,
    );
    v.widgets.open = wv(
        Color32::from_rgb(0x25, 0x31, 0x49),
        Color32::from_rgb(0x25, 0x31, 0x49),
        Stroke::new(1.0_f32, BORDER_STRONG),
        TEXT_PRIMARY,
        7,
        0.0,
    );
    style.visuals = v;

    ctx.set_style(style);
}
