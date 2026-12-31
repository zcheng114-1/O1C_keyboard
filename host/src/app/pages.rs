//! Shell, overview, trigger/RT, keymap and calibration pages.

use std::time::Instant;

use eframe::egui::{
    self, vec2, Align2, Color32, CornerRadius, RichText, Sense, Stroke, StrokeKind, TextStyle, Ui,
};

use super::{
    KeyRecordTarget, ParamKind, StudioApp, TAB_CAL, TAB_DIAG, TAB_KEYMAP, TAB_MEDIA, TAB_NAMES,
    TAB_OVERVIEW, TAB_TRIGGER,
};
use crate::core::protocol::{self as proto, EncKnobAction, UI_TO_FW_SLOT};
use crate::theme::*;
use crate::widgets::{self, BtnKind};

fn r2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn small_badge(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(BG_INPUT)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.add(egui::Label::new(
                RichText::new(text).font(mono(11.0)).color(color),
            ));
        });
}

fn metric_row(ui: &mut Ui, title: &str, value: &str, value_color: Color32, pad_y: i8) {
    egui::Frame::new()
        .fill(BG_INPUT)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(10, pad_y))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(
                    RichText::new(title).size(12.0).color(TEXT_SECONDARY),
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(
                        RichText::new(value).font(mono(12.0)).color(value_color),
                    ));
                });
            });
        });
}

fn pill_frame(ui: &mut Ui, text: &str, fg: Color32, bg: Color32, border: Color32) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).size(11.0).color(fg)));
        });
}

impl StudioApp {
    // ------------------------------------------------------------ header / footer

    pub(crate) fn header_ui(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        ui.painter().hline(
            r.x_range(),
            r.bottom() - 0.5,
            Stroke::new(1.0_f32, BORDER_SUBTLE),
        );
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            widgets::logo_badge(ui);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(
                    RichText::new("O1C Studio")
                        .size(14.0)
                        .color(Color32::from_rgb(0xF0, 0xF5, 0xFC)),
                ));
                ui.add(egui::Label::new(
                    RichText::new("MAGNETIC KEYPAD CONSOLE")
                        .size(9.0)
                        .color(TEXT_MUTED),
                ));
            });
            ui.add_space(12.0);

            let mut switch_to: Option<usize> = None;
            for (i, name) in TAB_NAMES.iter().enumerate() {
                if widgets::nav_bar_button(ui, name, self.tab == i).clicked() {
                    switch_to = Some(i);
                }
            }

            // Right aligned controls: dirty dot, status pill, save button.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let enabled = self.save_enabled();
                if widgets::button_with(
                    ui,
                    "保存到 Flash",
                    BtnKind::Primary,
                    enabled,
                    Some(104.0),
                    28.0,
                )
                .clicked()
                {
                    self.save_all_flash();
                }
                widgets::status_pill(ui, self.pill_connected, &self.pill_text);
                if self.dirty {
                    ui.add(egui::Label::new(
                        RichText::new("● 未保存").size(11.0).color(ACCENT_AMBER),
                    ));
                }
            });

            if let Some(idx) = switch_to {
                self.set_tab(idx);
            }
        });
    }

    pub(crate) fn footer_ui(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        ui.painter().hline(
            r.x_range(),
            r.top() + 0.5,
            Stroke::new(1.0_f32, BORDER_SUBTLE),
        );
        ui.horizontal_centered(|ui| {
            ui.add(egui::Label::new(
                RichText::new(&self.status_text)
                    .size(10.5)
                    .color(TEXT_MUTED),
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(
                    RichText::new("v6 · 64B OUT · MD v1")
                        .size(10.5)
                        .color(TEXT_MUTED),
                ));
                ui.add_space(12.0);
                let rate_text = format!(
                    "{} pkt/s · {:.1} KB/s",
                    self.last_stats.pps.round() as i64,
                    self.last_stats.bps / 1024.0
                );
                ui.add(egui::Label::new(
                    RichText::new(rate_text)
                        .font(mono(11.0))
                        .color(TEXT_SECONDARY),
                ));
                ui.add_space(12.0);
                let flash_text = if let Some(cat) = &self.media_catalog {
                    let used = cat.total_pages.saturating_sub(cat.free_pages);
                    format!("媒体 Flash: {used}/{} 页", cat.total_pages)
                } else {
                    "媒体 Flash: -- / 45 页".to_string()
                };
                ui.add(egui::Label::new(
                    RichText::new(flash_text).size(10.5).color(TEXT_MUTED),
                ));
            });
        });
    }

    // ------------------------------------------------------------ page dispatcher

    pub(crate) fn page_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        match self.tab {
            TAB_OVERVIEW => self.overview_page(ui),
            TAB_TRIGGER => self.trigger_page(ui),
            TAB_KEYMAP => self.keymap_page(ui),
            TAB_CAL => self.cal_page(ui),
            TAB_MEDIA => self.media_page(ui),
            TAB_DIAG => self.diag_page(ui),
            _ => {}
        }
        let _ = (TAB_DIAG, TAB_CAL, TAB_MEDIA, TAB_KEYMAP, TAB_TRIGGER);
    }

    // ------------------------------------------------------------ overview page

    fn overview_page(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let total_h = ui.available_height();
        let ratio = if total_h < 600.0 { 0.58 } else { 0.60 };
        let top_h = ((total_h - 12.0) * ratio).floor().max(290.0);
        let bottom_h = (total_h - 12.0 - top_h).max(170.0);
        self.overview_top(ui, top_h);
        ui.add_space(12.0);
        self.overview_bottom(ui, bottom_h);
    }

    fn overview_top(&mut self, ui: &mut Ui, top_h: f32) {
        let avail_w = ui.available_width();
        let left_w = (avail_w - 250.0 - 12.0).max(480.0);
        let (travels, presses, releases, downs, rt_on, cal_mask) = self.live_values();
        let rt_mms: [f32; 4] = std::array::from_fn(|i| self.channels[i].rt_mm);
        let labels: [String; 4] = std::array::from_fn(|i| self.channels[i].label.clone());
        let metrics = self.overview_metrics();
        let mut rate_click: Option<u32> = None;
        let mut rt_click: Option<bool> = None;
        let mut go_media = false;

        let compact = top_h < 350.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.allocate_ui_with_layout(
                vec2(left_w, top_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    widgets::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            widgets::section_title(ui, "REAL-TIME HALL TRAVEL");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    widgets::muted(ui, "— 触发线   ┄ 释放线   珊瑚色 = 已触发");
                                },
                            );
                        });
                        let ah = ui.available_height().max(120.0);
                        let gap = 10.0;
                        let tw = ((ui.available_width() - gap * 3.0) / 4.0).floor().max(80.0);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for i in 0..4 {
                                ui.allocate_ui_with_layout(
                                    vec2(tw, ah),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(tw);
                                        let fw = UI_TO_FW_SLOT[i];
                                        widgets::travel_tower(
                                            ui,
                                            i,
                                            travels[i],
                                            presses[i],
                                            releases[i],
                                            rt_on,
                                            rt_mms[i],
                                            downs[i],
                                            (cal_mask & (1u8 << fw)) != 0,
                                            &labels[i],
                                        );
                                    },
                                );
                            }
                        });
                    });
                },
            );

            ui.allocate_ui_with_layout(
                vec2(250.0, top_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(250.0);
                    widgets::card(ui, |ui| {
                        if compact {
                            ui.spacing_mut().item_spacing.y = 4.0;
                        }
                        let row_pad = if compact { 4 } else { 7 };
                        widgets::section_title(ui, "LIVE TELEMETRY");
                        metric_row(
                            ui,
                            "USB 上报率",
                            &metrics[0],
                            if metrics[0] == "—" {
                                TEXT_SECONDARY
                            } else {
                                TEXT_PRIMARY
                            },
                            row_pad,
                        );
                        metric_row(
                            ui,
                            "Rapid Trigger",
                            &metrics[1],
                            if metrics[1] == "开启" {
                                ACCENT_MINT
                            } else {
                                TEXT_SECONDARY
                            },
                            row_pad,
                        );
                        metric_row(ui, "已校准通道", &metrics[2], TEXT_PRIMARY, row_pad);
                        metric_row(ui, "当前触发键位", &metrics[3], TEXT_PRIMARY, row_pad);

                        if !compact {
                            let pad = (ui.available_height() - 155.0).max(8.0);
                            ui.add_space(pad.min(ui.available_height().max(0.0)));
                        }
                        widgets::muted(ui, "USB 回报率切换");
                        let bw = ((ui.available_width() - 6.0) / 2.0).floor();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if widgets::toggle_button(
                                ui,
                                "1000 Hz",
                                self.rate_hz < 8000,
                                true,
                                Some(bw),
                            )
                            .clicked()
                            {
                                rate_click = Some(1000);
                            }
                            if widgets::toggle_button(
                                ui,
                                "8000 Hz",
                                self.rate_hz >= 8000,
                                true,
                                Some(bw),
                            )
                            .clicked()
                            {
                                rate_click = Some(8000);
                            }
                        });
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if widgets::button_with(
                                ui,
                                "开启 RT",
                                BtnKind::Normal,
                                true,
                                Some(bw),
                                26.0,
                            )
                            .clicked()
                            {
                                rt_click = Some(true);
                            }
                            if widgets::button_with(
                                ui,
                                "关闭 RT",
                                BtnKind::Normal,
                                true,
                                Some(bw),
                                26.0,
                            )
                            .clicked()
                            {
                                rt_click = Some(false);
                            }
                        });
                        if widgets::button_full(ui, "前往 OLED 媒体页 →", BtnKind::Normal, true)
                            .clicked()
                        {
                            go_media = true;
                        }
                    });
                },
            );
        });

        if let Some(hz) = rate_click {
            self.send_report_rate(hz);
        }
        if let Some(on) = rt_click {
            self.send_rt_switch(on);
        }
        if go_media {
            self.set_tab(TAB_MEDIA);
        }
    }

    pub(crate) fn overview_metrics(&self) -> [String; 4] {
        if let Some(p) = &self.last_telemetry {
            let cal_count = (p.cal_valid_mask & 0x0F).count_ones();
            let mut active = Vec::new();
            for i in 0..4 {
                let fw = UI_TO_FW_SLOT[i];
                if p.keys_mask & (1u8 << fw) != 0 {
                    active.push(self.channels[i].label.clone());
                }
            }
            let keys = if active.is_empty() {
                "无".to_string()
            } else {
                active.join(" ")
            };
            [
                format!("{} Hz", p.rate_hz),
                if p.rt_enable != 0 {
                    "开启".to_string()
                } else {
                    "关闭".to_string()
                },
                format!("{cal_count} / 4"),
                keys,
            ]
        } else {
            [
                "—".to_string(),
                "—".to_string(),
                "0 / 4".to_string(),
                "无".to_string(),
            ]
        }
    }

    fn overview_bottom(&mut self, ui: &mut Ui, bottom_h: f32) {
        let avail_w = ui.available_width();
        let hw_w = ((avail_w - 12.0) * 0.4).floor();
        let wave_w = avail_w - 12.0 - hw_w;
        let (travels, _, _, downs, _, _) = self.live_values();
        let labels: [String; 4] = std::array::from_fn(|i| self.channels[i].label.clone());
        let depth: [f32; 4] = std::array::from_fn(|i| (travels[i] / TRAVEL_MAX_MM).clamp(0.0, 1.0));
        let (enc_steps, enc_btn) = match &self.last_telemetry {
            Some(p) => (
                p.enc_net_steps,
                (p.keys_mask & (1 << 5)) != 0 || (p.keys.len() > 5 && p.keys[5] != 0),
            ),
            None => (0, false),
        };
        let enc_flash = self
            .enc_flash_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);
        let frame = self.overview_oled_frame();
        let mut clear_wave = false;
        let mut pause_toggled = self.waveform.paused;

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.allocate_ui_with_layout(
                vec2(hw_w, bottom_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(hw_w);
                    widgets::card(ui, |ui| {
                        widgets::section_title(ui, "HARDWARE STATE & OLED PREVIEW");
                        let kh = (ui.available_height() * 0.49).clamp(90.0, 116.0);
                        widgets::keypad_live(
                            ui, &labels, &downs, &depth, enc_steps, enc_btn, enc_flash, kh,
                        );
                        let oh = ui.available_height().max(56.0);
                        widgets::oled_preview(ui, &frame, ACCENT_MINT, true, oh);
                    });
                },
            );
            ui.allocate_ui_with_layout(
                vec2(wave_w, bottom_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(wave_w);
                    widgets::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            widgets::section_title(ui, "TRAVEL OSCILLOSCOPE (60 FPS)");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if widgets::button_with(
                                        ui,
                                        "清空",
                                        BtnKind::Normal,
                                        true,
                                        Some(60.0),
                                        25.0,
                                    )
                                    .clicked()
                                    {
                                        clear_wave = true;
                                    }
                                    widgets::checkbox(ui, &mut pause_toggled, "暂停");
                                },
                            );
                        });
                        widgets::waveform_plot(ui, &self.waveform);
                    });
                },
            );
        });

        if clear_wave {
            self.waveform.clear();
        }
        if pause_toggled != self.waveform.paused {
            self.waveform.paused = pause_toggled;
        }
    }

    // ------------------------------------------------------------ trigger & RT page

    fn trigger_page(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut rt_change: Option<bool> = None;
        let mut rate_click: Option<u32> = None;
        let mut copy = false;
        let mut pull = false;
        let mut save = false;
        let avail_w = ui.available_width();
        let show_note = avail_w >= 1050.0;
        widgets::card_with(ui, true, 14, 10, |ui| {
            ui.horizontal(|ui| {
                let mut on = self.rt_enabled;
                if widgets::checkbox(ui, &mut on, "全局启用 Rapid Trigger（RT）") {
                    rt_change = Some(on);
                }
                if show_note {
                    widgets::muted(ui, "修改即时下发到 RAM，点击「保存到 Flash」掉电保持");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if widgets::button(ui, "写入并保存 Flash", BtnKind::Primary, !self.flash_saving)
                        .clicked()
                    {
                        save = true;
                    }
                    if widgets::button(ui, "从设备回读", BtnKind::Normal, true).clicked() {
                        pull = true;
                    }
                    if widgets::button(ui, "将 CH1 同步到全部", BtnKind::Normal, true).clicked()
                    {
                        copy = true;
                    }
                    if widgets::toggle_button(ui, "8000 Hz", self.rate_hz >= 8000, true, Some(74.0))
                        .clicked()
                    {
                        rate_click = Some(8000);
                    }
                    if widgets::toggle_button(ui, "1000 Hz", self.rate_hz < 8000, true, Some(74.0))
                        .clicked()
                    {
                        rate_click = Some(1000);
                    }
                    ui.add(egui::Label::new(
                        RichText::new("回报率").size(12.0).color(TEXT_SECONDARY),
                    ));
                });
            });
        });

        if let Some(on) = rt_change {
            self.send_rt_switch(on);
        }
        if let Some(hz) = rate_click {
            self.send_report_rate(hz);
        }
        if copy {
            self.copy_ch1_to_all();
        }
        if pull {
            self.pull_params_from_device();
        }
        if save {
            self.save_all_flash();
        }

        ui.add_space(12.0);
        let remaining = ui.available_height();
        let grid_h = (remaining - 12.0 - 44.0).max(260.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), grid_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                widgets::four_columns(ui, |ui, i| self.trigger_card(ui, i));
            },
        );
        ui.add_space(12.0);
        widgets::card_with(ui, true, 14, 10, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new("💡 推荐音游参数：触发行程 0.40~0.80 mm，释放行程略浅于触发（或开启 RT 设为 0.15~0.25 mm）。  注意：RT 首次触发仍使用固定触发行程，避免静止误触。")
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                )
                .wrap(),
            );
        });
    }

    fn mm_control(&mut self, ui: &mut Ui, i: usize, kind: ParamKind, accent: Color32) {
        let (label, min_v, max_v) = match kind {
            ParamKind::Press => ("触发行程 (Press)", 0.05_f32, 3.5_f32),
            ParamKind::Release => ("释放行程 (Release)", 0.0_f32, 3.5_f32),
            ParamKind::Rt => ("RT 灵敏度", 0.05_f32, 2.0_f32),
        };
        let mut changed = false;
        let compact = ui.available_width() < 230.0;
        let label_size = if compact { 11.0 } else { 12.0 };
        let spin_w = if compact { 80.0 } else { 96.0 };
        let row_gap = if compact { 4.0 } else { 8.0 };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = row_gap;
            ui.add(egui::Label::new(
                RichText::new(label).size(label_size).color(TEXT_SECONDARY),
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut v = match kind {
                    ParamKind::Press => self.channels[i].press_mm,
                    ParamKind::Release => self.channels[i].release_mm,
                    ParamKind::Rt => self.channels[i].rt_mm,
                };
                let resp = ui.add_sized(
                    vec2(spin_w, 25.0),
                    egui::DragValue::new(&mut v)
                        .range(min_v..=max_v)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .suffix(" mm"),
                );
                if resp.changed() {
                    match kind {
                        ParamKind::Press => self.channels[i].press_mm = v,
                        ParamKind::Release => self.channels[i].release_mm = v,
                        ParamKind::Rt => self.channels[i].rt_mm = v,
                    }
                    changed = true;
                }
            });
        });
        if changed {
            self.on_param_edited(i, kind);
        }

        let mut v = match kind {
            ParamKind::Press => self.channels[i].press_mm,
            ParamKind::Release => self.channels[i].release_mm,
            ParamKind::Rt => self.channels[i].rt_mm,
        };
        let sresp = ui
            .scope(|ui| {
                ui.visuals_mut().selection.bg_fill = accent;
                ui.visuals_mut().selection.stroke = Stroke::new(1.0_f32, accent);
                ui.visuals_mut().widgets.hovered.bg_fill = accent;
                ui.visuals_mut().widgets.active.bg_fill = accent;
                ui.add_sized(
                    vec2(ui.available_width(), 18.0),
                    egui::Slider::new(&mut v, min_v..=max_v)
                        .show_value(false)
                        .step_by(0.01),
                )
            })
            .inner;
        if sresp.changed() {
            match kind {
                ParamKind::Press => self.channels[i].press_mm = r2(v),
                ParamKind::Release => self.channels[i].release_mm = r2(v),
                ParamKind::Rt => self.channels[i].rt_mm = r2(v),
            }
            self.on_param_edited(i, kind);
        }
    }

    fn trigger_card(&mut self, ui: &mut Ui, i: usize) {
        let col = CH_COLORS[i];
        let travel = self.travel_mm_for_ui(i);
        let label = self.channels[i].label.clone();
        widgets::card_with(ui, false, 14, 12, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(4.0, 20.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(2), col);
                ui.add(egui::Label::new(
                    RichText::new(format!("CH{}", i + 1))
                        .size(15.0)
                        .color(TEXT_PRIMARY),
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    small_badge(ui, &label, col);
                });
            });

            ui.horizontal(|ui| {
                let pw = (ui.available_width() - 66.0).max(30.0);
                ui.allocate_ui_with_layout(
                    vec2(pw, 18.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        widgets::progress_bar(
                            ui,
                            (travel / TRAVEL_MAX_MM).clamp(0.0, 1.0),
                            col,
                            8.0,
                            None,
                        );
                    },
                );
                ui.add(egui::Label::new(
                    RichText::new(format!("{travel:.2} mm"))
                        .font(mono(11.0))
                        .color(col),
                ));
            });
            ui.add_space(4.0);

            self.mm_control(ui, i, ParamKind::Press, ACCENT_MINT);
            ui.add_space(4.0);
            self.mm_control(ui, i, ParamKind::Release, ACCENT_AMBER);
            ui.add_space(4.0);
            self.mm_control(ui, i, ParamKind::Rt, ACCENT_CORAL);

            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new("键位映射（也可前往「按键映射」页录制）")
                        .size(11.0)
                        .color(TEXT_MUTED),
                )
                .wrap(),
            );
            let mut apply = false;
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 8.0 - 56.0).max(50.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.bind_trig[i])
                        .desired_width(w)
                        .font(TextStyle::Monospace),
                );
                if resp.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
                if widgets::button_with(ui, "应用", BtnKind::Normal, true, Some(56.0), 25.0)
                    .clicked()
                {
                    apply = true;
                }
            });
            if apply {
                self.apply_bind_trigger(i);
            }

            let rem = ui.available_height().max(0.0);
            if rem > 0.0 {
                ui.add_space(rem);
            }
        });
    }

    // ------------------------------------------------------------ key mapping page

    fn keycap_preview(ui: &mut Ui, text: &str, color: Color32, pressed: bool, height: f32) {
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
        let p = ui.painter();
        let bg = if pressed { color } else { BG_INPUT };
        let bd = if pressed {
            Color32::from_rgb(0xF1, 0xF5, 0xFB)
        } else {
            color
        };
        p.rect(
            rect,
            CornerRadius::same(14),
            bg,
            Stroke::new(2.0_f32, bd),
            StrokeKind::Inside,
        );
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            widgets::truncate_label(text, 3),
            mono(32.0),
            if pressed {
                Color32::from_rgb(0x06, 0x13, 0x18)
            } else {
                TEXT_PRIMARY
            },
        );
    }

    fn keymap_page(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        const PRESETS: [(&str, [&str; 4]); 5] = [
            ("Z / X / C / V", ["Z", "X", "C", "V"]),
            ("D / F / J / K", ["D", "F", "J", "K"]),
            ("A / S / D / F", ["A", "S", "D", "F"]),
            ("S / D / K / L", ["S", "D", "K", "L"]),
            ("← / ↓ / ↑ / →", ["←", "↓", "↑", "→"]),
        ];
        let mut preset_pick: Option<usize> = None;
        let mut save = false;
        widgets::card_with(ui, true, 14, 10, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.add(egui::Label::new(
                    RichText::new("快捷预设").size(11.0).color(TEXT_SECONDARY),
                ));
                for (idx, (label, _)) in PRESETS.iter().enumerate() {
                    if widgets::button(ui, label, BtnKind::Normal, true).clicked() {
                        preset_pick = Some(idx);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::button(ui, "写入并保存 Flash", BtnKind::Primary, !self.flash_saving)
                        .clicked()
                    {
                        save = true;
                    }
                });
            });
        });
        if let Some(idx) = preset_pick {
            self.apply_key_preset(PRESETS[idx].1);
        }
        if save {
            self.save_all_flash();
        }
        ui.add_space(10.0);
        let tip_h = 40.0;
        let enc_h = 196.0;
        let grid_h = (ui.available_height() - 10.0 - enc_h - 10.0 - tip_h).max(216.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), grid_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                widgets::four_columns(ui, |ui, i| self.keymap_card(ui, i));
            },
        );
        ui.add_space(10.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), enc_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                self.encoder_keymap_section(ui);
            },
        );
        ui.add_space(10.0);
        widgets::card_with(ui, true, 14, 10, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new("💡 改键与编码器映射均实时下发至设备 RAM，可在当前页面直接按下物理按键/旋钮验证状态；确认无误后点击「写入并保存 Flash」实现掉电保持。")
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                )
                .wrap(),
            );
        });
    }

    fn keymap_card(&mut self, ui: &mut Ui, i: usize) {
        let col = CH_COLORS[i];
        let label = self.channels[i].label.clone();
        let usage = self.channels[i].usage;
        let pressed = self.pressed_for_ui(i);
        let recording = self.recording_channel == Some(KeyRecordTarget::Channel(i));
        let mut rec_click = false;
        let mut apply = false;
        widgets::card_with(ui, false, 14, 12, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(4.0, 16.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(2), col);
                ui.add(egui::Label::new(
                    RichText::new(format!("CH{}", i + 1))
                        .size(14.0)
                        .color(TEXT_PRIMARY),
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(
                        RichText::new(format!("HID 0x{usage:02X}"))
                            .font(mono(11.0))
                            .color(TEXT_SECONDARY),
                    ));
                });
            });
            ui.add_space(8.0);
            Self::keycap_preview(ui, &label, col, pressed, 76.0);
            ui.add_space(8.0);
            let txt = if recording {
                "请按下目标按键…"
            } else {
                "点击录制按键"
            };
            let rec_resp = widgets::button_full(ui, txt, BtnKind::Normal, true);
            if rec_resp.clicked() {
                rec_click = true;
                rec_resp.request_focus();
            }
            ui.add_space(5.0);
            ui.add(
                egui::Label::new(
                    RichText::new("或手动输入 (A~Z / 0~9 / F1~F12 / Esc / 0x1D)")
                        .size(10.5)
                        .color(TEXT_MUTED),
                )
                .wrap(),
            );
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 8.0 - 56.0).max(50.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.bind_map[i])
                        .desired_width(w)
                        .font(TextStyle::Monospace),
                );
                if resp.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
                if widgets::button_with(ui, "应用", BtnKind::Normal, true, Some(56.0), 25.0)
                    .clicked()
                {
                    apply = true;
                }
            });
            if rec_click {
                if self.recording_channel == Some(KeyRecordTarget::Channel(i)) {
                    self.recording_channel = None;
                } else {
                    self.recording_channel = Some(KeyRecordTarget::Channel(i));
                }
            }
            if apply {
                self.apply_bind_map(i);
            }
            let rem = ui.available_height().max(0.0);
            if rem > 0.0 {
                ui.add_space(rem);
            }
        });
    }

    fn encoder_keymap_section(&mut self, ui: &mut Ui) {
        let avail_w = ui.available_width();
        let avail_h = ui.available_height();
        let gap = 12.0;
        let left_w = ((avail_w - gap) * 0.42).floor().max(320.0);
        let right_w = (avail_w - gap - left_w).max(360.0);

        let enc_btn_pressed = self
            .last_telemetry
            .as_ref()
            .map(|p| (p.keys_mask & (1 << 5)) != 0 || (p.keys.len() > 5 && p.keys[5] != 0))
            .unwrap_or(false);
        let enc_flash = self
            .enc_flash_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);

        let enc_usage = self.enc_key_usage;
        let enc_label = self.enc_key_label.clone();
        let recording = self.recording_channel == Some(KeyRecordTarget::EncoderKey);
        let mut rec_click = false;
        let mut apply_enc_key = false;
        let mut new_cw = self.enc_cw_action;
        let mut new_ccw = self.enc_ccw_action;

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;

            // Left card: EC11 Button Mapping (same UX as CH1..CH4)
            ui.allocate_ui_with_layout(
                vec2(left_w, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    widgets::card_with(ui, false, 14, 12, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(4.0, 16.0), Sense::hover());
                            ui.painter().rect_filled(r, CornerRadius::same(2), ACCENT_BLUE);
                            ui.add(egui::Label::new(
                                RichText::new("EC11 编码器按键")
                                    .size(14.0)
                                    .color(TEXT_PRIMARY),
                            ));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add(egui::Label::new(
                                        RichText::new(format!("HID 0x{enc_usage:02X}"))
                                            .font(mono(11.0))
                                            .color(TEXT_SECONDARY),
                                    ));
                                },
                            );
                        });
                        ui.add_space(10.0);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            ui.allocate_ui_with_layout(
                                vec2(108.0, 118.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(108.0);
                                    Self::keycap_preview(
                                        ui,
                                        &enc_label,
                                        ACCENT_BLUE,
                                        enc_btn_pressed,
                                        106.0,
                                    );
                                },
                            );
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 6.0;
                                let txt = if recording {
                                    "请按下目标按键…"
                                } else {
                                    "点击录制按键"
                                };
                                let rec_resp =
                                    widgets::button_full(ui, txt, BtnKind::Normal, true);
                                if rec_resp.clicked() {
                                    rec_click = true;
                                    rec_resp.request_focus();
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "或手动输入 (Esc / Space / A~Z / F1~F12 / 0x29)",
                                        )
                                        .size(10.5)
                                        .color(TEXT_MUTED),
                                    )
                                    .wrap(),
                                );
                                ui.horizontal(|ui| {
                                    let w = (ui.available_width() - 8.0 - 56.0).max(60.0);
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut self.bind_enc_key)
                                            .desired_width(w)
                                            .font(TextStyle::Monospace),
                                    );
                                    if resp.lost_focus()
                                        && ui.input(|inp| inp.key_pressed(egui::Key::Enter))
                                    {
                                        apply_enc_key = true;
                                    }
                                    if widgets::button_with(
                                        ui,
                                        "应用",
                                        BtnKind::Normal,
                                        true,
                                        Some(56.0),
                                        25.0,
                                    )
                                    .clicked()
                                    {
                                        apply_enc_key = true;
                                    }
                                });
                            });
                        });
                        let rem = ui.available_height().max(0.0);
                        if rem > 0.0 {
                            ui.add_space(rem);
                        }
                    });
                },
            );

            // Right card: EC11 Knob CW / CCW Mapping
            ui.allocate_ui_with_layout(
                vec2(right_w, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    widgets::card_with(ui, false, 14, 12, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(4.0, 16.0), Sense::hover());
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::same(2),
                                if enc_flash { ACCENT_MINT } else { CH_COLORS[3] },
                            );
                            ui.add(egui::Label::new(
                                RichText::new("EC11 旋钮方向映射")
                                    .size(14.0)
                                    .color(TEXT_PRIMARY),
                            ));
                            if enc_flash {
                                small_badge(ui, "旋转中", ACCENT_MINT);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if widgets::button_with(
                                        ui,
                                        "音量 +/-",
                                        BtnKind::Normal,
                                        true,
                                        None,
                                        24.0,
                                    )
                                    .clicked()
                                    {
                                        new_ccw = EncKnobAction::VolDown;
                                        new_cw = EncKnobAction::VolUp;
                                    }
                                    if widgets::button_with(
                                        ui,
                                        "方向键 ↑/↓",
                                        BtnKind::Normal,
                                        true,
                                        None,
                                        24.0,
                                    )
                                    .clicked()
                                    {
                                        new_ccw = EncKnobAction::Up;
                                        new_cw = EncKnobAction::Down;
                                    }
                                },
                            );
                        });
                        ui.add_space(14.0);

                        // CCW row
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_sized(
                                vec2(96.0, 28.0),
                                egui::Label::new(
                                    RichText::new("↺ 逆时针 (CCW)")
                                        .size(12.0)
                                        .color(TEXT_SECONDARY),
                                ),
                            );
                            let bw = ((ui.available_width() - 8.0 * 3.0) / 4.0)
                                .floor()
                                .max(62.0);
                            for act in EncKnobAction::ALL {
                                let kind = if new_ccw == act {
                                    BtnKind::Primary
                                } else {
                                    BtnKind::Normal
                                };
                                if widgets::button_with(ui, act.label(), kind, true, Some(bw), 28.0)
                                    .clicked()
                                {
                                    new_ccw = act;
                                }
                            }
                        });
                        ui.add_space(10.0);

                        // CW row
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_sized(
                                vec2(96.0, 28.0),
                                egui::Label::new(
                                    RichText::new("↻ 顺时针 (CW)")
                                        .size(12.0)
                                        .color(TEXT_SECONDARY),
                                ),
                            );
                            let bw = ((ui.available_width() - 8.0 * 3.0) / 4.0)
                                .floor()
                                .max(62.0);
                            for act in EncKnobAction::ALL {
                                let kind = if new_cw == act {
                                    BtnKind::Primary
                                } else {
                                    BtnKind::Normal
                                };
                                if widgets::button_with(ui, act.label(), kind, true, Some(bw), 28.0)
                                    .clicked()
                                {
                                    new_cw = act;
                                }
                            }
                        });
                        ui.add_space(12.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new("「音量 + / -」通过独立 USB Consumer Control 接口原生控制系统音量；长按旋钮 3 秒进入板载 OLED 菜单时自动屏蔽 HID 输出。")
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            )
                            .wrap(),
                        );
                        let rem = ui.available_height().max(0.0);
                        if rem > 0.0 {
                            ui.add_space(rem);
                        }
                    });
                },
            );
        });

        if rec_click {
            if self.recording_channel == Some(KeyRecordTarget::EncoderKey) {
                self.recording_channel = None;
            } else {
                self.recording_channel = Some(KeyRecordTarget::EncoderKey);
            }
        }
        if apply_enc_key {
            self.apply_bind_enc_key();
        }
        if new_cw != self.enc_cw_action || new_ccw != self.enc_ccw_action {
            self.set_enc_knob_actions(new_cw, new_ccw);
        }
    }

    // ------------------------------------------------------------ calibration page

    fn cal_page(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut start_all = false;
        let mut ask_clear = false;
        widgets::card_with(ui, true, 14, 10, |ui| {
            ui.horizontal(|ui| {
                let info_w = (ui.available_width() - 300.0).max(120.0);
                ui.add_sized(
                    vec2(info_w, 26.0),
                    egui::Label::new(
                        RichText::new("自动校准流程：松开保持静止 → 按到底保持 → 松开完成。校准完成后记得点击「保存到 Flash」。")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    )
                    .truncate(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::button(ui, "清除全部校准", BtnKind::Danger, true).clicked() {
                        ask_clear = true;
                    }
                    if widgets::button(ui, "顺序自动校准 4 通道", BtnKind::Primary, true).clicked() {
                        start_all = true;
                    }
                });
            });
        });
        if start_all {
            self.cal_all();
        }
        if ask_clear {
            self.confirm = Some(super::ConfirmKind::ClearCalAll);
        }
        ui.add_space(12.0);
        let steps_h = 58.0;
        let grid_h = (ui.available_height() - 12.0 - steps_h - 12.0).max(220.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), grid_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                widgets::four_columns(ui, |ui, i| self.cal_card(ui, i));
            },
        );
        ui.add_space(12.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), steps_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                self.cal_steps(ui);
            },
        );
    }

    fn cal_card(&mut self, ui: &mut Ui, i: usize) {
        let col = CH_COLORS[i];
        let label = self.channels[i].label.clone();
        let fw = UI_TO_FW_SLOT[i];
        let p = self.last_telemetry.as_ref();
        let (travel, raw_pos, is_cal, active_slot, cal_status) = match p {
            Some(p) => (
                proto::travel_pos_to_mm(p.travel_pos[fw] as i64) as f32,
                p.travel_pos[fw],
                (p.cal_valid_mask & (1u8 << fw)) != 0,
                p.cal_active_slot as usize,
                p.cal_status,
            ),
            None => (0.0, 0, false, 0x0F, 0),
        };
        let (badge_text, badge_fg, badge_bg, badge_bd) = if p.is_none() {
            ("未知".to_string(), TEXT_SECONDARY, BG_INPUT, BORDER_SUBTLE)
        } else if active_slot == fw {
            (
                proto::cal_status_text(cal_status),
                ACCENT_BLUE,
                Color32::from_rgb(0x13, 0x2A, 0x45),
                ACCENT_BLUE,
            )
        } else if is_cal {
            (
                "已校准".to_string(),
                ACCENT_MINT,
                Color32::from_rgb(0x0F, 0x2B, 0x28),
                ACCENT_MINT,
            )
        } else {
            (
                "未校准".to_string(),
                ACCENT_AMBER,
                Color32::from_rgb(0x2B, 0x21, 0x12),
                ACCENT_AMBER,
            )
        };
        let mut start = false;
        let mut abort = false;
        let mut clear_one = false;
        widgets::card_with(ui, false, 14, 12, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(
                    RichText::new(format!("CH{} · {}", i + 1, label))
                        .size(14.0)
                        .color(col),
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    pill_frame(ui, &badge_text, badge_fg, badge_bg, badge_bd);
                });
            });
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.add(egui::Label::new(
                    RichText::new(format!("{travel:.2} mm"))
                        .font(mono(26.0))
                        .color(TEXT_PRIMARY),
                ));
            });
            ui.add_space(4.0);
            widgets::progress_bar(ui, raw_pos as f32 / 4095.0, col, 10.0, None);
            ui.add_space(12.0);
            if widgets::button_full(ui, "开始自动校准", BtnKind::Normal, true).clicked() {
                start = true;
            }
            ui.add_space(2.0);
            if widgets::button_full(ui, "中止", BtnKind::Normal, true).clicked() {
                abort = true;
            }
            ui.add_space(2.0);
            if widgets::button_full(ui, "清除此通道", BtnKind::Danger, true).clicked() {
                clear_one = true;
            }
            let rem = ui.available_height().max(0.0);
            if rem > 0.0 {
                ui.add_space(rem);
            }
        });
        if start {
            self.cal_start_one(i);
        }
        if abort {
            self.cal_abort();
        }
        if clear_one {
            self.cal_clear_one(i);
        }
    }

    fn cal_steps(&mut self, ui: &mut Ui) {
        let items = [
            (
                "STEP 1",
                "松开静止",
                "点击「开始自动校准」，保持按键完全松开 1~2 秒",
                ACCENT_MINT,
            ),
            (
                "STEP 2",
                "按到底部",
                "看到「请按到底…」后垂直按到底并短暂保持",
                ACCENT_BLUE,
            ),
            (
                "STEP 3",
                "松开完成",
                "松开回弹后自动标定，最后点击右上角「保存到 Flash」",
                ACCENT_CORAL,
            ),
        ];
        let gap = 14.0;
        let avail_w = ui.available_width();
        let col_w = ((avail_w - gap * 2.0) / 3.0).floor();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (num, title, desc, color) in items {
                ui.allocate_ui_with_layout(
                    vec2(col_w, ui.available_height()),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(col_w);
                        egui::Frame::new()
                            .fill(BG_INPUT)
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .corner_radius(8)
                            .inner_margin(egui::Margin {
                                left: 12,
                                right: 12,
                                top: 10,
                                bottom: 10,
                            })
                            .show(ui, |ui| {
                                ui.add(egui::Label::new(
                                    RichText::new(format!("{num}  ·  {title}"))
                                        .size(12.0)
                                        .color(color),
                                ));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(desc).size(11.0).color(TEXT_MUTED),
                                    )
                                    .wrap(),
                                );
                            });
                    },
                );
            }
        });
    }
}
