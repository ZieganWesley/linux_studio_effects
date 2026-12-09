use studio_ui::{run_ui, MockBackend};

fn main() -> iced::Result {
    run_ui(MockBackend::default())
}
