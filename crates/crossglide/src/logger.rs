use std::fmt::Arguments;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static FILE: OnceLock<Mutex<File>> = OnceLock::new();

pub fn init(file: Option<&Path>) {
    START.get_or_init(Instant::now);
    let Some(path) = file else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = FILE.set(Mutex::new(file));
    }
}

pub fn write(prefix: &str, message: Arguments<'_>) {
    let elapsed = START.get_or_init(Instant::now).elapsed().as_secs_f64();
    let line = format!("[{elapsed:>9.3}] {prefix}{message}");
    eprintln!("{line}");
    if let Some(file) = FILE.get() {
        let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = writeln!(file, "{line}");
    }
}

macro_rules! info {
    ($($arg:tt)*) => { $crate::logger::write("", format_args!($($arg)*)) };
}

macro_rules! warning {
    ($($arg:tt)*) => { $crate::logger::write("warning: ", format_args!($($arg)*)) };
}

pub(crate) use {info, warning};
