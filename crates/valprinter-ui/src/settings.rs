//! The printer's state in full, and the app itself.

use leptos::prelude::*;
use leptos::task::spawn_local;
use valprinter_core::device::PrinterStatus;
use wasm_bindgen_futures::JsFuture;

use crate::app::{App, Head, Notice, Outcome, Tab, WhenReady, connection};
use crate::icons::Icon;
use crate::print::print_test_page;
use crate::tauri::{self, NoArgs};

async fn copy_text(text: &str) -> Result<(), String> {
    let clipboard = window().navigator().clipboard();
    JsFuture::from(clipboard.write_text(text))
        .await
        .map(|_| ())
        .map_err(|_| "tidak bisa menyalin ke clipboard".into())
}

/// Copies what went wrong together with the end of the log.
pub fn copy_details(problem: String, copied: RwSignal<bool>) {
    spawn_local(async move {
        let log = tauri::invoke::<String>("read_log", &NoArgs {})
            .await
            .unwrap_or_else(|err| err);
        copied.set(copy_text(&format!("{problem}\n\n{log}")).await.is_ok());
    });
}

/// Runs a command that only opens something, and says so if it cannot.
fn ask(app: App, command: &'static str) {
    spawn_local(async move {
        if let Err(text) = tauri::invoke::<()>(command, &NoArgs {}).await {
            app.notice.set(Some(problem(text)));
        }
    });
}

fn problem(text: String) -> Notice {
    Notice {
        tab: Tab::Settings,
        good: false,
        text,
        open: None,
    }
}

#[component]
pub fn SettingsPage() -> impl IntoView {
    let app = App::get();
    let copied = RwSignal::new(false);
    let copy_log = move |_| {
        spawn_local(async move {
            let log = tauri::invoke::<String>("read_log", &NoArgs {}).await;
            let result = match log {
                Ok(log) => copy_text(&log).await,
                Err(err) => Err(err),
            };
            copied.set(result.is_ok());
            app.notice.set(result.err().map(problem));
        });
    };
    let android = move || app.info.with(|i| i.as_ref().is_some_and(|i| i.android));

    view! {
        <section class="stage wide">
            <Head title="Pengaturan" subtitle="Printer dan aplikasi" />
            <div class="canvas plain scroll settings">
                <section class="card">
                    <PrinterCard />
                    <Outcome tab=Tab::Settings />
                    <WhenReady>
                        <div class="pair">
                            <button type="button" class="secondary" disabled=move || app.is_busy() on:click=move |_| print_test_page(app, Tab::Settings)>
                                {move || if app.is_busy() { "Mencetak…" } else { "Cetak halaman uji" }}
                            </button>
                            <button type="button" class="secondary" on:click=move |_| app.tab.set(Tab::Scan)>"Coba scan"</button>
                        </div>
                    </WhenReady>
                    <div class="line">
                        <small>"Dicek otomatis tiap 5 detik"</small>
                        <button type="button" class="link" on:click=move |_| app.check()>{Icon::Refresh.view()}"Periksa"</button>
                    </div>
                </section>
                <section class="rows">
                    <div class="line">
                        <span>
                            "Folder hasil scan"
                            <small>{move || app.info.with(|i| i.as_ref().map(|i| i.scan_folder.clone()))}</small>
                        </span>
                        {move || (!android()).then(|| view! {
                            <button type="button" class="secondary" on:click=move |_| ask(app, "open_scan_folder")>"Buka"</button>
                        })}
                    </div>
                    <div class="line">
                        <span>
                            {move || app.info.with(|i| format!("Versi {}", i.as_ref().map_or("-", |i| &i.version)))}
                            <small>"Versi baru diunduh dari GitHub"</small>
                        </span>
                        <button type="button" class="secondary" on:click=move |_| ask(app, "open_releases")>"Lihat rilis"</button>
                    </div>
                    <div class="line">
                        <span>
                            "Catatan masalah"
                            <small>"Untuk dikirim saat ada error"</small>
                        </span>
                        <button type="button" class="secondary" on:click=copy_log>
                            {move || if copied.get() { "Tersalin" } else { "Salin log" }}
                        </button>
                    </div>
                    <div class="line">
                        <span>
                            "File yang dicetak"
                            <small>"20 file terakhir disimpan di perangkat ini supaya bisa dicetak lagi. Hapus lewat Riwayat."</small>
                        </span>
                    </div>
                </section>
                <p class="hint">"File diproses di perangkat ini dan tidak dikirim ke mana pun."</p>
            </div>
        </section>
    }
}

#[component]
fn PrinterCard() -> impl IntoView {
    let app = App::get();
    move || {
        app.status.with(|status| {
            let ready = match status {
                Some(Ok(ready @ PrinterStatus::Ready { .. })) => Some(ready),
                _ => None,
            };
            let through = ready.and_then(connection);
            let line = match ready {
                Some(PrinterStatus::Ready { detail, .. }) => {
                    detail.clone().unwrap_or_else(|| "Tersambung lewat kabel USB".into())
                }
                _ => "Belum tersambung".into(),
            };
            let scan = match ready {
                Some(PrinterStatus::Ready { scan, .. }) => *scan,
                _ => false,
            };
            let scan_problem = match ready {
                Some(PrinterStatus::Ready { scan_problem, .. }) => scan_problem.clone(),
                _ => None,
            };
            let state = |good: bool| {
                let (tone, dot, text) = if good {
                    ("good", "dot ok", "Siap")
                } else {
                    ("bad", "dot bad", "Belum siap")
                };
                view! { <span class=format!("state {tone}")><i class=dot></i>{text}</span> }
            };
            view! {
                <div class="printer">
                    <svg viewBox="0 0 88 76" aria-hidden="true">
                        <path d="M18 28l6-24h40l6 24z" fill="#fff" stroke="#c9c6bc" stroke-width="1.6" />
                        <rect x="3" y="25" width="82" height="30" rx="7" fill="#3a3e48" />
                        <rect x="3" y="25" width="82" height="9" rx="4.5" fill="#4b505c" />
                        <circle cx="75" cy="42" r="2.4" fill="#7bd3a2" />
                        <path d="M20 47h48l5 26H15z" fill="#fff" stroke="#c9c6bc" stroke-width="1.6" />
                    </svg>
                    <div>
                        <h2>"HP DeskJet Ink Advantage 2335"</h2>
                        <small>{line}</small>
                    </div>
                </div>
                <div class="line">
                    <span>"Cetak"<small>{through.map(|(print, _)| print)}</small></span>
                    {state(ready.is_some())}
                </div>
                <div class="line">
                    <span>"Scan"<small>{scan_problem.or(through.map(|(_, scan)| scan.to_string()))}</small></span>
                    {state(scan)}
                </div>
            }
        })
    }
}
