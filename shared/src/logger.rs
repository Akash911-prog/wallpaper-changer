//! Daily-rotating logger for the wallpaper-changer workspace.
//!
//! # Log file layout
//! ```
//! logs/
//!   2026/11/29.log   ← global (all packages)
//!   2026/11/29_gallery.log
//!   2026/11/29_core.log
//! ```
//!
//! Every line is formatted as:
//! ```
//! [2026-11-29 00:43:01] [INFO ] [gallery] scan_folder: scanning....
//! ```
//!
//! # Usage
//! ```rust
//! use shared::logger;
//!
//! // In main() / init_ui():
//! logger::init("gallery").expect("logger init failed");
//!
//! // Then use standard log macros anywhere:
//! log::info!("Application started");
//! log::warn!("config key '{}' unknown", key);
//! log::error!("failed to open wallpaper dir: {}", e);
//! ```

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use chrono::Local;
use log::{Level, LevelFilter, Log, Metadata, Record};

// ─── public entry point ──────────────────────────────────────────────────────

/// Initialise the global logger.
///
/// * `package` – the name of the crate calling this (e.g. `"gallery"`, `"core"`).
///   Determines the per-package log file and is embedded in every log line.
/// * Log files land in a `logs/` directory next to the binary (or the current
///   working directory when running with `cargo run`).
///
/// Safe to call more than once from the same process – subsequent calls are
/// silently ignored by `log::set_boxed_logger`.
pub fn init(package: &'static str) -> io::Result<()> {
    let log_dir = resolve_log_dir();
    let logger = DailyLogger::new(package, log_dir)?;

    // Best-effort: ignore "already set" error from a second init() call.
    let _ = log::set_boxed_logger(Box::new(logger));
    log::set_max_level(LevelFilter::Trace);
    Ok(())
}

/// Like [`init`] but lets the caller choose the minimum level that is recorded.
pub fn init_with_level(package: &'static str, level: LevelFilter) -> io::Result<()> {
    let log_dir = resolve_log_dir();
    let logger = DailyLogger::new(package, log_dir)?;
    let _ = log::set_boxed_logger(Box::new(logger));
    log::set_max_level(level);
    Ok(())
}

// ─── internals ───────────────────────────────────────────────────────────────

fn resolve_log_dir() -> PathBuf {
    // Prefer a `logs/` folder beside the running binary; fall back to cwd.
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("logs")))
        .unwrap_or_else(|| PathBuf::from("logs"))
}

/// One open (date, file) pair. We keep track of the date so we can rotate.
struct OpenFile {
    date: chrono::NaiveDate,
    file: fs::File,
}

impl OpenFile {
    fn open(path: &Path) -> io::Result<Self> {
        let date = Local::now().date_naive();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        Ok(Self { date, file })
    }
}

struct DailyLogger {
    package: &'static str,
    log_dir: PathBuf,
    /// global log (all packages)
    global: Mutex<OpenFile>,
    /// per-package log
    pkg: Mutex<OpenFile>,
}

impl DailyLogger {
    fn new(package: &'static str, log_dir: PathBuf) -> io::Result<Self> {
        let now = Local::now();
        let date = now.date_naive();

        let global_path = Self::global_path(&log_dir, date);
        let pkg_path = Self::pkg_path(&log_dir, date, package);

        Ok(Self {
            package,
            log_dir,
            global: Mutex::new(OpenFile::open(&global_path)?),
            pkg: Mutex::new(OpenFile::open(&pkg_path)?),
        })
    }

    fn global_path(log_dir: &Path, date: chrono::NaiveDate) -> PathBuf {
        // e.g.  logs/2026/11/29.log
        log_dir
            .join(date.format("%Y").to_string())
            .join(date.format("%m").to_string())
            .join(format!("{}.log", date.format("%d")))
    }

    fn pkg_path(log_dir: &Path, date: chrono::NaiveDate, pkg: &str) -> PathBuf {
        // e.g.  logs/2026/11/29_gallery.log
        log_dir
            .join(date.format("%Y").to_string())
            .join(date.format("%m").to_string())
            .join(format!("{}_{}.log", date.format("%d"), pkg))
    }

    /// Write `line` to a Mutex<OpenFile>, rotating if the date has changed.
    fn write_to(
        &self,
        slot: &Mutex<OpenFile>,
        path_fn: impl Fn(chrono::NaiveDate) -> PathBuf,
        line: &str,
    ) {
        if let Ok(mut guard) = slot.lock() {
            let today = Local::now().date_naive();
            if guard.date != today {
                // Rotate: open a new file for today.
                let new_path = path_fn(today);
                if let Ok(new) = OpenFile::open(&new_path) {
                    *guard = new;
                }
            }
            let _ = writeln!(guard.file, "{}", line);
        }
    }
}

impl Log for DailyLogger {
    fn enabled(&self, _meta: &Metadata<'_>) -> bool {
        true // level filtering is handled by log::set_max_level
    }

    fn log(&self, record: &Record<'_>) {
        let now = Local::now();
        // Format: [2026-11-29 00:43:01] [INFO ] [gallery] <message>
        let line = format!(
            "[{}] [{:<5}] [{}] {}",
            now.format("%Y-%m-%d %H:%M:%S"),
            record.level(),
            self.package,
            record.args(),
        );

        // Also print to stderr/stdout for visibility when running in a terminal.
        match record.level() {
            Level::Error | Level::Warn => eprintln!("{}", line),
            _ => println!("{}", line),
        }

        let pkg = self.package;
        let log_dir = self.log_dir.clone();

        self.write_to(&self.global, |date| Self::global_path(&log_dir, date), &line);
        self.write_to(
            &self.pkg,
            |date| Self::pkg_path(&log_dir, date, pkg),
            &line,
        );
    }

    fn flush(&self) {
        // Files are line-buffered via writeln!; nothing extra needed.
    }
}
