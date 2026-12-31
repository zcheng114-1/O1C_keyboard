//! Original O1C Studio instrument widgets redrawn with egui's painter.

use std::collections::VecDeque;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Response, RichText,
    Sense, Stroke, StrokeKind, Ui,
};

use crate::theme::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnKind {
    Normal,
    Primary,
    Danger,
    Nav,
    NavActive,
    Toggle,
    ToggleActive,
}

fn button_colors(
    kind: BtnKind,
    enabled: bool,
    hovered: bool,
    down: bool,
) -> (Color32, Color32, Color32) {
    if !enabled {
        return match kind {
            BtnKind::Primary => (
                Color32::from_rgb(0x1B, 0x3B, 0x38),
                Color32::from_rgb(0x1B, 0x3B, 0x38),
                Color32::from_rgb(0x4E, 0x7A, 0x74),
            ),
            BtnKind::Nav | BtnKind::NavActive => {
                (Color32::TRANSPARENT, Color32::TRANSPARENT, TEXT_MUTED)
            }
            BtnKind::ToggleActive => (
                Color32::from_rgb(0x13, 0x2F, 0x2D),
                ACCENT_MINT_DIM,
                Color32::from_rgb(0x3A, 0x82, 0x79),
            ),
            _ => (BG_INPUT, BORDER_SUBTLE, TEXT_MUTED),
        };
    }
    match kind {
        BtnKind::Normal => {
            if down {
                (
                    Color32::from_rgb(0x14, 0x1A, 0x26),
                    BORDER_STRONG,
                    TEXT_PRIMARY,
                )
            } else if hovered {
                (
                    Color32::from_rgb(0x23, 0x2D, 0x44),
                    Color32::from_rgb(0x42, 0x54, 0x78),
                    TEXT_PRIMARY,
                )
            } else {
                (BG_CARD_ALT, BORDER_STRONG, TEXT_PRIMARY)
            }
        }
        BtnKind::Primary => {
            if down {
                (
                    Color32::from_rgb(0x22, 0xB5, 0xA2),
                    ACCENT_MINT,
                    Color32::from_rgb(0x06, 0x21, 0x1D),
                )
            } else if hovered {
                (
                    Color32::from_rgb(0x4B, 0xE3, 0xCE),
                    Color32::from_rgb(0x4B, 0xE3, 0xCE),
                    Color32::from_rgb(0x06, 0x21, 0x1D),
                )
            } else {
                (
                    ACCENT_MINT,
                    ACCENT_MINT,
                    Color32::from_rgb(0x06, 0x21, 0x1D),
                )
            }
        }
        BtnKind::Danger => {
            if down {
                (
                    Color32::from_rgb(0x45, 0x1D, 0x2D),
                    ACCENT_CORAL,
                    ACCENT_CORAL,
                )
            } else if hovered {
                (
                    Color32::from_rgb(0x3B, 0x1B, 0x29),
                    ACCENT_CORAL,
                    ACCENT_CORAL,
                )
            } else {
                (
                    Color32::from_rgb(0x2A, 0x16, 0x20),
                    Color32::from_rgb(0x5B, 0x24, 0x35),
                    ACCENT_CORAL,
                )
            }
        }
        BtnKind::Nav => {
            if hovered {
                (
                    Color32::from_rgb(0x1A, 0x22, 0x33),
                    Color32::TRANSPARENT,
                    TEXT_PRIMARY,
                )
            } else {
                (Color32::TRANSPARENT, Color32::TRANSPARENT, TEXT_SECONDARY)
            }
        }
        BtnKind::NavActive => {
            if hovered {
                (
                    Color32::from_rgb(0x24, 0x31, 0x4A),
                    Color32::TRANSPARENT,
                    ACCENT_MINT,
                )
            } else {
                (
                    Color32::from_rgb(0x1F, 0x2A, 0x40),
                    Color32::TRANSPARENT,
                    ACCENT_MINT,
                )
            }
        }
        BtnKind::Toggle => {
            if hovered {
                (
                    Color32::from_rgb(0x23, 0x2D, 0x44),
                    Color32::from_rgb(0x42, 0x54, 0x78),
                    TEXT_PRIMARY,
                )
            } else {
                (BG_CARD_ALT, BORDER_STRONG, TEXT_PRIMARY)
            }
        }
        BtnKind::ToggleActive => {
            if hovered {
                (
                    Color32::from_rgb(0x17, 0x3B, 0x36),
                    ACCENT_MINT,
                    ACCENT_MINT,
                )
            } else {
                (
                    Color32::from_rgb(0x13, 0x2F, 0x2D),
                    ACCENT_MINT,
                    ACCENT_MINT,
                )
            }
        }
    }
}

/// Custom-painted button matching the Qt QSS button kinds used by the original.
pub fn button_with(
    ui: &mut Ui,
    text: &str,
    kind: BtnKind,
    enabled: bool,
    width: Option<f32>,
    height: f32,
) -> Response {
    let font = prop(12.0);
    let natural = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), TEXT_PRIMARY)
        .size()
        .x
        + 24.0;
    let w = width.unwrap_or(natural.max(32.0));
    let (rect, resp) = ui.allocate_exact_size(
        vec2(w, height),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hovered = enabled && resp.hovered();
    let down = enabled && resp.is_pointer_button_down_on();
    let (fill, border, fg) = button_colors(kind, enabled, hovered, down);
    let p = ui.painter();
    if fill != Color32::TRANSPARENT || border != Color32::TRANSPARENT {
        if border == Color32::TRANSPARENT {
            p.rect_filled(rect, CornerRadius::same(7), fill);
        } else {
            p.rect(
                rect,
                CornerRadius::same(7),
                fill,
                Stroke::new(1.0_f32, border),
                StrokeKind::Inside,
            );
        }
    }
    let galley = p.layout_no_wrap(text.to_owned(), font, fg);
    p.galley(rect.center() - galley.size() / 2.0, galley, fg);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

pub fn button(ui: &mut Ui, text: &str, kind: BtnKind, enabled: bool) -> Response {
    button_with(ui, text, kind, enabled, None, 28.0)
}

pub fn button_sized(
    ui: &mut Ui,
    text: &str,
    kind: BtnKind,
    enabled: bool,
    w: f32,
    h: f32,
) -> Response {
    button_with(ui, text, kind, enabled, Some(w), h)
}

pub fn button_full(ui: &mut Ui, text: &str, kind: BtnKind, enabled: bool) -> Response {
    let w = ui.available_width();
    button_with(ui, text, kind, enabled, Some(w), 28.0)
}

pub fn toggle_button(
    ui: &mut Ui,
    text: &str,
    selected: bool,
    enabled: bool,
    width: Option<f32>,
) -> Response {
    button_with(
        ui,
        text,
        if selected {
            BtnKind::ToggleActive
        } else {
            BtnKind::Toggle
        },
        enabled,
        width,
        27.0,
    )
}

pub fn nav_bar_button(ui: &mut Ui, text: &str, active: bool) -> Response {
    button_with(
        ui,
        text,
        if active {
            BtnKind::NavActive
        } else {
            BtnKind::Nav
        },
        true,
        None,
        28.0,
    )
}

/// Custom checkbox matching the 16 px mint tick of the original design.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, text: &str) -> bool {
    let font = prop(12.0);
    let text_w = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), TEXT_PRIMARY)
        .size()
        .x;
    let (rect, resp) = ui.allocate_exact_size(vec2(16.0 + 8.0 + text_w, 24.0), Sense::click());
    let inside = rect.shrink2(vec2(0.0, (rect.height() - 18.0) * 0.5));
    let box_rect = Rect::from_min_size(
        pos2(inside.left(), inside.center().y - 8.0),
        vec2(16.0, 16.0),
    );
    let p = ui.painter();
    let hovered = resp.hovered();
    p.rect(
        box_rect,
        CornerRadius::same(4),
        if *checked {
            ACCENT_MINT
        } else if hovered {
            Color32::from_rgb(0x11, 0x1A, 0x29)
        } else {
            BG_INPUT
        },
        Stroke::new(
            1.0_f32,
            if *checked {
                ACCENT_MINT
            } else if hovered {
                ACCENT_MINT_DIM
            } else {
                BORDER_STRONG
            },
        ),
        StrokeKind::Inside,
    );
    if *checked {
        let s = Stroke::new(2.0_f32, Color32::from_rgb(0x06, 0x21, 0x1D));
        p.line_segment(
            [
                pos2(box_rect.left() + 3.5, box_rect.center().y + 0.5),
                pos2(box_rect.left() + 6.5, box_rect.center().y + 3.8),
            ],
            s,
        );
        p.line_segment(
            [
                pos2(box_rect.left() + 6.5, box_rect.center().y + 3.8),
                pos2(box_rect.right() - 3.0, box_rect.top() + 4.6),
            ],
            s,
        );
    }
    let tx = pos2(box_rect.right() + 8.0, rect.center().y - 9.0);
    p.text(tx, Align2::LEFT_TOP, text, font, TEXT_PRIMARY);
    let clicked = resp.clicked();
    if clicked {
        *checked = !*checked;
    }
    clicked
}

pub fn card_with<R>(
    ui: &mut Ui,
    soft: bool,
    margin_x: i8,
    margin_y: i8,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let fill = if soft { BG_PANEL } else { BG_CARD };
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(margin_x, margin_y))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui)
        })
        .inner
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_with(ui, false, 14, 12, add)
}

pub fn card_soft<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_with(ui, true, 14, 12, add)
}

pub fn section_title(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).size(11.0).color(TEXT_SECONDARY)).extend())
}

pub fn muted(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).size(11.0).color(TEXT_MUTED)).extend())
}

pub fn secondary(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(TEXT_SECONDARY)).extend())
}

pub fn mono_label(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    ui.add(egui::Label::new(RichText::new(text).font(mono(size)).color(color)).extend())
}

pub fn progress_bar(
    ui: &mut Ui,
    frac: f32,
    chunk: Color32,
    height: f32,
    text: Option<&str>,
) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(5),
        BG_INPUT,
        Stroke::new(1.0_f32, BORDER_SUBTLE),
        StrokeKind::Inside,
    );
    let frac = frac.clamp(0.0, 1.0);
    if frac > 0.0 {
        let inner = rect.shrink2(vec2(1.0, 1.0));
        let fill = Rect::from_min_size(
            inner.min,
            vec2((inner.width() * frac).max(2.0), inner.height()),
        );
        p.rect_filled(fill, CornerRadius::same(4), chunk);
    }
    if let Some(t) = text {
        if !t.is_empty() {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                t,
                prop(9.5),
                TEXT_SECONDARY,
            );
        }
    }
    resp
}

pub fn draw_dashed(
    painter: &egui::Painter,
    a: Pos2,
    b: Pos2,
    color: Color32,
    width: f32,
    dash: f32,
    gap: f32,
) {
    for sh in egui::Shape::dashed_line(&[a, b], Stroke::new(width, color), dash, gap) {
        painter.add(sh);
    }
}

// ----------------------------------------------------------------------------- logo and status

pub fn logo_badge(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(8),
        Color32::from_rgb(0x1A, 0x26, 0x39),
        Stroke::new(1.4_f32, ACCENT_MINT),
        StrokeKind::Inside,
    );
    let bars = [
        (7.0, 8.0, ACCENT_MINT),
        (11.5, 15.0, ACCENT_CORAL),
        (16.0, 12.0, ACCENT_BLUE),
        (20.5, 6.0, ACCENT_MINT),
    ];
    for (x, h, c) in bars {
        let r = Rect::from_min_size(rect.min + vec2(x - 1.0, 22.0 - h), vec2(2.8, h));
        p.rect_filled(r, CornerRadius::same(2), c);
    }
}

pub fn status_pill(ui: &mut Ui, connected: bool, text: &str) {
    let font = prop(12.0);
    let tw = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), TEXT_PRIMARY)
        .size()
        .x;
    let w = (tw + 36.0).max(146.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
    let p = ui.painter();
    let (bg, bd, dot) = if connected {
        (
            Color32::from_rgb(0x0F, 0x2A, 0x27),
            Color32::from_rgb(0x1F, 0x6B, 0x62),
            ACCENT_MINT,
        )
    } else {
        (
            Color32::from_rgb(0x1A, 0x20, 0x30),
            BORDER_SUBTLE,
            ACCENT_AMBER,
        )
    };
    p.rect(
        rect,
        CornerRadius::same(13),
        bg,
        Stroke::new(1.0_f32, bd),
        StrokeKind::Inside,
    );
    p.circle_filled(
        pos2(rect.left() + 14.0, rect.center().y),
        6.5,
        dot.gamma_multiply(0.25),
    );
    p.circle_filled(pos2(rect.left() + 14.0, rect.center().y), 3.4, dot);
    p.text(
        pos2(rect.left() + 25.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        if connected {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        },
    );
}

// ----------------------------------------------------------------------------- travel tower

#[allow(clippy::too_many_arguments)]
pub fn travel_tower(
    ui: &mut Ui,
    ui_idx: usize,
    travel_mm: f32,
    press_mm: f32,
    release_mm: f32,
    rt_on: bool,
    rt_mm: f32,
    pressed: bool,
    calibrated: bool,
    key_label: &str,
) {
    let size = ui.available_size();
    let (rect, _) =
        ui.allocate_exact_size(vec2(size.x.max(102.0), size.y.max(220.0)), Sense::hover());
    let accent = CH_COLORS[ui_idx % 4];
    let p = ui.painter();
    let bg = if pressed {
        Color32::from_rgb(0x1A, 0x17, 0x24)
    } else {
        BG_INPUT
    };
    let bd = if pressed { ACCENT_CORAL } else { BORDER_SUBTLE };
    p.rect(
        rect,
        CornerRadius::same(9),
        bg,
        Stroke::new(if pressed { 1.3_f32 } else { 1.0_f32 }, bd),
        StrokeKind::Inside,
    );

    let w = rect.width();
    let _h = rect.height();
    p.text(
        pos2(rect.left() + 10.0, rect.top() + 8.0),
        Align2::LEFT_CENTER,
        format!("CH{}", ui_idx + 1),
        prop(10.0),
        TEXT_MUTED,
    );

    let badge = Rect::from_min_size(
        pos2(rect.right() - 38.0, rect.top() + 7.0),
        vec2(28.0, 20.0),
    );
    let badge_bg = if pressed {
        ACCENT_CORAL
    } else {
        accent.gamma_multiply(0.24)
    };
    p.rect(
        badge,
        CornerRadius::same(5),
        badge_bg,
        Stroke::new(1.0_f32, if pressed { ACCENT_CORAL } else { accent }),
        StrokeKind::Inside,
    );
    p.text(
        badge.center(),
        Align2::CENTER_CENTER,
        truncate_label(key_label, 3),
        mono(10.5),
        if pressed {
            Color32::from_rgb(0x0B, 0x0E, 0x14)
        } else {
            TEXT_PRIMARY
        },
    );

    let top_y = rect.top() + 36.0;
    let bot_y = rect.bottom() - 46.0;
    let track_h = (bot_y - top_y).max(60.0);
    let track_w = (w * 0.34).clamp(22.0, 38.0);
    let track_x = rect.center().x - track_w * 0.5;
    let track = Rect::from_min_size(pos2(track_x, top_y), vec2(track_w, track_h));
    p.rect(
        track,
        CornerRadius::same(6),
        Color32::from_rgb(0x0A, 0x0D, 0x14),
        Stroke::new(1.0_f32, Color32::from_rgb(0x26, 0x31, 0x49)),
        StrokeKind::Inside,
    );

    let tick_pen = Stroke::new(1.0_f32, Color32::from_rgb(0x26, 0x31, 0x49));
    for mm in [0.5_f32, 1.0, 1.5, 2.0, 2.5, 3.0] {
        let yy = top_y + (mm / TRAVEL_MAX_MM) * track_h;
        p.line_segment([pos2(track_x - 6.0, yy), pos2(track_x - 2.0, yy)], tick_pen);
        p.line_segment(
            [
                pos2(track_x + track_w + 2.0, yy),
                pos2(track_x + track_w + 6.0, yy),
            ],
            tick_pen,
        );
    }

    let fill_h = (travel_mm.clamp(0.0, TRAVEL_MAX_MM) / TRAVEL_MAX_MM) * track_h;
    if fill_h > 1.5 {
        let col = if pressed { ACCENT_CORAL } else { accent };
        let fr = Rect::from_min_size(
            pos2(track_x + 2.0, top_y + 2.0),
            vec2(track_w - 4.0, (fill_h - 3.0).max(2.0)),
        );
        // A small vertical gradient, imitating the original QLinearGradient fill.
        let bands = 12;
        let band_h = fr.height() / bands as f32;
        for k in 0..bands {
            let t = k as f32 / (bands - 1).max(1) as f32;
            let c = if k == 0 {
                col.gamma_multiply(0.72)
            } else {
                Color32::from_rgb(
                    (col.r() as f32 * (0.55 + 0.45 * t)) as u8,
                    (col.g() as f32 * (0.55 + 0.45 * t)) as u8,
                    (col.b() as f32 * (0.55 + 0.45 * t)) as u8,
                )
            };
            let band = Rect::from_min_size(
                pos2(fr.left(), fr.top() + k as f32 * band_h),
                vec2(fr.width(), band_h + 0.5),
            );
            p.rect_filled(
                band,
                CornerRadius::same(if k == 0 || k == bands - 1 { 4 } else { 0 }),
                c,
            );
        }
    }

    let ry = top_y + (release_mm.clamp(0.0, TRAVEL_MAX_MM) / TRAVEL_MAX_MM) * track_h;
    draw_dashed(
        p,
        pos2(track_x - 8.0, ry),
        pos2(track_x + track_w + 8.0, ry),
        ACCENT_AMBER,
        1.4,
        4.0,
        3.0,
    );
    let py = top_y + (press_mm.clamp(0.0, TRAVEL_MAX_MM) / TRAVEL_MAX_MM) * track_h;
    p.line_segment(
        [pos2(track_x - 10.0, py), pos2(track_x + track_w + 10.0, py)],
        Stroke::new(1.8_f32, ACCENT_MINT),
    );

    p.text(
        pos2(rect.center().x, bot_y + 15.0),
        Align2::CENTER_CENTER,
        format!("{:.2} mm", travel_mm.clamp(0.0, TRAVEL_MAX_MM)),
        mono(12.0),
        if pressed { ACCENT_CORAL } else { TEXT_PRIMARY },
    );
    let (sub, sc) = if !calibrated {
        ("未校准".to_string(), ACCENT_AMBER)
    } else if rt_on {
        (format!("RT {:.2}", rt_mm), ACCENT_MINT)
    } else {
        (format!("触发 {:.2}", press_mm), TEXT_MUTED)
    };
    p.text(
        pos2(rect.center().x, bot_y + 33.0),
        Align2::CENTER_CENTER,
        sub,
        prop(10.0),
        sc,
    );
}

pub fn truncate_label(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

// ----------------------------------------------------------------------------- oscilloscope

pub struct Waveform {
    pub samples: usize,
    pub traces: [VecDeque<f32>; 4],
    pub paused: bool,
}

impl Waveform {
    pub fn new(samples: usize) -> Self {
        Self {
            samples,
            traces: std::array::from_fn(|_| VecDeque::from(vec![0.0_f32; samples])),
            paused: false,
        }
    }

    pub fn push(&mut self, travels_mm: &[f32; 4]) {
        if self.paused {
            return;
        }
        for i in 0..4 {
            while self.traces[i].len() >= self.samples {
                self.traces[i].pop_front();
            }
            self.traces[i].push_back(travels_mm[i].clamp(0.0, TRAVEL_MAX_MM));
        }
    }

    pub fn clear(&mut self) {
        for tr in &mut self.traces {
            tr.clear();
            tr.extend(std::iter::repeat_n(0.0, self.samples));
        }
    }
}

pub fn waveform_plot(ui: &mut Ui, wf: &Waveform) {
    let size = ui.available_size();
    let (rect, _) = ui.allocate_exact_size(vec2(size.x, size.y.max(148.0)), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(8),
        BG_INPUT,
        Stroke::new(1.0_f32, BORDER_SUBTLE),
        StrokeKind::Inside,
    );

    let ml = 36.0;
    let mr = 10.0;
    let mt = 10.0;
    let mb = 22.0;
    let x0 = rect.left() + ml;
    let y0 = rect.top() + mt;
    let pw = (rect.width() - ml - mr).max(20.0);
    let ph = (rect.height() - mt - mb).max(20.0);

    for mm in [0.0_f32, 1.0, 2.0, 3.0, 3.5] {
        let yy = y0 + (1.0 - mm / TRAVEL_MAX_MM) * ph;
        draw_dashed(
            p,
            pos2(x0, yy),
            pos2(x0 + pw, yy),
            Color32::from_rgb(0x1B, 0x24, 0x37),
            1.0,
            2.0,
            3.0,
        );
        p.text(
            pos2(x0 - 6.0, yy),
            Align2::RIGHT_CENTER,
            format!("{mm:.1}"),
            prop(9.0),
            TEXT_MUTED,
        );
    }

    let n = wf.samples.max(2);
    let dx = pw / (n - 1) as f32;
    for ch in 0..4 {
        let pts: Vec<Pos2> = wf.traces[ch]
            .iter()
            .enumerate()
            .map(|(i, &val)| {
                pos2(
                    x0 + i as f32 * dx,
                    y0 + (1.0 - val.clamp(0.0, TRAVEL_MAX_MM) / TRAVEL_MAX_MM) * ph,
                )
            })
            .collect();
        if pts.len() >= 2 {
            p.add(egui::Shape::line(pts, Stroke::new(1.7_f32, CH_COLORS[ch])));
        }
    }
    p.text(
        pos2(x0 + pw, rect.bottom() - 9.0),
        Align2::RIGHT_CENTER,
        "顶部 3.5 mm  ·  底部 0.0 mm",
        prop(9.5),
        TEXT_MUTED,
    );
}

// ----------------------------------------------------------------------------- OLED display

pub fn oled_preview(ui: &mut Ui, frame: &[u8], phosphor: Color32, show_grid: bool, height: f32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(9),
        Color32::from_rgb(0x05, 0x07, 0x0B),
        Stroke::new(1.5_f32, Color32::from_rgb(0x27, 0x33, 0x4D)),
        StrokeKind::Inside,
    );
    let pad = 10.0;
    let aw = (w - pad * 2.0).max(128.0);
    let ah = (height - pad * 2.0).max(32.0);
    let cell = (aw / 128.0).min(ah / 32.0).max(1.0);
    let dw = cell * 128.0;
    let dh = cell * 32.0;
    let ox = rect.center().x - dw * 0.5;
    let oy = rect.center().y - dh * 0.5;
    p.rect_filled(
        Rect::from_min_size(pos2(ox - 1.0, oy - 1.0), vec2(dw + 2.0, dh + 2.0)),
        0,
        Color32::from_rgb(0x07, 0x0B, 0x10),
    );
    let gap = if show_grid && cell >= 3.0 {
        0.22 * cell
    } else {
        0.0
    };
    let px = (cell - gap).max(1.0);
    if frame.len() < 512 {
        return;
    }
    for page in 0..4 {
        let base = page * 128;
        for x in 0..128 {
            let b = frame[base + x];
            if b == 0 {
                continue;
            }
            let xx = ox + x as f32 * cell;
            for bit in 0..8 {
                if b & (1 << bit) != 0 {
                    let yy = oy + (page * 8 + bit) as f32 * cell;
                    p.rect_filled(Rect::from_min_size(pos2(xx, yy), vec2(px, px)), 0, phosphor);
                }
            }
        }
    }
}

// ----------------------------------------------------------------------------- hardware keypad / EC11

#[allow(clippy::too_many_arguments)]
pub fn keypad_live(
    ui: &mut Ui,
    labels: &[String; 4],
    pressed: &[bool; 4],
    depth: &[f32; 4],
    enc_steps: i32,
    enc_btn: bool,
    enc_flash: bool,
    height: f32,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(14),
        BG_INPUT,
        Stroke::new(1.3_f32, BORDER_STRONG),
        StrokeKind::Inside,
    );

    let area_w = rect.width() - 108.0;
    let gap = 8.0;
    let kw = ((area_w - gap * 5.0) / 4.0).max(36.0);
    let kh = (rect.height() - 30.0).min(68.0);
    let ky = rect.top() + (rect.height() - kh) * 0.5;
    for i in 0..4 {
        let kx = rect.left() + 12.0 + gap + i as f32 * (kw + gap);
        let depth_px = depth[i].clamp(0.0, 1.0) * 4.5;
        p.rect(
            Rect::from_min_size(pos2(kx, ky), vec2(kw, kh)),
            CornerRadius::same(8),
            Color32::from_rgb(0x08, 0x0B, 0x10),
            Stroke::new(1.0_f32, Color32::from_rgb(0x22, 0x2C, 0x42)),
            StrokeKind::Inside,
        );
        let cap = Rect::from_min_size(
            pos2(kx + 2.0, ky + 1.0 + depth_px),
            vec2(kw - 4.0, kh - 6.0),
        );
        let col = CH_COLORS[i];
        if pressed[i] {
            p.rect(
                cap,
                CornerRadius::same(7),
                col,
                Stroke::new(1.4_f32, col.gamma_multiply(1.2)),
                StrokeKind::Inside,
            );
        } else {
            p.rect(
                cap,
                CornerRadius::same(7),
                Color32::from_rgb(0x1A, 0x22, 0x33),
                Stroke::new(1.1_f32, col.gamma_multiply(0.66)),
                StrokeKind::Inside,
            );
        }
        p.text(
            cap.center(),
            Align2::CENTER_CENTER,
            truncate_label(&labels[i], 3),
            mono(14.0),
            if pressed[i] {
                Color32::from_rgb(0x0B, 0x0E, 0x14)
            } else {
                TEXT_PRIMARY
            },
        );
    }

    let cx = rect.right() - 50.0;
    let cy = rect.center().y - 4.0;
    let r = 28.0_f32.min(rect.height() * 0.27);
    if enc_flash || enc_btn {
        let glow = if enc_btn { ACCENT_CORAL } else { ACCENT_BLUE };
        p.circle_filled(
            pos2(cx, cy),
            r + 6.0,
            Color32::from_rgba_unmultiplied(glow.r(), glow.g(), glow.b(), 120),
        );
    }
    p.circle(
        pos2(cx, cy),
        r,
        Color32::from_rgb(0x1A, 0x22, 0x33),
        Stroke::new(1.5_f32, if enc_btn { ACCENT_CORAL } else { ACCENT_BLUE }),
    );
    let ang = -(enc_steps as f32) * (std::f32::consts::TAU / 30.0) - std::f32::consts::FRAC_PI_2;
    p.line_segment(
        [
            pos2(cx + ang.cos() * r * 0.25, cy + ang.sin() * r * 0.25),
            pos2(cx + ang.cos() * r * 0.78, cy + ang.sin() * r * 0.78),
        ],
        Stroke::new(2.2_f32, TEXT_PRIMARY),
    );
    p.text(
        pos2(cx, cy + r + 12.0),
        Align2::CENTER_CENTER,
        "EC11",
        mono(9.0),
        TEXT_SECONDARY,
    );
}

// ----------------------------------------------------------------------------- Flash map

pub fn flash_bar(ui: &mut Ui, total_pages: u32, assets: &[(u8, u32, u32)], selected_id: u8) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 26.0), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(6),
        BG_INPUT,
        Stroke::new(1.0_f32, BORDER_SUBTLE),
        StrokeKind::Inside,
    );
    let total = total_pages.max(1) as f32;
    let inner_w = rect.width() - 6.0;
    let step = inner_w / total;
    for &(aid, sp, pc) in assets {
        let col = if aid == selected_id {
            ACCENT_MINT
        } else {
            CH_COLORS[aid as usize % 4]
        };
        let rx = rect.left() + 3.0 + sp as f32 * step;
        let rw = (pc as f32 * step - 1.5).max(4.0);
        p.rect_filled(
            Rect::from_min_size(pos2(rx, rect.top() + 4.0), vec2(rw, rect.height() - 8.0)),
            CornerRadius::same(3),
            col,
        );
    }
    for i in 1..total_pages.max(1) {
        let xx = rect.left() + 3.0 + i as f32 * step;
        p.line_segment(
            [pos2(xx, rect.top() + 3.0), pos2(xx, rect.bottom() - 3.0)],
            Stroke::new(0.8_f32, Color32::from_rgb(0x0D, 0x11, 0x19)),
        );
    }
}

// ----------------------------------------------------------------------------- common horizontal helpers

/// Allocate an exact-width column inside a horizontal row.
pub fn column<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(
        vec2(width, ui.available_height()),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(width);
            ui.set_max_width(width);
            add(ui)
        },
    )
    .inner
}

/// Equal four-column grid with 12 px gaps, used on trigger/keymap/calibration pages.
pub fn four_columns(ui: &mut Ui, mut add: impl FnMut(&mut Ui, usize)) {
    let gap = 12.0;
    let total = ui.available_width();
    let target_w = ((total - gap * 3.0) / 4.0).max(80.0);
    let h = ui.available_height();
    // egui's allocate_ui_with_layout adds item_spacing to the child frame
    // width. Subtract one gap so the visible card is exactly target_w wide
    // and the four cards plus their gaps fit the available row.
    let desired_w = (target_w - gap).max(40.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for i in 0..4 {
            ui.allocate_ui_with_layout(
                vec2(desired_w, h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(desired_w);
                    ui.set_max_width(desired_w);
                    add(ui, i);
                },
            );
        }
    });
}
