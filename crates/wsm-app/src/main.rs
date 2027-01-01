#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod applications;
mod controller;
mod handoff;
mod preview;
mod routing;
mod theme;
mod ui;
mod views;

use tracing_subscriber::EnvFilter;

fn main() {
    init_logging();
    let preview = preview::PreviewView::from_args(std::env::args().skip(1));
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        preview = preview.is_some(),
        "starting Windows Sound Manager"
    );
    app::run(preview);
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new("wsm_app=info,wsm_audio=info,wsm_platform=info,wsm_store=info")
    });

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .init();
}
