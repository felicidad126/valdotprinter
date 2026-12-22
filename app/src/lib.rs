//! ValPrinter app: Tauri shell around `valprinter-core`, with one backend per platform.

mod commands;
mod files;
mod jobs;
mod platform;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .build(),
        )
        .plugin(tauri_plugin_valprinter_usb::init());

    // Desktop updates come from GitHub Releases (latest.json); Android checks the same file
    // and offers the new APK (milestone M4).
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .manage(files::Files::default())
        .invoke_handler(tauri::generate_handler![
            commands::printer_status,
            commands::request_usb_permission,
            commands::print_test_page,
            commands::file_start,
            commands::file_add,
            commands::file_open,
            commands::file_close,
            commands::file_preview,
            commands::print_file,
            commands::scan,
            commands::copy,
        ])
        .run(tauri::generate_context!())
        .expect("ValPrinter gagal dijalankan");
}
