// Prevent console window in addition to Slint window in Windows release builds when, e.g., starting the app via file manager. Ignored on other platforms.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod config;
pub mod image_handling;

use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use display_info::DisplayInfo;
use slint::{PhysicalSize, VecModel};

use crate::config::Config;

slint::include_modules!();

fn main() -> Result<(), Box<dyn Error>> {
    let config = load_config()?;

    let ui = AppWindow::new()?;
    let display_size = get_display_size()?;

    ui.window()
        .set_size(PhysicalSize::new(display_size.1, display_size.0));

    let paths = scan_folder(config)?;
    let thumbnails: Vec<ThumbNail> = paths
        .iter()
        .map(|p| ThumbNail {
            path: p.to_string_lossy().as_ref().into(),
        })
        .collect();

    ui.set_thumbnails(Rc::new(VecModel::from(thumbnails)).into());

    ui.on_quit_app(|| {
        let _ = slint::quit_event_loop();
    });

    ui.run()?;

    Ok(())
}

fn scan_folder(config: Config) -> Result<Vec<PathBuf>, std::io::Error> {
    println!("scanning....");
    let paths: Vec<PathBuf> = fs::read_dir(config.wallpaper_dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();

    println!("Done");

    Ok(paths)
}

fn get_display_size() -> Result<(u32, u32), Box<dyn Error>> {
    let displays = DisplayInfo::all()?;

    let sizes: Vec<(u32, u32)> = displays
        .iter()
        .map(|display| (display.height, display.width))
        .collect();

    match sizes.get(1) {
        Some(size) => return Ok(*size),
        None => Err("No Monitors Found".into()),
    }
}

pub fn init_ui() {
    let _ = main();
}

pub fn load_config() -> Result<Config, config::ParseError> {
    let config_path = Path::new(r"F:\prod-poject\wallpaper-changer\gallery\config.ini");
    let config_str = fs::read_to_string(config_path).unwrap();
    let config = Config::from_env_str(&config_str);

    config
}
