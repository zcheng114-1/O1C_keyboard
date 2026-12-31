//! Interactive crop dialog with live 128x32 OLED preview.

use eframe::egui::{
    self, pos2, vec2, Color32, Context, CornerRadius, CursorIcon, Id, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Ui,
};
use image::RgbaImage;

use crate::core::media::{self, ConvertOptions, CropBox, SourceImage};
use crate::theme::*;
use crate::widgets::{self, BtnKind};

#[derive(Clone, Debug)]
pub enum CropOutcome {
    Apply {
        result: Option<CropBox>,
        cleared: bool,
    },
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    Move,
    New,
    Tl,
    Tr,
    Bl,
    Br,
    T,
    B,
    L,
    R,
}

impl DragMode {
    fn has_left(self) -> bool {
        matches!(self, DragMode::Tl | DragMode::Bl | DragMode::L)
    }
    fn has_right(self) -> bool {
        matches!(self, DragMode::Tr | DragMode::Br | DragMode::R)
    }
    fn has_top(self) -> bool {
        matches!(self, DragMode::Tl | DragMode::Tr | DragMode::T)
    }
    fn has_bottom(self) -> bool {
        matches!(self, DragMode::Bl | DragMode::Br | DragMode::B)
    }
    fn is_corner(self) -> bool {
        matches!(
            self,
            DragMode::Tl | DragMode::Tr | DragMode::Bl | DragMode::Br
        )
    }
}

pub struct CropDialog {
    rgba: RgbaImage,
    img_w: u32,
    img_h: u32,
    is_animated: bool,
    frame_count: usize,
    base_options: ConvertOptions,
    phosphor_idx: usize,
    lock_ratio: bool,
    box_f: [f32; 4],
    spin: [i32; 4],
    drag_mode: Option<DragMode>,
    drag_start_img: (f32, f32),
    drag_start_box: [f32; 4],
    texture: Option<TextureHandle>,
    preview_frame: Vec<u8>,
}

const MIN_SIZE: f32 = 4.0;
const HANDLE_TOL: f32 = 9.0;

fn round_i(v: f32) -> i32 {
    v.round() as i32
}

impl CropDialog {
    pub fn new(
        src: SourceImage,
        initial_box: Option<CropBox>,
        mut options: ConvertOptions,
        phosphor_idx: usize,
    ) -> Self {
        let w = src.width.max(1);
        let h = src.height.max(1);
        let b = if let Some(ib) = initial_box {
            media::clamp_crop_box(Some(ib), w, h)
                .unwrap_or_else(|| media::default_4to1_crop_box(w, h))
        } else {
            media::default_4to1_crop_box(w, h)
        };
        let mut lock_ratio = true;
        if initial_box.is_some() {
            let cw = (b.2 - b.0).max(1) as f32;
            let ch = (b.3 - b.1).max(1) as f32;
            if (cw / ch - 4.0).abs() > 0.08 {
                lock_ratio = false;
            }
        }
        let box_f = [b.0 as f32, b.1 as f32, b.2 as f32, b.3 as f32];
        let spin = [b.0, b.1, b.2 - b.0, b.3 - b.1];
        options.crop_box = Some(b);
        let preview_frame = media::render_rgba_to_frame512(&src.rgba, &options);
        Self {
            rgba: src.rgba,
            img_w: w,
            img_h: h,
            is_animated: src.is_animated,
            frame_count: src.frame_count,
            base_options: options,
            phosphor_idx,
            lock_ratio,
            box_f,
            spin,
            drag_mode: None,
            drag_start_img: (0.0, 0.0),
            drag_start_box: box_f,
            texture: None,
            preview_frame,
        }
    }

    fn int_box(&self) -> CropBox {
        let w = self.img_w.max(1) as f32;
        let h = self.img_h.max(1) as f32;
        let x0 = round_i(self.box_f[0]).clamp(0, (self.img_w - 1).max(0) as i32);
        let y0 = round_i(self.box_f[1]).clamp(0, (self.img_h - 1).max(0) as i32);
        let x1 = round_i(self.box_f[2]).clamp(x0 + 1, self.img_w.max(1) as i32);
        let y1 = round_i(self.box_f[3]).clamp(y0 + 1, self.img_h.max(1) as i32);
        let _ = (w, h);
        (x0, y0, x1, y1)
    }

    fn sync_spin_from_box(&mut self) {
        let (x0, y0, x1, y1) = self.int_box();
        self.spin = [x0, y0, x1 - x0, y1 - y0];
    }

    fn after_box_changed(&mut self) {
        self.sync_spin_from_box();
        self.refresh_preview();
    }

    fn refresh_preview(&mut self) {
        let mut opts = self.base_options.clone();
        opts.crop_box = Some(self.int_box());
        self.preview_frame = media::render_rgba_to_frame512(&self.rgba, &opts);
    }

    fn set_max_4to1(&mut self) {
        let b = media::default_4to1_crop_box(self.img_w, self.img_h);
        self.box_f = [b.0 as f32, b.1 as f32, b.2 as f32, b.3 as f32];
        self.after_box_changed();
    }

    fn center_box(&mut self) {
        let (x0, y0, x1, y1) = self.int_box();
        let cw = x1 - x0;
        let ch = y1 - y0;
        let nx0 = (self.img_w as i32 - cw) / 2;
        let ny0 = (self.img_h as i32 - ch) / 2;
        self.box_f = [nx0 as f32, ny0 as f32, (nx0 + cw) as f32, (ny0 + ch) as f32];
        self.after_box_changed();
    }

    fn reset_full(&mut self) {
        self.lock_ratio = false;
        self.box_f = [0.0, 0.0, self.img_w as f32, self.img_h as f32];
        self.after_box_changed();
    }

    fn fit_box_to_4to1(&mut self) {
        let (x0, y0, x1, y1) = self.int_box();
        let cx = (x0 + x1) as f32 * 0.5;
        let cy = (y0 + y1) as f32 * 0.5;
        let mut cw = (x1 - x0) as f32;
        let mut ch = (y1 - y0) as f32;
        if cw / ch.max(1.0) > 4.0 {
            ch = cw / 4.0;
        } else {
            cw = ch * 4.0;
        }
        let mw = self.img_w as f32;
        let mh = self.img_h as f32;
        let scale_down = 1.0_f32.min(mw / cw.max(1.0)).min(mh / ch.max(1.0));
        cw *= scale_down;
        cw = cw.max(if self.img_w >= 4 { 4.0 } else { 1.0 });
        ch = (cw / 4.0).max(1.0);
        if ch > mh {
            ch = mh;
            cw = ch * 4.0;
        }
        let nx0 = (cx - cw * 0.5).clamp(0.0, (mw - cw).max(0.0));
        let ny0 = (cy - ch * 0.5).clamp(0.0, (mh - ch).max(0.0));
        self.box_f = [
            nx0.round(),
            ny0.round(),
            (nx0 + cw).round(),
            (ny0 + ch).round(),
        ];
        self.after_box_changed();
    }

    fn apply_spin_change(&mut self, field: usize) {
        let mut x = self.spin[0];
        let mut y = self.spin[1];
        let mut w = self.spin[2].max(1);
        let mut h = self.spin[3].max(1);
        let iw = self.img_w as i32;
        let ih = self.img_h as i32;
        if self.lock_ratio {
            if field == 3 {
                w = (h * 4).max(1).min(iw.max(1));
                h = (w as f32 / 4.0).round().max(1.0) as i32;
            } else {
                h = ((w as f32 / 4.0).round().max(1.0) as i32).min(ih.max(1));
                if h * 4 > iw {
                    w = iw.max(1);
                    h = ((w as f32 / 4.0).round().max(1.0) as i32).max(1);
                }
            }
        }
        w = w.clamp(1, iw.max(1));
        h = h.clamp(1, ih.max(1));
        x = x.clamp(0, (iw - w).max(0));
        y = y.clamp(0, (ih - h).max(0));
        self.spin = [x, y, w, h];
        self.box_f = [x as f32, y as f32, (x + w) as f32, (y + h) as f32];
        self.after_box_changed();
    }

    fn ensure_texture(&mut self, ctx: &Context) -> TextureHandle {
        if self.texture.is_none() {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [self.img_w as usize, self.img_h as usize],
                self.rgba.as_raw(),
            );
            self.texture = Some(ctx.load_texture("o1c_crop_source", image, TextureOptions::LINEAR));
        }
        self.texture.clone().unwrap()
    }

    fn display_rect(image_rect: Rect, iw: u32, ih: u32) -> (Rect, f32) {
        let pad = 18.0;
        let avail_w = (image_rect.width() - pad * 2.0).max(1.0);
        let avail_h = (image_rect.height() - pad * 2.0).max(1.0);
        let scale = (avail_w / iw.max(1) as f32)
            .min(avail_h / ih.max(1) as f32)
            .max(1e-5);
        let dw = iw as f32 * scale;
        let dh = ih as f32 * scale;
        let dx = image_rect.center().x - dw * 0.5;
        let dy = image_rect.center().y - dh * 0.5;
        (Rect::from_min_size(pos2(dx, dy), vec2(dw, dh)), scale)
    }

    fn hit_test(pos: Pos2, br: Rect) -> DragMode {
        let cx = br.center().x;
        let cy = br.center().y;
        let handles = [
            (DragMode::Tl, br.left(), br.top()),
            (DragMode::Tr, br.right(), br.top()),
            (DragMode::Bl, br.left(), br.bottom()),
            (DragMode::Br, br.right(), br.bottom()),
            (DragMode::T, cx, br.top()),
            (DragMode::B, cx, br.bottom()),
            (DragMode::L, br.left(), cy),
            (DragMode::R, br.right(), cy),
        ];
        for (m, hx, hy) in handles {
            if (pos.x - hx).abs() <= HANDLE_TOL && (pos.y - hy).abs() <= HANDLE_TOL {
                return m;
            }
        }
        if br.contains(pos) {
            DragMode::Move
        } else {
            DragMode::New
        }
    }

    fn update_drag(&mut self, mode: DragMode, ix: f32, iy: f32) {
        let [sx0, sy0, sx1, sy1] = self.drag_start_box;
        let mw = self.img_w as f32;
        let mh = self.img_h as f32;
        let min_w = MIN_SIZE.min(mw);
        let min_h = MIN_SIZE.min(mh);
        let (ax0, ay0) = self.drag_start_img;
        let nb: [f32; 4];

        if mode == DragMode::Move {
            let dx = ix - ax0;
            let dy = iy - ay0;
            let cw = sx1 - sx0;
            let ch = sy1 - sy0;
            let nx0 = (sx0 + dx).clamp(0.0, (mw - cw).max(0.0));
            let ny0 = (sy0 + dy).clamp(0.0, (mh - ch).max(0.0));
            nb = [nx0, ny0, nx0 + cw, ny0 + ch];
        } else if mode == DragMode::New {
            let dx = ix - ax0;
            let dy = iy - ay0;
            let sgn_x = if dx >= 0.0 { 1.0 } else { -1.0 };
            let sgn_y = if dy >= 0.0 { 1.0 } else { -1.0 };
            if self.lock_ratio {
                let aw = dx.abs();
                let ah = dy.abs();
                let mut w = min_w.max(aw).max(ah * 4.0);
                let mut h = w / 4.0;
                let max_x = if sgn_x > 0.0 { mw - ax0 } else { ax0 };
                let max_y = if sgn_y > 0.0 { mh - ay0 } else { ay0 };
                let limit = ((max_x / w.max(1e-6)).min(max_y / h.max(1e-6))).min(1.0);
                w = (w * limit).max(1.0);
                h = (w / 4.0).max(1.0);
                let (x0, x1) = if sgn_x > 0.0 {
                    (ax0, ax0 + w)
                } else {
                    (ax0 - w, ax0)
                };
                let (y0, y1) = if sgn_y > 0.0 {
                    (ay0, ay0 + h)
                } else {
                    (ay0 - h, ay0)
                };
                nb = [x0, y0, x1, y1];
            } else {
                let (x0, mut x1) = if ax0 <= ix { (ax0, ix) } else { (ix, ax0) };
                let (y0, mut y1) = if ay0 <= iy { (ay0, iy) } else { (iy, ay0) };
                if x1 - x0 < min_w {
                    x1 = (x0 + min_w).min(mw);
                }
                if y1 - y0 < min_h {
                    y1 = (y0 + min_h).min(mh);
                }
                nb = [x0, y0, x1, y1];
            }
        } else if self.lock_ratio {
            if mode.is_corner() {
                let ax = if mode.has_left() { sx1 } else { sx0 };
                let ay = if mode.has_top() { sy1 } else { sy0 };
                let max_w0 = if mode.has_left() { ax } else { mw - ax };
                let max_h0 = if mode.has_top() { ay } else { mh - ay };
                let max_w = max_w0.min(max_h0 * 4.0);
                let req_w = (ix - ax).abs();
                let req_h = (iy - ay).abs();
                let w = req_w.max(req_h * 4.0).min(max_w).max(min_w.min(max_w));
                let h = (w / 4.0).max(1.0);
                let (x0, x1) = if mode.has_left() {
                    (ax - w, ax)
                } else {
                    (ax, ax + w)
                };
                let (y0, y1) = if mode.has_top() {
                    (ay - h, ay)
                } else {
                    (ay, ay + h)
                };
                nb = [x0, y0, x1, y1];
            } else if mode == DragMode::L || mode == DragMode::R {
                let cy = (sy0 + sy1) * 0.5;
                let max_h = cy.min(mh - cy) * 2.0;
                let ax = if mode == DragMode::L { sx1 } else { sx0 };
                let max_w = (if mode == DragMode::L { ax } else { mw - ax }).min(max_h * 4.0);
                let w = (ix - ax).abs().min(max_w).max(min_w.min(max_w));
                let h = (w / 4.0).max(1.0);
                let (x0, x1) = if mode == DragMode::L {
                    (ax - w, ax)
                } else {
                    (ax, ax + w)
                };
                nb = [x0, cy - h * 0.5, x1, cy + h * 0.5];
            } else {
                // T or B
                let cx = (sx0 + sx1) * 0.5;
                let max_w = cx.min(mw - cx) * 2.0;
                let ay = if mode == DragMode::T { sy1 } else { sy0 };
                let max_h = (if mode == DragMode::T { ay } else { mh - ay }).min(max_w / 4.0);
                let h = (iy - ay)
                    .abs()
                    .min(max_h)
                    .max((min_w / 4.0).max(1.0).min(max_h));
                let w = (h * 4.0).max(1.0);
                let (y0, y1) = if mode == DragMode::T {
                    (ay - h, ay)
                } else {
                    (ay, ay + h)
                };
                nb = [cx - w * 0.5, y0, cx + w * 0.5, y1];
            }
        } else {
            let mut x0 = sx0;
            let mut y0 = sy0;
            let mut x1 = sx1;
            let mut y1 = sy1;
            if mode.has_left() {
                x0 = ix.max(0.0).min(x1 - min_w);
            }
            if mode.has_right() {
                x1 = ix.min(mw).max(x0 + min_w);
            }
            if mode.has_top() {
                y0 = iy.max(0.0).min(y1 - min_h);
            }
            if mode.has_bottom() {
                y1 = iy.min(mh).max(y0 + min_h);
            }
            nb = [x0, y0, x1, y1];
        }

        // Final bounds and minimum-size sanity.
        let mut x0 = nb[0].clamp(0.0, mw);
        let mut y0 = nb[1].clamp(0.0, mh);
        let mut x1 = nb[2].clamp(0.0, mw);
        let mut y1 = nb[3].clamp(0.0, mh);
        if x1 <= x0 {
            x1 = (x0 + 1.0).min(mw);
            x0 = (x1 - 1.0).max(0.0);
        }
        if y1 <= y0 {
            y1 = (y0 + 1.0).min(mh);
            y0 = (y1 - 1.0).max(0.0);
        }
        self.box_f = [x0, y0, x1, y1];
        self.sync_spin_from_box();
    }

    fn box_widget_rect(&self, disp: Rect, scale: f32) -> Rect {
        let x0 = disp.left() + self.box_f[0] * scale;
        let y0 = disp.top() + self.box_f[1] * scale;
        let x1 = disp.left() + self.box_f[2] * scale;
        let y1 = disp.top() + self.box_f[3] * scale;
        Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))
    }

    fn crop_canvas(&mut self, ui: &mut Ui, height: f32) -> bool {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(8),
            Color32::from_rgb(0x0B, 0x0F, 0x17),
            Stroke::new(1.0_f32, BORDER_SUBTLE),
            StrokeKind::Inside,
        );
        let (disp, scale) = Self::display_rect(rect, self.img_w, self.img_h);
        let tex = self.ensure_texture(ui.ctx());

        // Checkerboard under transparent images.
        {
            let cp = painter.with_clip_rect(disp);
            let c1 = Color32::from_rgb(0x1A, 0x21, 0x30);
            let c2 = Color32::from_rgb(0x13, 0x18, 0x24);
            let cell = 10.0;
            let mut yy = disp.top();
            let mut row = 0;
            while yy < disp.bottom() {
                let mut xx = disp.left();
                let mut col = 0;
                while xx < disp.right() {
                    cp.rect_filled(
                        Rect::from_min_size(pos2(xx, yy), vec2(cell, cell)),
                        0,
                        if (row + col) % 2 == 0 { c1 } else { c2 },
                    );
                    xx += cell;
                    col += 1;
                }
                yy += cell;
                row += 1;
            }
            cp.image(
                tex.id(),
                disp,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        let br = self.box_widget_rect(disp, scale);
        // Dark mask outside the crop rectangle.
        let mask = Color32::from_rgba_unmultiplied(5, 8, 14, 175);
        let top_bottom = |top: f32, bottom: f32| {
            Rect::from_min_max(pos2(disp.left(), top), pos2(disp.right(), bottom))
        };
        painter.rect_filled(
            top_bottom(disp.top(), br.top().clamp(disp.top(), disp.bottom())),
            0,
            mask,
        );
        painter.rect_filled(
            top_bottom(br.bottom().clamp(disp.top(), disp.bottom()), disp.bottom()),
            0,
            mask,
        );
        if br.top() < disp.bottom() && br.bottom() > disp.top() {
            let t = br.top().clamp(disp.top(), disp.bottom());
            let b = br.bottom().clamp(disp.top(), disp.bottom());
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(disp.left(), t),
                    pos2(br.left().clamp(disp.left(), disp.right()), b),
                ),
                0,
                mask,
            );
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(br.right().clamp(disp.left(), disp.right()), t),
                    pos2(disp.right(), b),
                ),
                0,
                mask,
            );
        }

        painter.rect_stroke(
            disp,
            0,
            Stroke::new(1.0_f32, Color32::from_rgb(0x2F, 0x3C, 0x56)),
            StrokeKind::Inside,
        );
        let guide = Color32::from_rgba_unmultiplied(45, 212, 191, 90);
        for k in 1..3 {
            let gx = br.left() + br.width() * (k as f32 / 3.0);
            let gy = br.top() + br.height() * (k as f32 / 3.0);
            widgets::draw_dashed(
                painter,
                pos2(gx, br.top()),
                pos2(gx, br.bottom()),
                guide,
                1.0,
                4.0,
                3.0,
            );
            widgets::draw_dashed(
                painter,
                pos2(br.left(), gy),
                pos2(br.right(), gy),
                guide,
                1.0,
                4.0,
                3.0,
            );
        }
        painter.rect_stroke(br, 0, Stroke::new(1.8_f32, ACCENT_MINT), StrokeKind::Inside);

        let cx = br.center().x;
        let cy = br.center().y;
        for (hx, hy, corner) in [
            (br.left(), br.top(), true),
            (br.right(), br.top(), true),
            (br.left(), br.bottom(), true),
            (br.right(), br.bottom(), true),
            (cx, br.top(), false),
            (cx, br.bottom(), false),
            (br.left(), cy, false),
            (br.right(), cy, false),
        ] {
            let (r, fill, border) = if corner {
                (5.0, ACCENT_MINT, Color32::from_rgb(0x06, 0x21, 0x1D))
            } else {
                (
                    3.5,
                    Color32::from_rgb(0xE8, 0xEE, 0xF8),
                    Color32::TRANSPARENT,
                )
            };
            let hr = Rect::from_center_size(pos2(hx, hy), vec2(r * 2.0, r * 2.0));
            if corner {
                painter.rect(
                    hr,
                    CornerRadius::same(3),
                    fill,
                    Stroke::new(1.2_f32, border),
                    StrokeKind::Inside,
                );
            } else {
                painter.rect_filled(hr, CornerRadius::same(2), fill);
            }
        }

        // Size pill near the top-left of the crop rectangle.
        let (bx0, by0, bx1, by1) = self.int_box();
        let tag = format!("{} × {} px", bx1 - bx0, by1 - by0);
        let g = painter.layout_no_wrap(tag.clone(), prop(11.0), TEXT_PRIMARY);
        let tw = g.size().x + 12.0;
        let th = g.size().y + 4.0;
        let tx = (br.left())
            .max(disp.left() + 4.0)
            .min((disp.right() - tw - 4.0).max(disp.left() + 4.0));
        let ty = if br.top() - th - 5.0 >= disp.top() + 6.0 {
            br.top() - th - 5.0
        } else {
            br.bottom() + 5.0
        };
        let pill = Rect::from_min_size(pos2(tx, ty), vec2(tw, th));
        painter.rect(
            pill,
            CornerRadius::same(4),
            Color32::from_rgba_unmultiplied(11, 16, 26, 230),
            Stroke::new(1.0_f32, ACCENT_MINT),
            StrokeKind::Inside,
        );
        painter.galley(pill.center() - g.size() * 0.5, g, TEXT_PRIMARY);

        let pointer = ui.input(|i| i.pointer.interact_pos());
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        let down = ui.input(|i| i.pointer.primary_down());
        let released = ui.input(|i| i.pointer.primary_released());
        let mut changed = false;

        if let Some(pos) = pointer {
            if pressed && rect.contains(pos) {
                let mode = Self::hit_test(pos, br);
                self.drag_mode = Some(mode);
                self.drag_start_img = (
                    ((pos.x - disp.left()) / scale.max(1e-6)).clamp(0.0, self.img_w as f32),
                    ((pos.y - disp.top()) / scale.max(1e-6)).clamp(0.0, self.img_h as f32),
                );
                self.drag_start_box = self.box_f;
            }
            if down {
                if let Some(mode) = self.drag_mode {
                    let ix =
                        ((pos.x - disp.left()) / scale.max(1e-6)).clamp(0.0, self.img_w as f32);
                    let iy = ((pos.y - disp.top()) / scale.max(1e-6)).clamp(0.0, self.img_h as f32);
                    self.update_drag(mode, ix, iy);
                    changed = true;
                }
            }
            if self.drag_mode.is_none() && rect.contains(pos) {
                let icon = match Self::hit_test(pos, br) {
                    DragMode::Tl | DragMode::Br => CursorIcon::ResizeNwSe,
                    DragMode::Tr | DragMode::Bl => CursorIcon::ResizeNeSw,
                    DragMode::L | DragMode::R => CursorIcon::ResizeHorizontal,
                    DragMode::T | DragMode::B => CursorIcon::ResizeVertical,
                    DragMode::Move => CursorIcon::Grab,
                    DragMode::New => CursorIcon::Crosshair,
                };
                ui.ctx().set_cursor_icon(icon);
            }
        }
        if released && self.drag_mode.is_some() {
            self.drag_mode = None;
            self.after_box_changed();
            changed = false;
        }
        if changed {
            self.refresh_preview();
        }
        let _ = response;
        changed
    }

    pub fn show(&mut self, ctx: &Context) -> Option<CropOutcome> {
        let mut outcome: Option<CropOutcome> = None;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return Some(CropOutcome::Cancel);
        }
        let frame = egui::Frame::new()
            .fill(BG_WINDOW)
            .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
            .corner_radius(10)
            .inner_margin(egui::Margin::same(16));
        egui::Modal::new(Id::new("o1c_crop_dialog"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(100))
            .show(ctx, |ui| {
                ui.set_width(808.0);
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(
                        RichText::new(format!("原图尺寸 {} × {} px", self.img_w, self.img_h))
                            .size(13.0)
                            .color(TEXT_PRIMARY),
                    ));
                    if self.is_animated {
                        ui.add(egui::Label::new(
                            RichText::new(format!(
                                "动图 · 共 {} 帧（应用后将统一裁剪所有帧）",
                                self.frame_count
                            ))
                            .size(11.0)
                            .color(ACCENT_AMBER),
                        ));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (x0, y0, x1, y1) = self.int_box();
                        let cw = (x1 - x0).max(1);
                        let ch = (y1 - y0).max(1);
                        widgets::mono_label(
                            ui,
                            &format!(
                                "选区 ({x0}, {y0}) · {cw}×{ch} px · 比例 {:.2}:1",
                                cw as f32 / ch as f32
                            ),
                            12.0,
                            TEXT_PRIMARY,
                        );
                    });
                });

                let changed = self.crop_canvas(ui, 318.0);
                if changed {
                    self.after_box_changed();
                }

                let mut changed_spin: Option<usize> = None;
                let mut toggle_lock = false;
                let mut fit_max = false;
                let mut center = false;
                let mut reset_full = false;
                egui::Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let mut lock = self.lock_ratio;
                            if widgets::checkbox(ui, &mut lock, "锁定 4:1") {
                                self.lock_ratio = lock;
                                if lock {
                                    toggle_lock = true;
                                }
                            }
                            let iw = self.img_w as i32;
                            let ih = self.img_h as i32;
                            for k in 0..4 {
                                let mut v = self.spin[k];
                                let (prefix, lo, hi) = match k {
                                    0 => ("X ", 0, (iw - 1).max(0)),
                                    1 => ("Y ", 0, (ih - 1).max(0)),
                                    2 => ("W ", 1, iw.max(1)),
                                    _ => ("H ", 1, ih.max(1)),
                                };
                                let r = ui.add_sized(
                                    vec2(84.0, 25.0),
                                    egui::DragValue::new(&mut v).prefix(prefix).range(lo..=hi),
                                );
                                if r.changed() {
                                    self.spin[k] = v;
                                    changed_spin = Some(k);
                                }
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if widgets::button(ui, "重置全图", BtnKind::Normal, true)
                                        .clicked()
                                    {
                                        reset_full = true;
                                    }
                                    if widgets::button(ui, "居中", BtnKind::Normal, true).clicked()
                                    {
                                        center = true;
                                    }
                                    if widgets::button(ui, "最大 4:1", BtnKind::Normal, true)
                                        .clicked()
                                    {
                                        fit_max = true;
                                    }
                                },
                            );
                        });
                    });
                if toggle_lock {
                    self.fit_box_to_4to1();
                }
                if let Some(k) = changed_spin {
                    self.apply_spin_change(k);
                }
                if fit_max {
                    self.set_max_4to1();
                }
                if center {
                    self.center_box();
                }
                if reset_full {
                    self.reset_full();
                }

                let mut apply = false;
                let mut clear = false;
                let mut cancel = false;
                ui.horizontal(|ui| {
                    let button_col_w = 150.0;
                    let preview_w = (ui.available_width() - button_col_w - 12.0).max(300.0);
                    ui.allocate_ui_with_layout(
                        vec2(preview_w, 100.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(preview_w);
                            widgets::card_with(ui, false, 12, 8, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        widgets::section_title(ui, "OLED 实时预览");
                                        widgets::muted(ui, "128×32 单色输出");
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let phosphor = [
                                                ACCENT_MINT,
                                                ACCENT_BLUE,
                                                Color32::from_rgb(0xE8, 0xEE, 0xF8),
                                            ][self.phosphor_idx.min(2)];
                                            ui.allocate_ui_with_layout(
                                                vec2(340.0, 86.0),
                                                egui::Layout::top_down(egui::Align::Min),
                                                |ui| {
                                                    ui.set_width(340.0);
                                                    widgets::oled_preview(
                                                        ui,
                                                        &self.preview_frame,
                                                        phosphor,
                                                        true,
                                                        86.0,
                                                    );
                                                },
                                            );
                                        },
                                    );
                                });
                            });
                        },
                    );
                    ui.allocate_ui_with_layout(
                        vec2(button_col_w, 100.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(button_col_w);
                            ui.spacing_mut().item_spacing.y = 6.0;
                            if widgets::button_with(
                                ui,
                                "应用裁剪",
                                BtnKind::Primary,
                                true,
                                Some(button_col_w),
                                34.0,
                            )
                            .clicked()
                            {
                                apply = true;
                            }
                            if widgets::button_with(
                                ui,
                                "清除裁剪（用原图）",
                                BtnKind::Normal,
                                true,
                                Some(button_col_w),
                                28.0,
                            )
                            .clicked()
                            {
                                clear = true;
                            }
                            if widgets::button_with(
                                ui,
                                "取消",
                                BtnKind::Normal,
                                true,
                                Some(button_col_w),
                                28.0,
                            )
                            .clicked()
                            {
                                cancel = true;
                            }
                        },
                    );
                });

                if apply {
                    let b = self.int_box();
                    if b == (0, 0, self.img_w as i32, self.img_h as i32) {
                        outcome = Some(CropOutcome::Apply {
                            result: None,
                            cleared: true,
                        });
                    } else {
                        outcome = Some(CropOutcome::Apply {
                            result: Some(b),
                            cleared: false,
                        });
                    }
                }
                if clear {
                    outcome = Some(CropOutcome::Apply {
                        result: None,
                        cleared: true,
                    });
                }
                if cancel {
                    outcome = Some(CropOutcome::Cancel);
                }
            });
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog() -> CropDialog {
        let rgba = RgbaImage::from_pixel(160, 96, image::Rgba([0, 80, 160, 255]));
        let src = SourceImage {
            rgba,
            width: 160,
            height: 96,
            is_animated: false,
            frame_count: 1,
        };
        CropDialog::new(src, None, ConvertOptions::default(), 0)
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn new_dialog_starts_with_centered_max_4to1_box() {
        let d = dialog();
        assert_eq!(d.int_box(), (0, 28, 160, 68));
        assert_eq!(d.spin, [0, 28, 160, 40]);
        assert!(d.lock_ratio);
        assert_eq!(d.preview_frame.len(), 512);
    }

    #[test]
    fn spin_lock_ratio_keeps_4to1_and_clamps_to_image() {
        let mut d = dialog();
        d.spin = [10, 10, 100, 25];
        d.apply_spin_change(2);
        assert_eq!(d.int_box(), (10, 10, 110, 35));
        assert!(close(
            (d.box_f[2] - d.box_f[0]) / (d.box_f[3] - d.box_f[1]),
            4.0
        ));

        d.spin = [20, 20, 200, 20];
        d.apply_spin_change(3);
        assert!(d.box_f[2] <= 160.0 && d.box_f[3] <= 96.0);
        assert!(close(
            (d.box_f[2] - d.box_f[0]) / (d.box_f[3] - d.box_f[1]),
            4.0
        ));
    }

    #[test]
    fn presets_center_max_and_reset_full_follow_the_original_actions() {
        let mut d = dialog();
        d.box_f = [8.0, 8.0, 88.0, 28.0];
        d.after_box_changed();
        d.center_box();
        assert_eq!(d.int_box(), (40, 38, 120, 58));

        d.set_max_4to1();
        assert_eq!(d.int_box(), (0, 28, 160, 68));
        assert!(d.lock_ratio);

        d.reset_full();
        assert_eq!(d.int_box(), (0, 0, 160, 96));
        assert!(!d.lock_ratio);
    }

    #[test]
    fn move_drag_translates_but_never_leaves_the_image() {
        let mut d = dialog();
        d.box_f = [16.0, 20.0, 96.0, 40.0];
        d.after_box_changed();
        d.drag_start_img = (2.0, 2.0);
        d.drag_start_box = d.box_f;
        d.update_drag(DragMode::Move, 500.0, -500.0);
        assert_eq!(d.box_f, [80.0, 0.0, 160.0, 20.0]);
        d.drag_start_box = d.box_f;
        d.drag_start_img = (2.0, 2.0);
        d.update_drag(DragMode::Move, -500.0, 500.0);
        assert_eq!(d.box_f, [0.0, 76.0, 80.0, 96.0]);
    }

    #[test]
    fn locked_corner_and_edge_drags_preserve_4to1_and_bounds() {
        let mut d = dialog();
        let start = d.box_f;
        d.drag_start_box = start;
        d.update_drag(DragMode::Br, 120.0, 70.0);
        let w = d.box_f[2] - d.box_f[0];
        let h = d.box_f[3] - d.box_f[1];
        assert!(close(w / h, 4.0));
        assert!(d.box_f[2] <= 160.0 && d.box_f[3] <= 96.0);

        d.drag_start_box = d.box_f;
        d.update_drag(DragMode::L, 2.0, 50.0);
        let w = d.box_f[2] - d.box_f[0];
        let h = d.box_f[3] - d.box_f[1];
        assert!(close(w / h, 4.0));
        assert!(d.box_f[0] >= 0.0 && d.box_f[1] >= 0.0);
    }

    #[test]
    fn unlocked_drag_can_crop_freely() {
        let mut d = dialog();
        d.lock_ratio = false;
        d.box_f = [10.0, 10.0, 90.0, 30.0];
        d.after_box_changed();
        d.drag_start_box = d.box_f;
        d.update_drag(DragMode::R, 120.0, 10.0);
        assert_eq!(d.int_box(), (10, 10, 120, 30));
        d.drag_start_box = d.box_f;
        d.update_drag(DragMode::B, 120.0, 70.0);
        assert_eq!(d.int_box(), (10, 10, 120, 70));
    }
}
