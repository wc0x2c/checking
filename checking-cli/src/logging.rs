//! Sets up the log. A release build on Windows has no console, so its log goes to a file.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use env_logger::{Builder, Env, Target};

use crate::config::OverlayConfig;

/// A larger log file is deleted at the next start.
const MAX_LOG_BYTES: u64 = 1 << 20;
/// The most bytes that one run of the app adds to the log. An error that occurs with each frame
/// would otherwise fill the disk.
const MAX_RUN_BYTES: usize = 10 << 20;
const LOG_FULL: &[u8] = b"The log is full. The app writes no more lines until its next start.\n";

/// Starts the log, and writes each panic to it. Set `RUST_LOG`, for example to `gpui=info`, to get
/// more than the warnings and errors.
pub fn init() {
    let mut builder = Builder::from_env(Env::default().default_filter_or("warn"));
    if cfg!(all(windows, not(debug_assertions))) {
        // Without the file, there is no other place for the log.
        if let Ok(file) = open_log(&log_path()) {
            builder.target(Target::Pipe(Box::new(LimitedWriter::new(
                file,
                MAX_RUN_BYTES,
            ))));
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

/// Writes a limited number of bytes, and then ignores the text that it gets.
struct LimitedWriter<W> {
    writer: W,
    /// `None` after the log became full.
    remaining_bytes: Option<usize>,
}

impl<W: Write> LimitedWriter<W> {
    fn new(writer: W, max_bytes: usize) -> Self {
        Self {
            writer,
            remaining_bytes: Some(max_bytes),
        }
    }
}

impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        let Some(remaining_bytes) = self.remaining_bytes else {
            return Ok(text.len());
        };
        if text.len() > remaining_bytes {
            self.remaining_bytes = None;
            self.writer.write_all(LOG_FULL)?;
            return Ok(text.len());
        }
        let written = self.writer.write(text)?;
        self.remaining_bytes = Some(remaining_bytes - written);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_stops_at_the_limit() {
        let mut log = LimitedWriter::new(Vec::new(), 10);
        for line in ["first\n", "abc\n", "too long\n", "x\n"] {
            log.write_all(line.as_bytes()).unwrap();
        }
        assert_eq!(log.writer, [b"first\nabc\n", LOG_FULL].concat());
    }
}
