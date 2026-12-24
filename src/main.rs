#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod connections;
mod costume;
mod emergency;
mod global_config;
mod logs;
mod materials;
mod ocr;
mod profiles;
mod runtime;
mod tasks;
mod ui;
#[cfg(windows)]
mod update;
mod vision;

fn main() -> eframe::Result {
    #[cfg(windows)]
    if update::handle_helper() {
        return Ok(());
    }
    let icon = std::sync::Arc::new(
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/branding/lls.png"))
            .expect("embedded LLS icon must be a valid PNG"),
    );
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([900.0, 620.0])
            .with_icon(icon.clone()),
        ..Default::default()
    };

    eframe::run_native(
        "LLS · 阴阳师任务面板",
        options,
        Box::new(move |creation_context| Ok(Box::new(app::LlsApp::new(creation_context, &icon)))),
    )
}
