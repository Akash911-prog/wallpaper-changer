// Prevent console window in addition to Slint window in Windows release builds when, e.g., starting the app via file manager. Ignored on other platforms.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod config;
pub mod image_handling;

use std::{
    cell::Cell,
    error::Error,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::Duration,
};

use display_info::DisplayInfo;
use log::{error, info, warn};
use slint::{ComponentHandle, Image, Model, PhysicalPosition, PhysicalSize, VecModel};

use crate::config::Config;

slint::include_modules!();

const WINDOW_RADIUS: usize = 3;
const DEFAULT_THUMB_WIDTH: u32 = 520;
const DEFAULT_THUMB_HEIGHT: u32 = 290;

/// Signed shortest circular distance from `active` to `index` in a ring of `len` items.
/// Returns a value in `[-(len/2), len/2)` (or `0` when `len == 0`).
pub fn circular_distance(index: usize, active: usize, len: usize) -> isize {
    if len == 0 {
        return 0;
    }
    let n = len as isize;
    let half = n / 2;
    (index as isize - active as isize + n + half).rem_euclid(n) - half
}

/// Clamps `max_radius` to the list size so short lists (`n = 1, 2, 3`) stay symmetric
/// and don't double-count wrapped items.
pub fn effective_radius(len: usize, max_radius: usize) -> isize {
    if len == 0 {
        return 0;
    }
    max_radius.min((len - 1) / 2) as isize
}

struct WorkerState {
    active: usize,
    generation: u64,
    shutdown: bool,
    /// Tracks which indices are currently loaded or queued so we don't re-decode on every step.
    loaded: Vec<bool>,
}

/// Immediately unloads thumbnails outside the active window on the UI thread,
/// and wakes the background worker to decode any missing in-window thumbnails.
fn request_thumbnail_window(
    model: &Rc<VecModel<ThumbNail>>,
    worker_sync: &Arc<(Mutex<WorkerState>, Condvar)>,
    active: usize,
    max_radius: usize,
) {
    let len = model.row_count();
    if len == 0 {
        return;
    }
    let eff_radius = effective_radius(len, max_radius);

    // Unload out-of-window items immediately on the UI thread (cheap, keeps memory flat).
    let mut loaded_snapshot = vec![false; len];
    for (i, slot) in loaded_snapshot.iter_mut().enumerate() {
        if let Some(mut row) = model.row_data(i) {
            let in_window = circular_distance(i, active, len).abs() <= eff_radius;
            if !in_window && row.loaded {
                row.image = Image::default();
                row.loaded = false;
                model.set_row_data(i, row);
            } else {
                *slot = row.loaded;
            }
        }
    }

    let (lock, cvar) = &**worker_sync;
    if let Ok(mut state) = lock.lock() {
        state.active = active;
        state.generation = state.generation.wrapping_add(1);
        state.loaded = loaded_snapshot;
        cvar.notify_one();
    }
}

fn spawn_thumbnail_worker(
    paths: Vec<PathBuf>,
    ui_weak: slint::Weak<AppWindow>,
    worker_sync: Arc<(Mutex<WorkerState>, Condvar)>,
    max_radius: usize,
    thumb_width: u32,
    thumb_height: u32,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let len = paths.len();
        if len == 0 {
            return;
        }
        let eff_radius = effective_radius(len, max_radius);
        let (lock, cvar) = &*worker_sync;
        let mut seen_gen = 0u64;

        loop {
            let (generation, targets) = {
                let mut state = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                while !state.shutdown && state.generation == seen_gen {
                    state = match cvar.wait(state) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
                if state.shutdown {
                    return;
                }
                seen_gen = state.generation;
                let active = state.active;

                // Collect missing indices in window, ordered closest-to-center first (d = 0, ±1, ±2...).
                let mut targets: Vec<(isize, usize)> = (0..len)
                    .filter(|&i| !state.loaded.get(i).copied().unwrap_or(false))
                    .filter_map(|i| {
                        let d = circular_distance(i, active, len);
                        (d.abs() <= eff_radius).then_some((d.abs(), i))
                    })
                    .collect();
                targets.sort_by_key(|&(dist, _)| dist);
                (seen_gen, targets)
            };

            for (_dist, idx) in targets {
                // Abort current batch early if user already moved again or app is shutting down.
                if let Ok(state) = lock.lock() {
                    if state.shutdown || state.generation != generation {
                        break;
                    }
                }

                match image_handling::decode_thumbnail_buffer(
                    &paths[idx],
                    thumb_width,
                    thumb_height,
                ) {
                    Ok(buffer) => {
                        if let Ok(mut state) = lock.lock() {
                            if state.shutdown {
                                return;
                            }
                            // Only apply if still within the latest active window.
                            let still_in_window =
                                circular_distance(idx, state.active, len).abs() <= eff_radius;
                            if !still_in_window {
                                continue;
                            }
                            if let Some(slot) = state.loaded.get_mut(idx) {
                                *slot = true;
                            }
                        }

                        let ui_weak_cb = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_weak_cb.upgrade() else {
                                return;
                            };
                            let current_active = ui.get_active_index().max(0) as usize;
                            if circular_distance(idx, current_active, len).abs() > eff_radius {
                                return;
                            }
                            let thumbs = ui.get_thumbnails();
                            if let Some(vec_model) =
                                thumbs.as_any().downcast_ref::<VecModel<ThumbNail>>()
                            {
                                if let Some(mut row) = vec_model.row_data(idx) {
                                    row.image = Image::from_rgba8(buffer);
                                    row.loaded = true;
                                    vec_model.set_row_data(idx, row);
                                }
                            }
                        });
                    }
                    Err(e) => {
                        warn!("Failed to decode/resize thumbnail {:?}: {}", paths[idx], e);
                    }
                }
            }
        }
    })
}

#[cfg(windows)]
fn focus_gallery_window() {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, FindWindowW, GetForegroundWindow, GetWindowThreadProcessId,
        SetForegroundWindow,
    };
    use windows::core::w;

    unsafe {
        let Ok(hwnd) = FindWindowW(None, w!("Wallpaper Gallery")) else {
            return;
        };
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.is_invalid() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(fg_tid, cur_tid, true).as_bool();

        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);

        if attached {
            let _ = AttachThreadInput(fg_tid, cur_tid, false);
        }
    }
}

#[cfg(not(windows))]
fn focus_gallery_window() {}

fn main() -> Result<String, Box<dyn Error>> {
    let config = load_config()?;
    info!("Config loaded: wallpaper_dir={}", config.wallpaper_dir);

    let ui = AppWindow::new()?;
    let display_size = get_display_size()?;
    info!("Display size: {}x{}", display_size.1, display_size.0);

    ui.window()
        .set_size(PhysicalSize::new(display_size.1 - 20, display_size.0 - 20)); // the 20 is needed or else the screens goes black. dont remove the - 20
    ui.window().set_position(PhysicalPosition::new(10, 10));

    let thumb_width = if config.thumb_width > 0 {
        config.thumb_width
    } else {
        DEFAULT_THUMB_WIDTH
    };
    let thumb_height = DEFAULT_THUMB_HEIGHT;
    ui.set_item_width(thumb_width as f32);
    ui.set_item_height(thumb_height as f32);
    ui.set_radius(WINDOW_RADIUS as i32);

    let paths = scan_folder(config)?;
    let thumbnails: Vec<ThumbNail> = paths
        .iter()
        .map(|p| ThumbNail {
            image: Image::default(),
            path: p.to_string_lossy().as_ref().into(),
            loaded: false,
        })
        .collect();

    info!("Found {} thumbnail(s)", thumbnails.len());
    let model = Rc::new(VecModel::from(thumbnails));
    ui.set_thumbnails(model.clone().into());

    let worker_sync = Arc::new((
        Mutex::new(WorkerState {
            active: 0,
            generation: 0,
            shutdown: false,
            loaded: vec![false; paths.len()],
        }),
        Condvar::new(),
    ));

    let worker_handle = spawn_thumbnail_worker(
        paths,
        ui.as_weak(),
        worker_sync.clone(),
        WINDOW_RADIUS,
        thumb_width,
        thumb_height,
    );

    request_thumbnail_window(&model, &worker_sync, 0, WINDOW_RADIUS);

    let model_for_nav = model.clone();
    let sync_for_nav = worker_sync.clone();
    ui.on_active_index_changed(move |new_index| {
        if new_index >= 0 {
            request_thumbnail_window(
                &model_for_nav,
                &sync_for_nav,
                new_index as usize,
                WINDOW_RADIUS,
            );
        }
    });

    let model_for_quit = model;

    let confirmed = Rc::new(Cell::new(false));
    let c = confirmed.clone();
    ui.on_quit_app(move || {
        c.set(true);
        let _ = slint::quit_event_loop();
    });

    ui.on_exit(|| {
        let _ = slint::quit_event_loop();
    });

    // When launched from a global hotkey, Windows may leave the new frameless window
    // without foreground focus; force-activate it once the event loop has created the HWND.
    slint::Timer::single_shot(Duration::from_millis(20), focus_gallery_window);

    ui.run()?;

    let idx = ui.get_active_index();
    let path = confirmed
        .get()
        .then(|| model_for_quit.row_data(idx as usize))
        .flatten()
        .map(|t| t.path.to_string());
    // path: Option<String>, do your set-wallpaper thing here

    // Signal background decoder to exit cleanly.
    if let Ok(mut state) = worker_sync.0.lock() {
        state.shutdown = true;
        worker_sync.1.notify_all();
    }
    let _ = worker_handle.join();

    match path {
        Some(path) => {
            info!("Selected wallpaper path: {}", path);
            Ok(path)
        }
        None => {
            info!("No wallpaper Selected");
            Err("No wallpaper selected".into())
        }
    }
}

fn scan_folder(config: Config) -> Result<Vec<PathBuf>, std::io::Error> {
    info!("Scanning wallpaper directory: {}", config.wallpaper_dir);
    let paths: Vec<PathBuf> = fs::read_dir(&config.wallpaper_dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();

    info!("Scan complete — {} file(s) found", paths.len());
    Ok(paths)
}

fn get_display_size() -> Result<(u32, u32), Box<dyn Error>> {
    let displays = DisplayInfo::all()?;

    if displays.is_empty() {
        warn!("No display info returned by DisplayInfo::all()");
    }

    let sizes: Vec<(u32, u32)> = displays
        .iter()
        .map(|display| (display.height, display.width))
        .collect();

    match sizes.get(0) {
        Some(size) => {
            info!("Using display[0]: {}x{}", size.1, size.0);
            Ok(*size)
        }
        None => {
            error!("No monitors found");
            Err("No Monitors Found".into())
        }
    }
}

pub fn init_ui() -> Result<String, Box<dyn Error>> {
    // Initialise logger for the gallery package (safe to call once).
    if let Err(e) = shared::logger::init("gallery") {
        eprintln!("[gallery] logger init failed: {}", e);
    }
    info!("gallery::init_ui — starting up");
    main()
}

pub fn load_config() -> Result<Config, config::ParseError> {
    let config_path = Path::new(r"F:\prod-poject\wallpaper-changer\gallery\config.ini");
    let config_str = match fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(e) => {
            error!("Failed to read config file {:?}: {}", config_path, e);
            panic!("Cannot read config: {}", e);
        }
    };
    let config = Config::from_env_str(&config_str);
    if let Err(ref e) = config {
        error!("Config parse error: {}", e);
    }
    config
}

#[cfg(test)]
mod tests {
    use super::{circular_distance, effective_radius};

    #[test]
    fn circular_distance_n5_a4() {
        let ds: Vec<isize> = (0..5).map(|i| circular_distance(i, 4, 5)).collect();
        assert_eq!(ds, vec![1, 2, -2, -1, 0]);
    }

    #[test]
    fn circular_distance_short_lists() {
        assert_eq!(circular_distance(0, 0, 0), 0);
        assert_eq!(effective_radius(0, 3), 0);

        // n = 1
        assert_eq!(circular_distance(0, 0, 1), 0);
        assert_eq!(effective_radius(1, 3), 0);

        // n = 2
        assert_eq!(
            (0..2)
                .map(|i| circular_distance(i, 0, 2))
                .collect::<Vec<_>>(),
            vec![0, -1]
        );
        assert_eq!(effective_radius(2, 3), 0);

        // n = 3
        assert_eq!(
            (0..3)
                .map(|i| circular_distance(i, 2, 3))
                .collect::<Vec<_>>(),
            vec![1, -1, 0]
        );
        assert_eq!(effective_radius(3, 3), 1);
    }
}
