//! ValPrinter UI. Runs inside the Tauri webview and talks to the Rust backend through
//! `invoke`; opened in a plain browser it shows a preview without a printer.

mod app;
mod copy;
mod fields;
mod history;
mod icons;
mod print;
mod scan;
mod settings;
mod tauri;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::Shell);
}
