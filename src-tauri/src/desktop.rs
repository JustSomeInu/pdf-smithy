//! The app on the desktop: where its window comes back, files opened with it from the file
//! manager, and showing a finished file in the file manager.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_window_state::StateFlags;

use crate::error::{ApiError, ApiResult};

/// Files "Open with", the command line and the Dock accept; the same as a drop does.
pub const OPENS: &[&str] = &["pdf", "jpg", "jpeg", "png", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp"];

/// What is remembered about the window. Whether it was visible is left out on purpose.
pub fn remembered() -> StateFlags {
    StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED
}

/// Files waiting for the frontend to ask for them.
#[derive(Default)]
pub struct Opened(Mutex<Vec<PathBuf>>);

/// Hands files to the window, at once or as soon as it is ready.
pub fn open_files(app: &AppHandle, files: Vec<PathBuf>) {
    if files.is_empty() {
        return;
    }
    app.state::<Opened>().0.lock().unwrap().extend(files);
    let _ = app.emit("app://opened", ());
}

/// The files opened since the last call.
#[tauri::command]
pub fn take_opened(opened: tauri::State<'_, Opened>) -> Vec<String> {
    opened.0.lock().unwrap().drain(..).map(|p| p.display().to_string()).collect()
}

pub fn to_front(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// Where a remembered window goes: not smaller than `min` and with a title bar that can be
/// grabbed on one of the `screens`. `None` as position means the middle of the main screen.
pub fn fit(window: Area, min: (u32, u32), screens: &[Area]) -> (Option<(i32, i32)>, (u32, u32)) {
    let size = (window.w.max(min.0), window.h.max(min.1));
    let (left, right) = (window.x as i64, window.x as i64 + size.0 as i64);
    let reachable = screens.iter().any(|s| {
        let (sx, sy) = (s.x as i64, s.y as i64);
        let across = right.min(sx + s.w as i64) - left.max(sx);
        let y = window.y as i64;
        across >= 120 && y >= sy - 10 && y <= sy + s.h as i64 - 40
    });
    (reachable.then_some((window.x, window.y)), size)
}

/// Shows the window once its remembered place has been checked.
pub fn show_window(window: &WebviewWindow, min: (f64, f64)) {
    if let Err(e) = place(window, min) {
        eprintln!("[pdf-anvil] could not check the window's place: {e}");
    }
    let _ = window.show();
}

fn place(window: &WebviewWindow, min: (f64, f64)) -> tauri::Result<()> {
    if window.is_maximized()? {
        return Ok(());
    }
    let (pos, size, scale) = (window.outer_position()?, window.inner_size()?, window.scale_factor()?);
    let screens: Vec<Area> = window
        .available_monitors()?
        .iter()
        .map(|m| Area { x: m.position().x, y: m.position().y, w: m.size().width, h: m.size().height })
        .collect();
    let now = Area { x: pos.x, y: pos.y, w: size.width, h: size.height };
    let (at, (w, h)) = fit(now, ((min.0 * scale) as u32, (min.1 * scale) as u32), &screens);
    if (w, h) != (now.w, now.h) {
        window.set_size(tauri::PhysicalSize::new(w, h))?;
    }
    if at.is_none() && !screens.is_empty() {
        window.center()?;
    }
    Ok(())
}

/// Opens the file manager with `path` selected.
pub fn reveal(path: &Path) -> ApiResult<()> {
    if !path.exists() {
        return Err(ApiError::new(format!("{} is no longer there", path.display())));
    }
    if show_in_file_manager(path) {
        Ok(())
    } else {
        Err(ApiError::new("The folder could not be opened"))
    }
}

#[cfg(target_os = "macos")]
fn show_in_file_manager(path: &Path) -> bool {
    run(Command::new("/usr/bin/open").arg("-R").arg(path))
}

#[cfg(windows)]
fn show_in_file_manager(path: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    // explorer wants `/select,"C:\a b\c.pdf"` as it stands, and exits with 1 even on success.
    Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn().is_ok()
}

#[cfg(not(any(target_os = "macos", windows)))]
fn show_in_file_manager(path: &Path) -> bool {
    // This interface selects the file (Dolphin, Nautilus, Nemo, Thunar, …).
    let mut select = Command::new("dbus-send");
    select.args(["--session", "--print-reply", "--reply-timeout=3000", "--dest=org.freedesktop.FileManager1", "--type=method_call"]);
    select.args(["/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems", &format!("array:string:{}", file_uri(path)), "string:"]);
    let mut folder = Command::new("xdg-open");
    folder.arg(path.parent().unwrap_or(path));
    run(&mut select) || run(&mut folder)
}

#[cfg(not(windows))]
fn run(cmd: &mut Command) -> bool {
    // An AppImage points library paths at its own files, which other programs must not use.
    if let Some(own) = std::env::var_os("APPDIR").filter(|d| !d.is_empty()) {
        let own = own.to_string_lossy().to_string();
        for (key, _) in std::env::vars_os().filter(|(_, v)| v.to_string_lossy().contains(&own)) {
            if key != "PATH" {
                cmd.env_remove(key);
            }
        }
    }
    use std::process::Stdio;
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// `file://` address with everything but unreserved characters and `/` percent-encoded.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for b in path.as_os_str().as_encoded_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => uri.push(*b as char),
            _ => uri.push_str(&format!("%{b:02X}")),
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area { x: 0, y: 0, w: 1920, h: 1080 };

    #[test]
    fn windows_come_back_where_they_can_be_grabbed() {
        let min = (980, 640);
        let at = |x, y| fit(Area { x, y, w: 1200, h: 800 }, min, &[SCREEN]).0;
        assert_eq!(at(300, 100), Some((300, 100)));
        assert_eq!(at(-900, 100), Some((-900, 100)), "partly outside is the user's choice");
        assert_eq!(at(2000, 100), None, "on a screen that is gone");
        assert_eq!(at(-1150, 100), None, "only a sliver is left");
        assert_eq!(at(300, 1070), None, "the title bar is below the screen");
        assert_eq!(at(300, -400), None, "the title bar is above the screen");
        let second = Area { x: 1920, ..SCREEN };
        assert_eq!(fit(Area { x: 2000, y: 100, w: 1200, h: 800 }, min, &[SCREEN, second]).0, Some((2000, 100)));
    }

    #[test]
    fn windows_never_come_back_below_their_minimum() {
        assert_eq!(fit(Area { x: 0, y: 0, w: 300, h: 2000 }, (980, 640), &[SCREEN]).1, (980, 2000));
    }

    #[test]
    fn file_uris() {
        assert_eq!(file_uri(Path::new("/home/u/A b, [x].pdf")), "file:///home/u/A%20b%2C%20%5Bx%5D.pdf");
    }

    /// `window` in tauri.conf.json must stay hidden until `show_window`, or it jumps at start.
    #[test]
    fn the_window_and_the_file_types_are_configured() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let window = &conf["app"]["windows"][0];
        assert_eq!((window["visible"].as_bool(), window["minWidth"].as_f64(), window["minHeight"].as_f64()), (Some(false), Some(crate::MIN_SIZE.0), Some(crate::MIN_SIZE.1)));
        let types = &conf["bundle"]["fileAssociations"];
        assert_eq!((types[0]["ext"][0].as_str(), types[0]["rank"].as_str(), types.as_array().unwrap().len()), (Some("pdf"), Some("Alternate"), 1));
    }
}
