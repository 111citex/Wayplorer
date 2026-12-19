//! Opening a file with the app the system has for it.

use std::{io, path::Path, process::Stdio};

/// Opens `path` with its default app, through `xdg-open`, without waiting for it. The app's
/// process is reaped on a thread of its own so it never lingers as a zombie.
pub fn open_with_default_app(path: &Path) -> io::Result<()> {
    let mut child = std::process::Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::Builder::new()
        .name("wayplorer-open".into())
        .spawn(move || {
            child.wait().ok();
        })?;
    Ok(())
}
