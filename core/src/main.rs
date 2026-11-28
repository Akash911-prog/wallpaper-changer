use log::info;
use gallery::init_ui;

fn main() {
    // core initialises its own logger slice first, then hands off to gallery.
    if let Err(e) = shared::logger::init("core") {
        eprintln!("[core] logger init failed: {}", e);
    }
    info!("core: starting application");
    init_ui();
    info!("core: application exited");
}
