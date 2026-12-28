//! `config.json`: a copy of the choices the page keeps in the browser storage, which other
//! programs can't read. Smithy Hub backs it up and restores it (`src/lib/saved.ts`).

use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::error::{ApiError, ApiResult};
use crate::project;

pub fn file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("pdf-anvil").join("config.json"))
}

/// Hands the file to the page before its own scripts run. `null` if there is none.
pub fn script(file: Option<PathBuf>) -> String {
    let saved = file.and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice::<Map<String, Value>>(&b).ok());
    format!("window.SMITHY_SAVED = {};", serde_json::to_string(&saved).unwrap_or_else(|_| "null".into()))
}

/// Not `async`, so that quick changes are written in their order.
#[tauri::command]
pub fn save_choices(choices: Map<String, Value>) -> ApiResult<()> {
    let file = file().ok_or_else(|| ApiError::new("The app's data folder was not found"))?;
    project::write(&file, &choices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_gets_what_is_in_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("pdf-anvil/config.json");
        assert_eq!(script(Some(file.clone())), "window.SMITHY_SAVED = null;");
        assert_eq!(script(None), "window.SMITHY_SAVED = null;");
        let choices: Map<String, Value> = serde_json::from_str(r#"{"mode":"advanced\"; alert(1)"}"#).unwrap();
        project::write(&file, &choices).unwrap();
        assert_eq!(script(Some(file.clone())), r#"window.SMITHY_SAVED = {"mode":"advanced\"; alert(1)"};"#);
        std::fs::write(&file, "[1]").unwrap();
        assert_eq!(script(Some(file)), "window.SMITHY_SAVED = null;");
    }
}
