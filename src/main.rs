#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod doctor;
mod downloader;
mod highlight;
mod discord;
mod dsp;
mod library;
mod lyrics;
mod palette;
mod player;
mod presets;
mod render;
mod source;
mod spotify;
mod themes;
mod tools;
mod util;
mod visualizer;
mod widgets;

fn main() -> eframe::Result<()> {
    // Carry data over from the pre-rebrand folder before anything reads settings.
    util::migrate_data_dir();
    if let Some(code) = render::cli() {
        std::process::exit(code);
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("euphoria")
            .with_inner_size([1240.0, 780.0])
            .with_min_inner_size([860.0, 540.0])
            .with_app_id("euphoria")
            .with_icon(window_icon()),
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native("Euphoria", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}

pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn window_icon() -> eframe::egui::IconData {
    let img = image::load_from_memory(ICON_PNG).expect("bundled icon").resize(256, 256, image::imageops::FilterType::Lanczos3).to_rgba8();
    let (width, height) = img.dimensions();
    eframe::egui::IconData { rgba: img.into_raw(), width, height }
}
