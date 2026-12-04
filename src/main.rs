#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
#[cfg(target_os = "linux")]
mod color_scheme;
mod console;
mod icons;
mod library;
mod net;
mod sanitize;
mod settings;
mod style;
mod thumbnails;
mod tools;
mod urlclean;
mod ytdlp;

use eframe::egui;

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Plundered")
        .with_app_id("plundered")
        .with_inner_size([1000.0, 700.0])
        .with_min_inner_size([720.0, 480.0]);
    if let Some(icon) = icons::window_icon(256) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        persist_window: true,
        ..Default::default()
    };
    eframe::run_native(
        "Plundered",
        options,
        Box::new(|creation_context| Ok(Box::new(app::PlunderedApp::new(creation_context)))),
    )
}
