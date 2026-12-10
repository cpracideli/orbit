mod app;
mod theme;

use app::OrbitApp;

fn main() -> iced::Result {
    iced::application("Orbit", OrbitApp::update, OrbitApp::view)
        .theme(OrbitApp::theme)
        .subscription(OrbitApp::subscription)
        .window_size((1240.0, 780.0))
        .run_with(OrbitApp::new)
}
