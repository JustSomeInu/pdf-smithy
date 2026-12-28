//! PDF Smithy: Tauri v2 backend.
//!
//! An offline PDF assembler, compressor, redactor and OCR utility. All PDF work runs
//! in-process (pdfium for rendering, lopdf for structure, ocrs for OCR). Only Word, Excel
//! and PowerPoint files go through an office program of the computer (`office.rs`).

mod choices;
mod commands;
mod desktop;
mod error;
mod office;
pub mod pdf;
mod project;
mod report;
#[allow(dead_code)]
mod suite;
mod update;

use std::path::Path;

use tauri::Manager;

/// Smallest window, as in tauri.conf.json.
const MIN_SIZE: (f64, f64) = (980.0, 640.0);

pub fn run() {
    let app = tauri::Builder::default()
        // First, so a second copy hands over its files and ends before it does anything else.
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            desktop::to_front(app);
            desktop::open_files(app, suite::files_from_args(args.iter().skip(1), Path::new(&cwd), desktop::OPENS));
        }))
        .plugin(tauri_plugin_window_state::Builder::new().with_state_flags(desktop::remembered()).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri::plugin::Builder::<tauri::Wry>::new("language").js_init_script(suite::language_script(commands::suite_dir())).build())
        .plugin(tauri::plugin::Builder::<tauri::Wry>::new("choices").js_init_script(choices::script(choices::file())).build())
        .manage(commands::AppState::default())
        .manage(desktop::Opened::default())
        .setup(|app| {
            let resource_dir = app.path().resource_dir().ok();
            if !pdf::renderer::init(resource_dir.as_deref()) {
                if let Err(e) = pdf::renderer::pdfium() {
                    eprintln!("[pdf-anvil] WARNING: {e}");
                }
            }
            if let Err(e) = project::start() {
                eprintln!("[pdf-anvil] unfinished work: {e}");
            }
            if let Some(dir) = commands::suite_dir().filter(|_| !cfg!(debug_assertions)) {
                let _ = suite::register(&dir, commands::APP_ID, "PDF Smithy", env!("CARGO_PKG_VERSION"), desktop::OPENS); // so that Smithy Hub finds it
            }
            let cwd = std::env::current_dir().unwrap_or_default();
            desktop::open_files(app.handle(), suite::files_from_args(std::env::args_os().skip(1), &cwd, desktop::OPENS));
            if let Some(window) = app.get_webview_window("main") {
                desktop::show_window(&window, MIN_SIZE);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::newer_version,
            commands::open_download_page,
            commands::open_office_page,
            commands::engine_status,
            commands::open_files,
            commands::add_blank_page,
            commands::relayout_pictures,
            commands::cancel_thumbnails,
            commands::clear_workspace,
            commands::close_source,
            commands::render_page,
            commands::get_metadata,
            commands::suggest_output_path,
            commands::download_ocr_models,
            commands::ocr_page,
            commands::find_text,
            commands::open_compared,
            commands::compare_pdfs,
            commands::cancel_compare,
            commands::close_compared,
            commands::save_comparison,
            commands::reveal_comparison,
            commands::list_fields,
            commands::render_filled_page,
            commands::import_signature,
            commands::unsupported_chars,
            commands::export_pdf,
            commands::export_pictures,
            commands::export_many,
            commands::picture_targets,
            commands::send_pictures,
            commands::cancel_export,
            commands::path_exists,
            commands::save_unfinished,
            commands::find_unfinished,
            commands::discard_unfinished,
            commands::save_project,
            commands::open_project,
            commands::reveal_output,
            commands::sleep_now,
            choices::save_choices,
            commands::error_report,
            desktop::take_opened,
        ])
        .build(tauri::generate_context!())
        .expect("error while starting pdf-anvil");
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    app.run(|app, event| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Opened { urls } = event {
            let files = urls.iter().filter_map(|u| u.to_file_path().ok()).collect::<Vec<_>>();
            desktop::open_files(app, suite::files_from_args(files, Path::new("/"), desktop::OPENS));
        }
    });
}
