//! ValPrinter app: Tauri shell around `valprinter-core`, with one backend per platform.

mod commands;
mod files;
mod history;
mod jobs;
mod platform;
mod scans;

#[cfg(windows)]
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();

    // First of all plugins, as it asks. "Open with ValPrinter" starts the program again; the
    // running one takes the file over and comes to the front.
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(
        |app, arguments, folder| {
            app.state::<platform::Incoming>()
                .put(arguments, folder.as_ref());
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
                let _ = window.eval("window.dispatchEvent(new Event('valprinter-file'))");
            }
        },
    ));

    let builder = builder
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_valprinter_usb::init());

    // Desktop updates come from GitHub Releases (latest.json); Android checks the same file
    // and offers the new APK (milestone M4).
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    // The file this start of the program should open.
    #[cfg(windows)]
    let builder = {
        let incoming = platform::Incoming::default();
        incoming.put(
            std::env::args(),
            &std::env::current_dir().unwrap_or_default(),
        );
        builder.manage(incoming)
    };

    builder
        .manage(files::Files::default())
        .manage(jobs::Control::default())
        .manage(scans::Scans::default())
        .invoke_handler(tauri::generate_handler![
            commands::printer_status,
            commands::request_usb_permission,
            commands::print_test_page,
            commands::job_progress,
            commands::job_cancel,
            commands::file_start,
            commands::file_add,
            commands::file_open,
            commands::file_close,
            commands::file_preview,
            commands::file_incoming,
            commands::print_file,
            commands::scan_page,
            commands::scan_preview,
            commands::scan_remove,
            commands::scan_clear,
            commands::scan_save,
            commands::scan_print,
            commands::card_scan,
            commands::card_turn,
            commands::card_clear,
            commands::card_copy,
            commands::copy,
            commands::history,
            commands::history_clear,
            commands::history_file,
            commands::history_open,
            commands::app_info,
            commands::open_scan_folder,
            commands::open_releases,
            commands::read_log,
        ])
        .run(tauri::generate_context!())
        .expect("ValPrinter gagal dijalankan");
}
