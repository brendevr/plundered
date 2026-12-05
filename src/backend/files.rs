use std::io::{self, ErrorKind};
use std::path::Path;
use std::time::Duration;

const ATTEMPTS: u32 = 3;
const FIRST_BACKOFF: Duration = Duration::from_millis(150);

pub fn retry<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut backoff = FIRST_BACKOFF;
    let mut attempt = 1;
    loop {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) if attempt >= ATTEMPTS || error.kind() == ErrorKind::NotFound => {
                return Err(error);
            }
            Err(_) => {
                std::thread::sleep(backoff);
                backoff *= 2;
                attempt += 1;
            }
        }
    }
}

pub fn rename(from: &Path, to: &Path) -> Result<(), String> {
    retry(|| std::fs::rename(from, to)).map_err(|error| {
        format!(
            "Could not move {} to {}: {error}",
            from.display(),
            to.display()
        )
    })
}

pub fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    retry(|| std::fs::write(path, bytes))
        .map_err(|error| format!("Could not write {}: {error}", path.display()))
}

pub fn remove_file(path: &Path) -> Result<(), String> {
    ignore_missing(retry(|| std::fs::remove_file(path)))
        .map_err(|error| format!("Could not delete {}: {error}", path.display()))
}

pub fn remove_directory(path: &Path) -> Result<(), String> {
    ignore_missing(retry(|| std::fs::remove_dir_all(path)))
        .map_err(|error| format!("Could not delete {}: {error}", path.display()))
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
