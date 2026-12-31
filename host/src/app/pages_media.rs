//! OLED media page and diagnostics/config page.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, TextStyle, Ui,
};

use super::StudioApp;
use crate::core::media::FitMode;
use crate::service::MediaAssetInfo;
use crate::theme::*;
use crate::widgets::{self, BtnKind};

impl StudioApp {
    // ================================================================ media page

    pub(crate) fn media_page(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let avail_w = ui.available_width();
        let avail_h = ui.available_height();
        let left_w = ((avail_w - 12.0) * 0.6).floor();
        let right_w = (avail_w - 12.0 - left_w).max(300.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.allocate_ui_with_layout(
                vec2(left_w, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    self.media_left(ui, avail_h);
                },
            );
            ui.allocate_ui_with_layout(
                vec2(right_w, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    self.media_right(ui, right_w, avail_h);
                },
            );
        });
    }

    fn media_left(&mut self, ui: &mut Ui, _avail_h: f32) {
        self.media_preview_card(ui);
        ui.add_space(12.0);
        self.media_converter_card(ui);
    }

    fn media_zone_text(&self) -> String {
        let Some(path) = &self.media_source_path else {
            return "拖拽 PNG / JPG / BMP / GIF 到此处，或点击右侧按钮选择".to_string();
        };
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut size_txt = String::new();
        let mut hint = String::new();
        if let Some((sw, sh)) = self.media_src_size {
            size_txt = format!(" ({sw}×{sh})");
            if self.media_crop_box.is_none() && ((sw as f32 / sh.max(1) as f32) - 4.0).abs() > 0.2 {
                hint = " · 非 4:1 建议裁剪".to_string();
            }
        }
        if let Some((x0, y0, x1, y1)) = self.media_crop_box {
            format!("已加载：{name}{size_txt} · 裁剪 {}×{}", x1 - x0, y1 - y0)
        } else {
            format!("已加载：{name}{size_txt}{hint}")
        }
    }

    fn media_preview_card(&mut self, ui: &mut Ui) {
        let frame = self.current_media_frame();
        let frame_count = self
            .media_asset
            .as_ref()
            .map(|a| a.frame_count)
            .unwrap_or(0);
        let cur_idx = self.media_preview_idx.min(frame_count.saturating_sub(1));
        let mut toggle_play = false;
        let mut scrub_to: Option<usize> = None;
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::section_title(ui, "128×32 OLED LIVE PREVIEW");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut grid = self.media_show_grid;
                    if widgets::checkbox(ui, &mut grid, "点阵网格") {
                        self.media_show_grid = grid;
                    }
                    const NAMES: [&str; 3] = ["薄荷绿", "冰蓝", "纯白"];
                    let cur = self.media_phosphor.min(2);
                    egui::ComboBox::from_id_salt("media_phosphor")
                        .selected_text(NAMES[cur])
                        .width(82.0)
                        .show_ui(ui, |ui| {
                            for k in 0..3 {
                                ui.selectable_value(&mut self.media_phosphor, k, NAMES[k]);
                            }
                        });
                });
            });
            let phosphor = [
                ACCENT_MINT,
                ACCENT_BLUE,
                Color32::from_rgb(0xE8, 0xEE, 0xF8),
            ][self.media_phosphor.min(2)];
            widgets::oled_preview(ui, &frame, phosphor, self.media_show_grid, 148.0);
            ui.horizontal(|ui| {
                let txt = if self.media_preview_playing {
                    "暂停预览"
                } else {
                    "继续预览"
                };
                if widgets::button_with(ui, txt, BtnKind::Normal, true, Some(84.0), 26.0).clicked()
                {
                    toggle_play = true;
                }
                let max_idx = frame_count.saturating_sub(1) as u32;
                let label = format!(
                    "{} / {}",
                    if frame_count == 0 { 0 } else { cur_idx + 1 },
                    frame_count
                );
                let lw = 52.0;
                let sw = (ui.available_width() - lw - 8.0).max(60.0);
                let mut v = cur_idx as u32;
                let resp = ui.add_sized(
                    vec2(sw, 18.0),
                    egui::Slider::new(&mut v, 0..=max_idx).show_value(false),
                );
                if resp.changed() {
                    scrub_to = Some(v as usize);
                }
                widgets::mono_label(ui, &label, 12.0, TEXT_PRIMARY);
            });
            ui.add(
                egui::Label::new(
                    RichText::new(&self.media_stats)
                        .size(10.5)
                        .color(TEXT_MUTED),
                )
                .truncate(),
            );
        });
        if toggle_play {
            self.toggle_preview_playing();
        }
        if let Some(idx) = scrub_to {
            self.media_preview_idx = idx.min(frame_count.saturating_sub(1));
        }
    }

    fn media_converter_card(&mut self, ui: &mut Ui) {
        let zone_text = self.media_zone_text();
        let crop_enabled = self.media_source_path.is_some();
        let crop_label = if self.media_crop_box.is_some() {
            "已裁剪…"
        } else {
            "裁剪…"
        };
        let prog_text = self.media_progress_text.clone();
        let progress_frac = self.media_progress_frac;
        let upload_enabled = !self.media_busy;
        let mut pick_file = false;
        let mut open_crop = false;
        let mut load_demo = false;
        let mut do_reencode = false;
        let mut do_upload = false;

        widgets::card(ui, |ui| {
            // ---------------- drop zone (dashed border, matching DropZoneCard)
            let avail_w = ui.available_width();
            let drop_rect = Rect::from_min_size(ui.cursor().min, vec2(avail_w, 64.0));
            ui.painter()
                .rect_filled(drop_rect, CornerRadius::same(10), BG_INPUT);
            ui.allocate_ui_with_layout(
                vec2(avail_w, 64.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add_space(14.0);
                    let controls_w = 290.0;
                    let label_w = (ui.available_width() - controls_w).max(80.0);
                    ui.add_sized(
                        vec2(label_w, 24.0),
                        egui::Label::new(
                            RichText::new(&zone_text).size(12.0).color(TEXT_SECONDARY),
                        )
                        .truncate(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add_space(10.0);
                        if widgets::button(ui, "内置 DEMO", BtnKind::Normal, true).clicked() {
                            load_demo = true;
                        }
                        let crop_kind = if self.media_crop_box.is_some() {
                            BtnKind::ToggleActive
                        } else {
                            BtnKind::Normal
                        };
                        if widgets::button(ui, crop_label, crop_kind, crop_enabled).clicked() {
                            open_crop = true;
                        }
                        if widgets::button(ui, "选择文件…", BtnKind::Normal, true).clicked() {
                            pick_file = true;
                        }
                    });
                },
            );
            let hover_drop = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
            let border = if hover_drop {
                ACCENT_MINT
            } else {
                BORDER_STRONG
            };
            let r = drop_rect;
            widgets::draw_dashed(
                ui.painter(),
                r.left_top(),
                r.right_top(),
                border,
                1.0,
                6.0,
                3.0,
            );
            widgets::draw_dashed(
                ui.painter(),
                r.left_bottom(),
                r.right_bottom(),
                border,
                1.0,
                6.0,
                3.0,
            );
            widgets::draw_dashed(
                ui.painter(),
                r.left_top(),
                r.left_bottom(),
                border,
                1.0,
                6.0,
                3.0,
            );
            widgets::draw_dashed(
                ui.painter(),
                r.right_top(),
                r.right_bottom(),
                border,
                1.0,
                6.0,
                3.0,
            );

            // ---------------- form grid
            egui::Grid::new("o1c_media_form")
                .num_columns(4)
                .spacing(vec2(12.0, 8.0))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(
                        RichText::new("标签 (8 ASCII)")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    ));
                    let r = ui.add_sized(
                        vec2(170.0, 24.0),
                        egui::TextEdit::singleline(&mut self.media_label)
                            .char_limit(8)
                            .font(TextStyle::Monospace),
                    );
                    if r.changed() {
                        do_reencode = true;
                    }
                    ui.add(egui::Label::new(
                        RichText::new("资源 ID (1~32)")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    ));
                    let r = ui.add_sized(
                        vec2(90.0, 24.0),
                        egui::DragValue::new(&mut self.media_id).range(1..=32),
                    );
                    let _ = r;
                    ui.end_row();

                    ui.add(egui::Label::new(
                        RichText::new("缩放模式").size(12.0).color(TEXT_SECONDARY),
                    ));
                    let before_fit = self.media_fit;
                    let fit_label = match self.media_fit {
                        FitMode::Cover => "裁剪填满 (Cover)",
                        FitMode::Contain => "完整居中 (Contain)",
                    };
                    egui::ComboBox::from_id_salt("media_fit_mode")
                        .selected_text(fit_label)
                        .width(170.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.media_fit,
                                FitMode::Cover,
                                "裁剪填满 (Cover)",
                            );
                            ui.selectable_value(
                                &mut self.media_fit,
                                FitMode::Contain,
                                "完整居中 (Contain)",
                            );
                        });
                    if self.media_fit != before_fit {
                        do_reencode = true;
                    }
                    ui.add(egui::Label::new(
                        RichText::new("循环 (0=无限)")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    ));
                    let r = ui.add_sized(
                        vec2(90.0, 24.0),
                        egui::DragValue::new(&mut self.media_loop).range(0..=255),
                    );
                    let _ = r;
                    ui.end_row();

                    ui.add(egui::Label::new(
                        RichText::new("阈值 (0~255)")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    ));
                    let mut th = self.media_threshold as i32;
                    let r = ui.add_sized(
                        vec2(170.0, 18.0),
                        egui::Slider::new(&mut th, 10..=245).show_value(false),
                    );
                    if r.changed() {
                        self.media_threshold = th.clamp(10, 245) as u8;
                        do_reencode = true;
                    }
                    ui.add(egui::Label::new(
                        RichText::new("播放倍速").size(12.0).color(TEXT_SECONDARY),
                    ));
                    let r = ui.add_sized(
                        vec2(90.0, 24.0),
                        egui::DragValue::new(&mut self.media_speed)
                            .range(0.25..=4.0)
                            .speed(0.25)
                            .fixed_decimals(2)
                            .suffix("×"),
                    );
                    if r.changed() {
                        do_reencode = true;
                    }
                    ui.end_row();
                });

            ui.horizontal(|ui| {
                if widgets::checkbox(ui, &mut self.media_dither, "Floyd-Steinberg 抖动") {
                    do_reencode = true;
                }
                if widgets::checkbox(ui, &mut self.media_invert, "黑白反色") {
                    do_reencode = true;
                }
                widgets::checkbox(ui, &mut self.media_autoplay, "上传后立即播放");
            });

            widgets::progress_bar(ui, progress_frac, ACCENT_MINT, 16.0, Some(&prog_text));
            if widgets::button_with(
                ui,
                "上传到设备 Flash",
                BtnKind::Primary,
                upload_enabled,
                Some(ui.available_width()),
                36.0,
            )
            .clicked()
            {
                do_upload = true;
            }
            let rem = ui.available_height().max(0.0);
            if rem > 0.0 {
                ui.add_space(rem);
            }
        });

        if pick_file {
            self.pick_media_file();
        }
        if open_crop {
            self.open_crop_dialog();
        }
        if load_demo {
            self.load_demo_preview();
        }
        if do_reencode {
            self.reencode_media();
        }
        if do_upload {
            self.upload_media();
        }
    }

    fn media_right(&mut self, ui: &mut Ui, width: f32, _avail_h: f32) {
        let mut summary = "未查询".to_string();
        let mut detail = "连接设备后自动读取片内目录".to_string();
        let mut total_pages = 45u32;
        let mut flash_assets: Vec<(u8, u32, u32)> = Vec::new();
        let mut selected_id = 0u8;
        if let Some(cat) = &self.media_catalog {
            total_pages = cat.total_pages.max(1);
            let used = total_pages.saturating_sub(cat.free_pages);
            summary = format!("{used} / {total_pages} 页已用");
            let state = match cat.player_state {
                0 => "空闲",
                1 => "播放中",
                2 => "保持末帧",
                3 => "错误",
                _ => "未知",
            };
            detail = format!(
                "空闲 {} 页 · 最大连续 {} 页 · 选中 ID={} · {}",
                cat.free_pages,
                cat.max_contig,
                cat.selected_id,
                if cat.autoplay { state } else { "已停止" }
            );
            selected_id = cat.selected_id;
            flash_assets = cat
                .assets
                .iter()
                .map(|a| (a.id, a.start_page, a.page_count))
                .collect();
        }

        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::section_title(ui, "FLASH STORAGE (180 KB / 45 PAGES)");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    widgets::mono_label(ui, &summary, 12.0, TEXT_PRIMARY);
                });
            });
            widgets::flash_bar(ui, total_pages, &flash_assets, selected_id);
            widgets::muted(ui, &detail);
        });
        ui.add_space(12.0);
        let remaining = ui.available_height().max(160.0);
        ui.allocate_ui_with_layout(
            vec2(width, remaining),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                self.asset_library_card(ui);
            },
        );
    }

    fn asset_library_card(&mut self, ui: &mut Ui) {
        let mut refresh = false;
        let mut play = false;
        let mut stop = false;
        let mut delete = false;
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::section_title(ui, "DEVICE ASSET LIBRARY");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::button(ui, "刷新目录", BtnKind::Normal, true).clicked() {
                        refresh = true;
                    }
                });
            });
            let table_h = (ui.available_height() - 38.0).max(100.0);
            self.asset_table(ui, table_h);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let w = ((ui.available_width() - 16.0) / 3.0).max(70.0);
                if widgets::button_with(ui, "播放选中", BtnKind::Primary, true, Some(w), 28.0)
                    .clicked()
                {
                    play = true;
                }
                if widgets::button_with(ui, "停止 (回退 O1C)", BtnKind::Normal, true, Some(w), 28.0)
                    .clicked()
                {
                    stop = true;
                }
                if widgets::button_with(ui, "删除选中", BtnKind::Danger, true, Some(w), 28.0)
                    .clicked()
                {
                    delete = true;
                }
            });
            let rem = ui.available_height().max(0.0);
            if rem > 0.0 {
                ui.add_space(rem);
            }
        });
        if refresh {
            self.refresh_media_catalog();
        }
        if play {
            self.play_selected_asset();
        }
        if stop {
            self.stop_media();
        }
        if delete {
            self.delete_selected_asset();
        }
    }

    fn asset_table(&mut self, ui: &mut Ui, table_h: f32) {
        let catalog = self.media_catalog.clone();
        let rows: Vec<MediaAssetInfo> = catalog
            .as_ref()
            .map(|c| c.assets.clone())
            .unwrap_or_default();
        let autoplay = catalog.as_ref().map(|c| c.autoplay).unwrap_or(false);
        let catalog_sel = catalog.as_ref().map(|c| c.selected_id).unwrap_or(0);
        let mut clicked: Option<u8> = None;

        egui::Frame::new()
            .fill(BG_INPUT)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(8)
            .inner_margin(egui::Margin::same(1))
            .show(ui, |ui| {
                ui.set_min_height(table_h - 2.0);
                ui.set_width(table_h.max(0.0).mul_add(0.0, ui.available_width()));
                let full_w = ui.available_width();
                let id_w = 36.0;
                let type_w = 50.0;
                let frame_w = 44.0;
                let page_w = 44.0;
                let size_w = 68.0;
                let label_w = (full_w - id_w - type_w - frame_w - page_w - size_w - 12.0).max(60.0);
                let widths = [id_w, label_w, type_w, frame_w, page_w, size_w];
                let header_h = 26.0;
                let (hrect, _) = ui.allocate_exact_size(vec2(full_w, header_h), Sense::hover());
                let p = ui.painter();
                p.rect_filled(
                    hrect,
                    CornerRadius {
                        nw: 7,
                        ne: 7,
                        sw: 0,
                        se: 0,
                    },
                    BG_PANEL,
                );
                p.hline(
                    hrect.x_range(),
                    hrect.bottom() - 0.5,
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                );
                let headers = ["ID", "标签", "类型", "帧数", "页数", "大小"];
                let mut x = hrect.left();
                for (k, txt) in headers.iter().enumerate() {
                    let cell = Rect::from_min_size(pos2(x, hrect.top()), vec2(widths[k], header_h));
                    p.text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        *txt,
                        prop(11.0),
                        TEXT_SECONDARY,
                    );
                    x += widths[k];
                }

                let body_h = (table_h - header_h - 2.0).max(50.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height(body_h)
                    .stick_to_bottom(false)
                    .show(ui, |ui| {
                        let rw = ui.available_width();
                        for a in &rows {
                            let row_h = 28.0;
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(rw, row_h), Sense::click());
                            let selected = Some(a.id) == self.selected_asset_id;
                            if selected {
                                ui.painter().rect_filled(
                                    rect,
                                    0,
                                    Color32::from_rgb(0x1E, 0x2E, 0x47),
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    0,
                                    Color32::from_rgb(0x14, 0x1C, 0x2B),
                                );
                            }
                            ui.painter().hline(
                                rect.x_range(),
                                rect.bottom() - 0.5,
                                Stroke::new(1.0_f32, Color32::from_rgb(0x18, 0x20, 0x31)),
                            );
                            let label_txt = if a.id == catalog_sel && autoplay {
                                format!("{} ★", a.label)
                            } else {
                                a.label.clone()
                            };
                            let vals = [
                                a.id.to_string(),
                                label_txt,
                                if a.asset_type == 2 {
                                    "GIF".to_string()
                                } else {
                                    "图片".to_string()
                                },
                                a.frame_count.to_string(),
                                a.page_count.to_string(),
                                format!("{} B", a.asset_bytes),
                            ];
                            let mut x = rect.left();
                            for (k, txt) in vals.iter().enumerate() {
                                let cell = Rect::from_min_size(
                                    pos2(x, rect.top()),
                                    vec2(widths[k], row_h),
                                );
                                let align = if k == 1 {
                                    Align2::LEFT_CENTER
                                } else {
                                    Align2::CENTER_CENTER
                                };
                                let tx = if k == 1 {
                                    pos2(cell.left() + 8.0, cell.center().y)
                                } else {
                                    cell.center()
                                };
                                ui.painter().text(tx, align, txt, prop(12.0), TEXT_PRIMARY);
                                x += widths[k];
                            }
                            if resp.clicked() {
                                clicked = Some(a.id);
                            }
                        }
                        if rows.is_empty() {
                            // Leave the calculated remainder empty, like the original QTableWidget.
                        }
                        let rem = ui.available_height().max(0.0);
                        if rem > 0.0 {
                            ui.add_space(rem);
                        }
                    });
            });
        if let Some(id) = clicked {
            self.selected_asset_id = Some(id);
        }
    }

    // ================================================================ diagnostics page

    pub(crate) fn diag_page(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let top_h = 112.0;
        let mut exp = false;
        let mut imp = false;
        let avail_w = ui.available_width();
        let info_w = ((avail_w - 12.0) * 0.75).floor();
        let prof_w = (avail_w - 12.0 - info_w).max(230.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.allocate_ui_with_layout(vec2(info_w, top_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(info_w);
                widgets::card(ui, |ui| {
                    widgets::section_title(ui, "DEVICE & PROTOCOL INFO");
                    let info = "VID / PID:  0x0483 / 0x0381\nUsage Page / Usage:  0xFF00 / 0x0001\nVendor IN / OUT:  64 B / 64 B  ·  MD 协议: v1 (48 B 载荷, CRC-16/CCITT-FALSE)\nFlash 分区:  0x08010000 A/B 目录 (2×4 KB) · 0x08012000 数据区 (45×4 KB = 180 KB)";
                    ui.add(
                        egui::Label::new(RichText::new(info).font(mono(12.0)).color(TEXT_SECONDARY)).wrap(),
                    );
                });
            });
            ui.allocate_ui_with_layout(vec2(prof_w, top_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(prof_w);
                widgets::card(ui, |ui| {
                    widgets::section_title(ui, "PROFILE BACKUP (JSON)");
                    if widgets::button_full(ui, "导出当前参数到 JSON…", BtnKind::Normal, true).clicked() {
                        exp = true;
                    }
                    ui.add_space(2.0);
                    if widgets::button_full(ui, "从 JSON 导入参数…", BtnKind::Normal, true).clicked() {
                        imp = true;
                    }
                });
            });
        });
        if exp {
            self.export_profile();
        }
        if imp {
            self.import_profile();
        }
        ui.add_space(12.0);

        let mut pick_fw = false;
        let mut ask_fw = false;
        let fw_info_color = if self.fw_info_error {
            ACCENT_CORAL
        } else if self.parsed_fw.is_some() {
            ACCENT_MINT
        } else {
            TEXT_SECONDARY
        };
        let fw_info = self.fw_info.clone();
        let fw_prog_text = self.fw_progress_text.clone();
        let fw_prog_frac = self.fw_progress_frac;
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::section_title(ui, "FIRMWARE UPDATE (USB OTA · INTEL .HEX)");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if widgets::button(
                        ui,
                        "通过 USB 下发并升级",
                        BtnKind::Primary,
                        self.fw_button_enabled(),
                    )
                    .clicked()
                    {
                        ask_fw = true;
                    }
                    if widgets::button(ui, "选择 .hex 固件…", BtnKind::Normal, true).clicked()
                    {
                        pick_fw = true;
                    }
                });
            });
            ui.add(egui::Label::new(RichText::new(fw_info).size(12.0).color(fw_info_color)).wrap());
            widgets::progress_bar(ui, fw_prog_frac, ACCENT_MINT, 16.0, Some(&fw_prog_text));
        });
        if pick_fw {
            self.pick_fw_hex();
        }
        if ask_fw {
            self.ask_fw_update();
        }
        ui.add_space(12.0);

        let mut run_test = false;
        let mut clear_log = false;
        let log_empty = self.diag_log.is_empty();
        let log_text = self.diag_log.clone();
        let test_running = self.self_test_running;
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::section_title(ui, "USB 64B & MD SELF-TEST");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if widgets::button(ui, "清空日志", BtnKind::Normal, true).clicked() {
                        clear_log = true;
                    }
                    if widgets::button(ui, "运行实机协议自检", BtnKind::Primary, !test_running)
                        .clicked()
                    {
                        run_test = true;
                    }
                });
            });
            let log_h = ui.available_height().max(100.0);
            egui::Frame::new()
                .fill(BG_INPUT)
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .corner_radius(8)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_height((log_h - 16.0).max(60.0));
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height((log_h - 16.0).max(60.0))
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            let text = if log_empty {
                                "点击「运行实机协议自检」验证 64 B OUT、MD PING、ECHO 突发与坏 CRC 拦截…"
                            } else {
                                &log_text
                            };
                            let color = if log_empty { TEXT_MUTED } else { Color32::from_rgb(0xB9, 0xC7, 0xDF) };
                            ui.add(egui::Label::new(RichText::new(text).font(mono(11.0)).color(color)).wrap());
                            let rem = ui.available_height().max(0.0);
                            if rem > 0.0 {
                                ui.add_space(rem);
                            }
                        });
                });
        });
        if run_test {
            self.run_self_test();
        }
        if clear_log {
            self.diag_log.clear();
        }
    }
}
