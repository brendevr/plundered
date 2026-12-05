#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backend;
mod ui;

use std::cell::Cell;

use eframe::egui;

fn native_options(renderer: eframe::Renderer) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Plundered")
        .with_app_id("plundered")
        .with_inner_size([1000.0, 700.0])
        .with_min_inner_size([720.0, 480.0]);
    if let Some(icon) = ui::window_icon(256) {
        viewport = viewport.with_icon(icon);
    }
    eframe::NativeOptions {
        viewport,
        renderer,
        persist_window: true,
        ..Default::default()
    }
}

fn run(renderer: eframe::Renderer, started: &Cell<bool>) -> eframe::Result {
    eframe::run_native(
        "Plundered",
        native_options(renderer),
        Box::new(|creation_context| {
            started.set(true);
            Ok(Box::new(ui::PlunderedApp::new(creation_context)))
        }),
    )
}

fn main() -> eframe::Result {
    let started = Cell::new(false);
    match run(eframe::Renderer::Wgpu, &started) {
        Err(error) if !started.get() => {
            eprintln!("Could not start with wgpu ({error}), retrying with OpenGL.");
            run(eframe::Renderer::Glow, &started)
        }
        result => result,
    }
}
