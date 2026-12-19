#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icon_extract;
mod models;
mod system_ops;
mod ui;

use eframe::egui;
use ui::GameManagerApp;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Game Hub — GTX 1650 Launcher")
            .with_inner_size([1120.0, 740.0])
            .with_min_inner_size([640.0, 480.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Game Hub",
        options,
        Box::new(|cc| Ok(Box::new(GameManagerApp::new(cc)))),
    )
}
