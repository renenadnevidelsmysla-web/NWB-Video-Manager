#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;

mod palette;
mod interface;
mod language;
mod settings;
mod app;
mod cq;
mod batch;
mod monitor;
mod audio;
mod studio;
mod quality;
mod hardware;
mod compare;
mod player;
mod subtitles;
mod softsubs;
mod captions;
mod edit;
mod media;
mod animation;
mod smart;
mod extended;
mod models;
mod worker;
mod performance;

fn main() -> eframe::Result<()> {
    performance::current();
    let logo=eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/heart.png")).expect("NWB icon");
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_icon(logo.clone())
            .with_title(concat!("NWB VIDEO ", env!("CARGO_PKG_VERSION")))
            .with_inner_size([1260.0, 900.0])
            .with_min_inner_size([1000.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        concat!("NWB VIDEO ", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(move |cc| {
            #[cfg(windows)]
            if let Some(window)=cc.winit_window() {
                use winit::platform::windows::WindowExtWindows;
                let icon=winit::window::Icon::from_rgba(logo.rgba,logo.width,logo.height)?;
                window.set_taskbar_icon(Some(icon));
            }
            Ok(Box::new(app::NwbVideoApp::new(cc)))
        }),
    )
}

#[cfg(test)]
mod format_tests;
