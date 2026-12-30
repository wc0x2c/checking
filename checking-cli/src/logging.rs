//! Sets up the log. A release build on Windows has no console, so its log goes to a file.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use env_logger::{Builder, Env, Target};

use crate::config::OverlayConfig;

/// A larger log file is deleted at the next start.
const MAX_LOG_BYTES: u64 = 1 << 20;

/// Starts the log, and writes each panic to it. Set `RUST_LOG`, for example to `gpui=info`, to get
/// more than the warnings and errors.
pub fn init() {
    let mut builder = Builder::from_env(Env::default().default_filter_or("warn"));
    if cfg!(all(windows, not(debug_assertions))) {
        // Without the file, there is no other place for the log.
        if let Ok(file) = open_log(&log_path()) {
            builder.target(Target::Pipe(Box::new(file)));
        }
    }
    builder.init();

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("{info}");
        default_hook(info);
    }));
}

fn log_path() -> PathBuf {
    OverlayConfig::config_path().with_file_name("checking.log")
}

/// Opens the log to add lines at its end, because a second copy of the app can write to it.
fn open_log(path: &Path) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    if std::fs::metadata(path).is_ok_and(|metadata| metadata.len() > MAX_LOG_BYTES) {
        std::fs::remove_file(path)?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}
