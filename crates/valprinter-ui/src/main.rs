//! ValPrinter UI. Runs inside the Tauri webview and talks to the Rust backend through
//! `invoke`; opened in a plain browser it shows a preview without a printer.

mod app;
mod print;
mod tauri;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
