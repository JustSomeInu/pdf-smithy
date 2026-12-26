//! Word, Excel and PowerPoint files become PDFs through an office program that is already on the
//! computer: Microsoft Office on Windows, Pages, Numbers and Keynote on macOS, LibreOffice
//! everywhere. Only such a program lays them out as their author saw them. Nothing is uploaded.
//!
//! The program gets a copy of the file in a folder of its own, which is deleted afterwards.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use lopdf::Document;
use sha2::{Digest, Sha256};

use crate::error::{ApiError, ApiResult};
use crate::suite;

pub const EXTENSIONS: &[&str] = &["doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp"];
#[cfg(any(windows, target_os = "macos", test))]
const SLIDES: &[&str] = &["ppt", "pptx", "odp"];
#[cfg(any(windows, target_os = "macos", test))]
const TABLES: &[&str] = &["xls", "xlsx", "ods"];
/// Better left to LibreOffice.
#[cfg(any(windows, target_os = "macos"))]
const OPEN_FORMATS: &[&str] = &["odt", "ods", "odp"];
const PATIENCE: Duration = Duration::from_secs(180);
const LIBREOFFICE: &str = "https://www.libreoffice.org/download/";

/// Settings of the LibreOffice that runs here: no macros, and nothing a document links to is
/// fetched from the internet. `DisableActiveContent` must stay off: it leaves out charts.
const PROFILE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="BlockUntrustedRefererLinks" oor:op="fuse"><value>true</value></prop></item>
</oor:items>"#;

/// Word, Excel and PowerPoint: no windows, no macros, no questions. The wrong password makes a locked
/// file fail instead of asking for one. PowerPoint may be in use, so it only ends when empty.
#[cfg(any(windows, test))]
const MICROSOFT: &str = r"
$ErrorActionPreference = 'Stop'
$in = $env:SMITHY_IN; $out = $env:SMITHY_OUT
if ($env:SMITHY_KIND -eq 'tables') {
  try { $app = New-Object -ComObject Excel.Application } catch { exit 3 }
  try {
    $app.Visible = $false; $app.DisplayAlerts = $false; $app.AutomationSecurity = 3
    $doc = $app.Workbooks.Open($in, 0, $true, 5, 'none')
    try { $doc.ExportAsFixedFormat(0, $out) } finally { $doc.Close($false) }
  } finally { $app.Quit() }
} elseif ($env:SMITHY_KIND -eq 'slides') {
  try { $app = New-Object -ComObject PowerPoint.Application } catch { exit 3 }
  try {
    $app.AutomationSecurity = 3
    $doc = $app.Presentations.Open($in, -1, 0, 0)
    try { $doc.SaveAs($out, 32) } finally { $doc.Close() }
  } finally { if ($app.Presentations.Count -eq 0) { $app.Quit() } }
} else {
  try { $app = New-Object -ComObject Word.Application } catch { exit 3 }
  try {
    $app.Visible = $false; $app.DisplayAlerts = 0; $app.AutomationSecurity = 3
    $doc = $app.Documents.Open($in, $false, $true, $false, 'none')
    try { $doc.ExportAsFixedFormat($out, 17) } finally { $doc.Close(0) }
  } finally { $app.Quit(0) }
}
";

/// Pages, Numbers and Keynote. They stay open if they were.
#[cfg(any(target_os = "macos", test))]
fn apple_script(app: &str) -> String {
    format!(
        r#"on run argv
  set source to POSIX file (item 1 of argv)
  set target to POSIX file (item 2 of argv)
  set wasOpen to application "{app}" is running
  with timeout of 170 seconds
    tell application "{app}"
      set doc to open source
      try
        export doc to target as PDF
      on error message number code
        close doc saving no
        if not wasOpen then quit
        error message number code
      end try
      close doc saving no
      if not wasOpen then quit
    end tell
  end timeout
end run"#
    )
}

pub fn is_office(path: &Path) -> bool {
    has_extension(path, EXTENSIONS)
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension().is_some_and(|e| list.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A way to make a PDF.
#[derive(Debug, Clone, PartialEq)]
enum Program {
    /// Command line up to LibreOffice's own arguments, and a folder it may use.
    LibreOffice(Vec<OsString>, PathBuf),
    #[cfg(windows)]
    Microsoft,
    #[cfg(target_os = "macos")]
    Apple(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Trouble {
    NotThere,
    Forbidden,
    Failed,
}

/// The programs to try for a file, best first.
fn programs(path: &Path) -> Vec<Program> {
    let mut all = Vec::new();
    #[cfg(windows)]
    if !has_extension(path, OPEN_FORMATS) {
        all.push(Program::Microsoft);
    }
    all.extend(libreoffice());
    #[cfg(target_os = "macos")]
    if !has_extension(path, OPEN_FORMATS) {
        let name = if has_extension(path, SLIDES) { "Keynote" } else if has_extension(path, TABLES) { "Numbers" } else { "Pages" };
        let places = ["", " Creator Studio"].map(|kind| PathBuf::from(format!("/Applications/{name}{kind}.app")));
        all.extend(places.into_iter().find(|p| p.exists()).map(Program::Apple));
    }
    let _ = path;
    all
}

fn libreoffice() -> Option<Program> {
    let own = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("pdf-anvil");
    let home = dirs::home_dir().unwrap_or_default();
    let plain = |p: PathBuf| p.is_file().then(|| Program::LibreOffice(vec![p.into()], own.clone()));
    if cfg!(target_os = "macos") {
        let app = Path::new("Applications/LibreOffice.app/Contents/MacOS/soffice");
        return [Path::new("/").join(app), home.join(app)].into_iter().find_map(plain);
    }
    if cfg!(windows) {
        let roots = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)", "LOCALAPPDATA"];
        return roots.iter().filter_map(std::env::var_os).find_map(|r| plain(Path::new(&r).join("LibreOffice/program/soffice.com")));
    }
    let on_path = |name: &str| std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(name)).find(|p| p.is_file());
    let found = on_path("soffice").or_else(|| on_path("libreoffice"));
    // A snap sees neither hidden folders nor /tmp, only its own.
    if let Some(p) = found.filter(|p| !p.starts_with("/snap")) {
        return plain(p);
    }
    let snap = PathBuf::from("/snap/bin/libreoffice");
    if snap.exists() {
        return Some(Program::LibreOffice(vec![snap.into()], home.join("snap/libreoffice/common")));
    }
    let opt = std::fs::read_dir("/opt").into_iter().flatten().flatten().map(|d| d.path().join("program/soffice"));
    if let Some(p) = opt.filter(|p| p.to_string_lossy().contains("libreoffice")).max().and_then(plain) {
        return Some(p);
    }
    let id = "org.libreoffice.LibreOffice";
    let installed = [PathBuf::from("/var/lib/flatpak"), home.join(".local/share/flatpak")].iter().any(|d| d.join("app").join(id).exists());
    installed.then(|| Program::LibreOffice(["flatpak", "run", id].map(OsString::from).into(), own))
}

/// A folder of its own for one conversion, deleted at the end.
struct Workshop(PathBuf);

impl Workshop {
    fn new(base: &Path) -> std::io::Result<Self> {
        let dir = base.join(format!("office-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self(dir))
    }
}

impl Drop for Workshop {
    fn drop(&mut self) {
        // On Windows a program that is just ending may still hold a file.
        for _ in 0..10 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// The PDF of a Word, Excel or PowerPoint file.
pub fn to_pdf(path: &Path) -> ApiResult<Vec<u8>> {
    // One at a time: these programs are large, and most exist only once.
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let bytes = std::fs::read(path)?;
    let mut worst = Trouble::NotThere;
    for program in programs(path) {
        match convert(&program, &bytes, &extension, PATIENCE) {
            Ok(pdf) => return Ok(pdf),
            Err(Trouble::NotThere) => {}
            Err(trouble) => worst = trouble,
        }
    }
    Err(match worst {
        Trouble::NotThere => ApiError::with_code("Word, Excel and PowerPoint files need an office program on this computer", "office_missing"),
        Trouble::Forbidden => ApiError::new("macOS does not let PDF Smithy use Pages, Numbers or Keynote. Allow it in System Settings › Privacy & Security › Automation"),
        Trouble::Failed => ApiError::new("This file could not be turned into a PDF. It may be damaged or protected with a password"),
    })
}

fn convert(program: &Program, bytes: &[u8], extension: &str, patience: Duration) -> Result<Vec<u8>, Trouble> {
    let base = match program {
        Program::LibreOffice(_, base) => base.clone(),
        #[cfg(any(windows, target_os = "macos"))]
        _ => dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("pdf-anvil"),
    };
    let failed = |_| Trouble::Failed;
    let shop = Workshop::new(&base).map_err(failed)?;
    let (source, target, log) = (shop.0.join(format!("document.{extension}")), shop.0.join("document.pdf"), shop.0.join("log.txt"));
    std::fs::write(&source, bytes).map_err(failed)?;
    let mut cmd = command(program, &shop.0, &source, &target).map_err(failed)?;
    suite::own_libraries_out(&mut cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(std::fs::File::create(&log).map_err(failed)?);
    let code = run(cmd, patience)?;
    let pdf = std::fs::read(&target).ok().filter(|b| b.starts_with(b"%PDF"));
    match (pdf, code) {
        (Some(pdf), _) => Ok(pdf),
        #[cfg(windows)]
        (None, Some(3)) if *program == Program::Microsoft => Err(Trouble::NotThere),
        // "Not authorized to send Apple events"
        _ if std::fs::read(&log).is_ok_and(|l| String::from_utf8_lossy(&l).contains("-1743")) => Err(Trouble::Forbidden),
        _ => Err(Trouble::Failed),
    }
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_variables))]
fn command(program: &Program, shop: &Path, source: &Path, target: &Path) -> std::io::Result<Command> {
    Ok(match program {
        Program::LibreOffice(start, _) => {
            let profile = shop.join("profile");
            std::fs::create_dir_all(profile.join("user"))?;
            std::fs::write(profile.join("user/registrymodifications.xcu"), PROFILE)?;
            let address = tauri::Url::from_file_path(&profile).map_err(|_| std::io::Error::other("no address"))?;
            let mut cmd = Command::new(&start[0]);
            cmd.args(&start[1..]).arg(format!("-env:UserInstallation={address}"));
            cmd.args(["--headless", "--norestore", "--nologo", "--convert-to", "pdf", "--outdir"]).arg(shop).arg(source);
            cmd
        }
        #[cfg(windows)]
        Program::Microsoft => {
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", MICROSOFT]).env("SMITHY_IN", source).env("SMITHY_OUT", target);
            cmd.env("SMITHY_KIND", if has_extension(source, SLIDES) { "slides" } else if has_extension(source, TABLES) { "tables" } else { "text" });
            cmd
        }
        #[cfg(target_os = "macos")]
        Program::Apple(app) => {
            let mut cmd = Command::new("/usr/bin/osascript");
            cmd.arg("-e").arg(apple_script(&app.to_string_lossy())).arg(source).arg(target);
            cmd
        }
    })
}

/// Waits for the program, and ends it with all it has started when it takes too long.
fn run(mut cmd: Command, patience: Duration) -> Result<Option<i32>, Trouble> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // no console window
    let mut child = cmd.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { Trouble::NotThere } else { Trouble::Failed })?;
    let end = Instant::now() + patience;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.code()),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                stop(&mut child);
                return Err(Trouble::Failed);
            }
        }
    }
}

fn stop(child: &mut Child) {
    let id = child.id();
    let mut all = if cfg!(windows) {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &id.to_string()]);
        c
    } else {
        let mut c = Command::new("/bin/kill");
        c.args(["-KILL", "--", &format!("-{id}")]);
        c
    };
    let _ = all.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = child.kill();
    let _ = child.wait();
}

/// What the pages look like, as far as their contents tell. Another version of the office
/// program or other fonts can move the text, and then a box drawn before covers something else.
pub fn fingerprint(doc: &Document) -> String {
    let mut hash = Sha256::new();
    for (_, id) in doc.get_pages() {
        hash.update(doc.get_page_content(id));
        hash.update(b"\0page\0");
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Where LibreOffice can be had, in the browser.
pub fn open_download_page() {
    let mut cmd = if cfg!(target_os = "macos") {
        Command::new("/usr/bin/open")
    } else if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new("xdg-open")
    };
    cmd.arg(LIBREOFFICE).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    suite::own_libraries_out(&mut cmd);
    if let Ok(mut child) = cmd.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_files_are_known_by_name() {
        assert!(["a.docx", "B.DOC", "c.pptx", "d.odp", "e.rtf", "f.xlsx"].iter().all(|n| is_office(Path::new(n))));
        assert!(["a.pdf", "b.csv", "docx", "c.png"].iter().all(|n| !is_office(Path::new(n))));
        assert!(EXTENSIONS.iter().all(|e| crate::desktop::OPENS.contains(e)), "the Hub and \"open with\" offer them");
        assert!(SLIDES.iter().chain(TABLES).all(|e| EXTENSIONS.contains(e)));
    }

    #[test]
    fn scripts_name_what_they_get() {
        let script = apple_script("/Applications/Pages.app");
        assert!(script.contains(r#"tell application "/Applications/Pages.app""#) && !script.contains("{app}"));
        assert!(["SMITHY_IN", "SMITHY_OUT", "SMITHY_KIND"].iter().all(|v| MICROSOFT.contains(v)));
        assert!(!MICROSOFT.contains('"'), "it is one argument of a command line");
    }

    /// A program that stands in for LibreOffice. It gets the folder as argument 7 and the file as 8.
    #[cfg(unix)]
    fn stand_in(dir: &Path, script: &str) -> Program {
        Program::LibreOffice(["/bin/sh", "-c", script, "soffice"].map(OsString::from).into(), dir.to_path_buf())
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let left = || std::fs::read_dir(dir.path()).unwrap().count();
        let wait = Duration::from_secs(20);
        let good = stand_in(dir.path(), r#"for last; do :; done; { printf '%%PDF-'; cat "$last"; } > "${last%.*}.pdf""#);
        assert_eq!(convert(&good, b"text", "docx", wait).unwrap(), b"%PDF-text");
        assert_eq!(convert(&stand_in(dir.path(), "exit 0"), b"x", "docx", wait), Err(Trouble::Failed), "it said nothing");
        assert_eq!(convert(&stand_in(dir.path(), "echo 'error (-1743)' >&2; exit 1"), b"x", "docx", wait), Err(Trouble::Forbidden));
        assert_eq!(convert(&Program::LibreOffice(vec!["/not/there".into()], dir.path().into()), b"x", "docx", wait), Err(Trouble::NotThere));
        let began = Instant::now();
        let slow = stand_in(dir.path(), "sleep 60 & wait");
        assert_eq!(convert(&slow, b"x", "docx", Duration::from_millis(300)), Err(Trouble::Failed));
        assert!(began.elapsed() < Duration::from_secs(10));
        assert_eq!(left(), 0);
    }

    #[test]
    fn other_pages_have_another_fingerprint() {
        let doc = |text: &str| crate::pdf::testutil::text_pdf(&[text]);
        assert_eq!(fingerprint(&doc("one")), fingerprint(&doc("one")));
        assert_ne!(fingerprint(&doc("one")), fingerprint(&doc("two")));
    }

    /// Needs LibreOffice: `cargo test -- --ignored office`.
    #[test]
    #[ignore = "runs the installed LibreOffice"]
    fn office_files_become_pdfs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Brief & Größe 1.rtf");
        std::fs::write(&file, r"{\rtf1\ansi\paperw11906\paperh16838 First page with \u228?\page Second page}").unwrap();
        let (one, two) = (to_pdf(&file).unwrap(), to_pdf(&file).unwrap());
        let [one, two] = [one, two].map(|b| Document::load_mem(&b).unwrap());
        assert_eq!(one.get_pages().len(), 2);
        assert_eq!(fingerprint(&one), fingerprint(&two), "the same file gives the same pages");
        assert!(one.extract_text(&[1]).unwrap().contains("First page with ä"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing next to the original");
        std::fs::remove_file(&file).unwrap();
        let table = dir.path().join("Table.xls");
        let xml = r#"<?xml version="1.0"?><?mso-application progid="Excel.Sheet"?><Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet" xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet"><Worksheet ss:Name="A"><Table><Row><Cell><Data ss:Type="Number">20</Data></Cell><Cell ss:Formula="=RC[-1]*2+1"><Data ss:Type="Number">41</Data></Cell></Row></Table></Worksheet></Workbook>"#;
        std::fs::write(&table, xml).unwrap();
        assert!(Document::load_mem(&to_pdf(&table).unwrap()).unwrap().extract_text(&[1]).unwrap().contains("41"));
        let broken = dir.path().join("broken.docx");
        std::fs::write(&broken, b"PK\x03\x04 not a document").unwrap();
        assert!(to_pdf(&broken).unwrap_err().message.contains("damaged"));
    }
}
