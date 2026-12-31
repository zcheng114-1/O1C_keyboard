#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use o1c_studio::app::StudioApp;

fn main() -> eframe::Result {
    let mut inner = [1180.0_f32, 740.0_f32];
    if let Ok(v) = std::env::var("O1C_QA_WINDOW_SIZE") {
        if let Some((w, h)) = v.split_once('x') {
            if let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>()) {
                inner = [w.max(1020.0), h.max(660.0)];
            }
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("O1C Studio — 磁轴键盘控制台")
            .with_inner_size(inner)
            .with_min_inner_size([1020.0, 660.0]),
        ..Default::default()
    };
    eframe::run_native(
        "O1C Studio",
        options,
        Box::new(|cc| Ok(Box::new(StudioApp::new(cc)))),
    )
}
