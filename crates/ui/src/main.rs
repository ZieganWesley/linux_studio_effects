use studio_ui::{AppConfig, RealStudioBackend};

fn main() -> iced::Result {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .try_init();

    let cfg = AppConfig::load_or_default();
    let backend = RealStudioBackend::new(cfg.hardware_class);
    studio_ui::run_ui(backend)
}
