//! The text behind "Copy error report": what is needed to look into a problem, without file
//! names, folders or anything else that says what the user is working on.

use std::collections::BTreeMap;
use std::path::Path;

/// Builds the report. `files` are paths the error may mention.
pub fn build(error: &str, files: &[String], context: &BTreeMap<String, String>, home: Option<&Path>) -> String {
    let mut out = format!("{} {}\n{}\n\nError: {}\n", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"), system(), scrub(error, files, home));
    for (key, value) in context {
        out.push_str(&format!("{key}: {}\n", scrub(value, files, home)));
    }
    out
}

fn scrub(text: &str, files: &[String], home: Option<&Path>) -> String {
    let mut files: Vec<(usize, &str, &str)> = files.iter().enumerate().map(|(i, f)| (i + 1, f.as_str(), f.rsplit(['/', '\\']).next().unwrap_or(f))).collect();
    // Longer names first, as one can be the end of another.
    files.sort_by_key(|(_, _, name)| std::cmp::Reverse(name.len()));
    let mut text = text.to_string();
    let stand_in = |i: usize, name: &str| match Path::new(name).extension() {
        Some(e) => format!("<file {i}>.{}", e.to_string_lossy()),
        None => format!("<file {i}>"),
    };
    for (i, path, _) in files.iter().filter(|(_, p, _)| !p.is_empty()) {
        text = text.replace(path, &stand_in(*i, path));
    }
    for (i, _, name) in files.iter().filter(|(_, _, n)| n.len() > 2) {
        text = text.replace(name, &stand_in(*i, name));
    }
    if let Some(home) = home.map(|h| h.display().to_string()).filter(|h| h.len() > 1) {
        text = text.replace(&home, "~");
    }
    // Names of form fields and other text of the document stand in these quotes.
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some((before, after)) = rest.split_once('“') {
        out.push_str(before);
        out.push_str("“…”");
        rest = after.split_once('”').map_or("", |(_, r)| r);
    }
    out + rest
}

/// System name and version. Starts a small program on macOS and Windows.
fn system() -> String {
    let name = system_name().unwrap_or_else(|| "unknown".into());
    format!("{name} ({} {})", std::env::consts::OS, std::env::consts::ARCH)
}

#[cfg(target_os = "macos")]
fn system_name() -> Option<String> {
    let out = std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().ok()?;
    Some(format!("macOS {}", String::from_utf8_lossy(&out.stdout).trim()))
}

#[cfg(windows)]
fn system_name() -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("cmd.exe").args(["/c", "ver"]).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system_name() -> Option<String> {
    let text = std::fs::read_to_string("/etc/os-release").ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?;
    Some(line.trim_matches('"').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_went_wrong_but_not_on_what() {
        let files = ["/home/jane/Taxes/Jane Doe 2025.pdf".to_string(), "D:\\Clients\\Doe 2025.pdf".to_string()];
        let context = BTreeMap::from([("Pages".to_string(), "12".to_string())]);
        let error = "/home/jane/Taxes/Jane Doe 2025.pdf already exists; Doe 2025.pdf: broken; the field “Diagnosis” in Jane Doe 2025.pdf; /home/jane/.cache/x";
        let text = build(error, &files, &context, Some(Path::new("/home/jane")));
        assert!(text.starts_with(concat!("pdf-anvil ", env!("CARGO_PKG_VERSION"), "\n")));
        assert!(text.contains("Error: <file 1>.pdf already exists; <file 2>.pdf: broken; the field “…” in <file 1>.pdf; ~/.cache/x\nPages: 12\n"), "{text}");
        assert!(!text.contains("jane") && !text.contains("Doe") && !text.contains("Diagnosis"));
        assert!(text.contains(std::env::consts::ARCH));
    }
}
