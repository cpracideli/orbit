mod app;
mod palette;
mod shortcuts;
mod tabs;
mod terminal;
mod theme;

use app::OrbitApp;

fn main() -> iced::Result {
    iced::application("Orbit", OrbitApp::update, OrbitApp::view)
        .theme(OrbitApp::theme)
        .subscription(OrbitApp::subscription)
        .exit_on_close_request(false)
        .font(terminal::JETBRAINS_MONO_REGULAR)
        .font(terminal::JETBRAINS_MONO_BOLD)
        .font(terminal::JETBRAINS_MONO_ITALIC)
        .font(terminal::JETBRAINS_MONO_BOLD_ITALIC)
        .window_size((1240.0, 780.0))
        .run_with(OrbitApp::new)
}
