//! The window: menu, printer status, and what all tabs share.

use std::future::Future;
use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use valprinter_core::device::{Connection, PrinterStatus};
use valprinter_core::job::{AppInfo, History, JobOutcome, Progress, Task};

use crate::history::HistoryPage;
use crate::icons::Icon;
use crate::print::{PrintPage, PrintState};
use crate::scan::{CopyPage, ScanPage};
use crate::settings::SettingsPage;
use crate::tauri::{self, NoArgs};

/// How often the app looks at the printer again, so plugging the cable in or out shows up by
/// itself.
const STATUS_INTERVAL: Duration = Duration::from_secs(5);
/// How often a running job reports its pages.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Print,
    Scan,
    Copy,
    History,
    Settings,
}

const TABS: [(Tab, Icon, &str); 5] = [
    (Tab::Print, Icon::Print, "Cetak"),
    (Tab::Scan, Icon::Scan, "Scan"),
    (Tab::Copy, Icon::Copy, "Copy"),
    (Tab::History, Icon::History, "Riwayat"),
    (Tab::Settings, Icon::Settings, "Pengaturan"),
];

/// How a job ended, shown on the tab it belongs to.
#[derive(Clone, PartialEq, Eq)]
pub struct Notice {
    pub tab: Tab,
    pub good: bool,
    pub text: String,
    /// History line whose file can be opened.
    pub open: Option<u64>,
}

type Status = Option<Result<PrinterStatus, String>>;

/// What every tab needs. Signals inside, so copies all show the same.
#[derive(Clone, Copy)]
pub struct App {
    pub tab: RwSignal<Tab>,
    pub status: RwSignal<Status>,
    pub running: RwSignal<Option<Task>>,
    pub progress: RwSignal<Progress>,
    pub cancelling: RwSignal<bool>,
    pub notice: RwSignal<Option<Notice>>,
    pub history: RwSignal<History>,
    pub info: RwSignal<Option<AppInfo>>,
    pub print: PrintState,
    checking: StoredValue<bool>,
}

impl App {
    fn new() -> Self {
        Self {
            tab: RwSignal::new(Tab::Print),
            status: RwSignal::new(None),
            running: RwSignal::new(None),
            progress: RwSignal::new(Progress::default()),
            cancelling: RwSignal::new(false),
            notice: RwSignal::new(None),
            history: RwSignal::new(History::default()),
            info: RwSignal::new(None),
            print: PrintState::new(),
            checking: StoredValue::new(false),
        }
    }

    pub fn get() -> Self {
        expect_context()
    }

    pub fn is_busy(self) -> bool {
        self.running.get().is_some()
    }

    /// Looks at the printer again.
    pub fn check(self) {
        if self.checking.get_value() {
            return;
        }
        self.checking.set_value(true);
        spawn_local(async move {
            let result = tauri::invoke::<PrinterStatus>("printer_status", &NoArgs {}).await;
            self.checking.set_value(false);
            // Redrawing what has not changed would make it flicker on every check.
            if self.status.get_untracked().as_ref() != Some(&result) {
                self.status.set(Some(result));
            }
        });
    }

    pub fn ask_permission(self) {
        spawn_local(async move {
            let _ = tauri::invoke::<bool>("request_usb_permission", &NoArgs {}).await;
            self.check();
        });
    }

    pub async fn load_history(self) {
        if let Ok(history) = tauri::invoke::<History>("history", &NoArgs {}).await {
            self.history.set(history);
        }
    }

    /// Runs one job at a time. `job` does its work and says what to show at the end.
    pub fn run(self, task: Task, job: impl Future<Output = Option<Notice>> + 'static) {
        if self.running.get_untracked().is_some() {
            return;
        }
        self.running.set(Some(task));
        self.progress.set(Progress::default());
        self.cancelling.set(false);
        self.notice.set(None);
        let poll = set_interval_with_handle(
            move || {
                spawn_local(async move {
                    let answer = tauri::invoke::<Progress>("job_progress", &NoArgs {}).await;
                    if let (Ok(progress), true) = (answer, self.running.get_untracked().is_some()) {
                        self.progress.set(progress);
                    }
                });
            },
            PROGRESS_INTERVAL,
        );
        spawn_local(async move {
            let mut notice = job.await;
            if let Ok(poll) = poll {
                poll.clear();
            }
            self.load_history().await;
            if let Some(notice) = &mut notice
                && notice.good
                && task == Task::Scan
            {
                let newest = self
                    .history
                    .with_untracked(|h| h.entries.first().cloned())
                    .filter(|entry| entry.open.is_some());
                notice.open = newest.map(|entry| entry.id);
            }
            self.notice.set(notice);
            self.running.set(None);
            // A file that came in from another app meanwhile.
            self.take_incoming();
        });
    }

    pub fn cancel(self) {
        self.cancelling.set(true);
        spawn_local(async move {
            let _ = tauri::invoke::<()>("job_cancel", &NoArgs {}).await;
        });
    }

    /// Fetches the file from "Open with" or "Share". It waits while a job runs.
    fn take_incoming(self) {
        if self.running.get_untracked().is_none() {
            self.print.take_incoming(self);
        }
    }

    /// Whether the printer can take a print or copy now.
    pub fn can_print(self) -> bool {
        self.status
            .with(|s| matches!(s, Some(Ok(PrinterStatus::Ready { .. }))))
    }

    pub fn can_scan(self) -> bool {
        self.status
            .with(|s| matches!(s, Some(Ok(PrinterStatus::Ready { scan: true, .. }))))
    }
}

/// What to tell after a print or copy.
pub fn sent(tab: Tab, what: &str, answer: Result<JobOutcome, String>) -> Notice {
    let (good, text) = match answer {
        Ok(out) if out.cancelled => (true, format!("Dibatalkan setelah {} halaman.", out.pages)),
        Ok(out) => (
            true,
            format!("{what}: {} halaman terkirim ke printer.", out.pages),
        ),
        Err(err) => (false, err),
    };
    Notice {
        tab,
        good,
        text,
        open: None,
    }
}

#[component]
pub fn Shell() -> impl IntoView {
    let app = App::new();
    provide_context(app);

    app.check();
    if tauri::available() {
        set_interval(
            move || {
                // A running job keeps the printer to itself.
                if app.running.get_untracked().is_none() {
                    app.check();
                }
            },
            STATUS_INTERVAL,
        );
        spawn_local(async move {
            app.load_history().await;
            if let Ok(info) = tauri::invoke::<AppInfo>("app_info", &NoArgs {}).await {
                app.info.set(Some(info));
            }
        });
        app.take_incoming();
        window_event_listener_untyped("valprinter-file", move |_| app.take_incoming());
    }

    // A file dropped anywhere on the window is meant for printing. Without this the webview
    // would leave the app and show the file itself.
    window_event_listener(leptos::ev::dragover, |ev| ev.prevent_default());
    window_event_listener(leptos::ev::drop, move |ev| {
        ev.prevent_default();
        let dropped = ev
            .data_transfer()
            .and_then(|data| data.files())
            .and_then(|list| list.get(0));
        if let Some(file) = dropped.filter(|_| app.running.get_untracked().is_none()) {
            app.print.load(app, file);
        }
    });

    view! {
        <div class="app">
            <nav class="menu" aria-label="Menu utama">
                <div class="brand">
                    <Logo />
                    <span>"ValPrinter"</span>
                </div>
                {TABS
                    .map(|(tab, icon, label)| view! {
                        <button
                            type="button"
                            class="menu-item"
                            aria-current=move || (app.tab.get() == tab).then_some("page")
                            on:click=move |_| app.tab.set(tab)
                        >
                            {icon.view()}
                            <span>{label}</span>
                        </button>
                    })
                    .collect_view()}
                <StatusBox />
            </nav>
            <main class="page">
                {move || match app.tab.get() {
                    Tab::Print => view! { <PrintPage /> }.into_any(),
                    Tab::Scan => view! { <ScanPage /> }.into_any(),
                    Tab::Copy => view! { <CopyPage /> }.into_any(),
                    Tab::History => view! { <HistoryPage /> }.into_any(),
                    Tab::Settings => view! { <SettingsPage /> }.into_any(),
                }}
            </main>
        </div>
    }
}

/// The printer in a few words: a title, how it is, and one line per function.
pub struct Summary {
    pub title: String,
    pub tone: &'static str,
    pub lines: Vec<(&'static str, String)>,
}

pub fn summary(app: App) -> Summary {
    let of = |title: &str, tone, lines: &[(&'static str, &str)]| Summary {
        title: title.into(),
        tone,
        lines: lines
            .iter()
            .map(|&(dot, text)| (dot, text.into()))
            .collect(),
    };
    if let Some(task) = app.running.get() {
        let Progress { done, total } = app.progress.get();
        let text = match task {
            Task::Scan => "Memindai".into(),
            _ if done < total => format!("Mencetak {} dari {total}", done + 1),
            _ => "Mencetak".into(),
        };
        return Summary {
            title: "DeskJet 2335".into(),
            tone: "work",
            lines: vec![("work", text)],
        };
    }
    app.status.with(|status| match status {
        None => of("DeskJet 2335", "", &[("off", "Mencari printer…")]),
        Some(Err(_)) => of(
            "Status tidak terbaca",
            "bad",
            &[("bad", "Lihat Pengaturan")],
        ),
        Some(Ok(PrinterStatus::Ready { scan, .. })) => of(
            "DeskJet 2335",
            "",
            &[
                ("ok", "Cetak siap"),
                if *scan {
                    ("ok", "Scan siap")
                } else {
                    ("bad", "Scan bermasalah")
                },
            ],
        ),
        Some(Ok(PrinterStatus::Offline { .. })) => {
            of("Printer offline", "warn", &[("warn", "Cek kabel dan daya")])
        }
        Some(Ok(PrinterStatus::NeedsPermission { .. })) => {
            of("DeskJet 2335", "warn", &[("warn", "Butuh izin USB")])
        }
        Some(Ok(PrinterStatus::NotFound)) => of(
            "Printer tidak ada",
            "warn",
            &[("warn", "Cek kabel dan daya")],
        ),
        Some(Ok(PrinterStatus::Unsupported { .. })) => {
            of("Tidak didukung", "warn", &[("warn", "Lihat Pengaturan")])
        }
    })
}

#[component]
fn StatusBox() -> impl IntoView {
    let app = App::get();
    move || {
        let Summary { title, tone, lines } = summary(app);
        view! {
            <button
                type="button"
                class=format!("status {tone}")
                aria-label="Status printer, buka pengaturan"
                on:click=move |_| app.tab.set(Tab::Settings)
            >
                <strong>{title}</strong>
                {lines
                    .into_iter()
                    .map(|(dot, text)| view! {
                        <span><i class=format!("dot {dot}")></i>{text}</span>
                    })
                    .collect_view()}
            </button>
        }
    }
}

/// Title of a page. On a phone, where the menu has no room for it, with the printer's state.
#[component]
pub fn Head(
    #[prop(into)] title: String,
    #[prop(into)] subtitle: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let app = App::get();
    view! {
        <header class="head">
            <div class="head-text">
                <h1>{title}</h1>
                <p>{subtitle}</p>
            </div>
            {children.map(|children| children())}
            {move || {
                // One line has to do: whatever is not fine, or that all is.
                let odd = summary(app).lines.into_iter().find(|(dot, _)| *dot != "ok");
                let (dot, text) = odd.unwrap_or(("ok", "Siap".into()));
                view! { <span class="chip"><i class=format!("dot {dot}")></i>{text}</span> }
            }}
        </header>
    }
}

/// Shows its content when the printer is ready for it, and otherwise what to do about that.
#[component]
pub fn WhenReady(#[prop(optional)] scanning: bool, children: ChildrenFn) -> impl IntoView {
    let app = App::get();
    let ready = Memo::new(move |_| {
        app.is_busy()
            || if scanning {
                app.can_scan()
            } else {
                app.can_print()
            }
    });
    let problem = move || {
        app.status.with(|status| match status {
            None => ("Mencari printer…", String::new()),
            Some(Err(err)) => ("Status printer tidak terbaca", err.clone()),
            Some(Ok(PrinterStatus::Ready { scan_problem, .. })) => (
                "Scan belum bisa dipakai",
                scan_problem.clone().unwrap_or_default(),
            ),
            Some(Ok(PrinterStatus::Offline { reason, .. })) => ("Printer offline", reason.clone()),
            Some(Ok(PrinterStatus::NeedsPermission { .. })) => (
                "Izinkan ValPrinter memakai printer",
                "Android akan bertanya satu kali. Centang \"Selalu buka\", lalu ketuk OK.".into(),
            ),
            Some(Ok(PrinterStatus::NotFound)) => (
                "Printer tidak ditemukan",
                "Colok kabel USB dan nyalakan printernya. Dicek ulang tiap 5 detik.".into(),
            ),
            Some(Ok(PrinterStatus::Unsupported { reason })) => {
                ("Perangkat ini belum didukung", reason.clone())
            }
        })
    };
    let needs_permission = move || {
        app.status
            .with(|s| matches!(s, Some(Ok(PrinterStatus::NeedsPermission { .. }))))
    };
    move || {
        if ready.get() {
            return children().into_any();
        }
        let (title, text) = problem();
        view! {
            <div class="box warn">
                {Icon::Warning.view()}
                <div><strong>{title}</strong><p>{text}</p></div>
            </div>
            {if needs_permission() {
                view! {
                    <button type="button" class="primary" on:click=move |_| app.ask_permission()>
                        "Izinkan akses USB"
                    </button>
                }
                .into_any()
            } else {
                view! {
                    <button type="button" class="primary" on:click=move |_| app.check()>
                        {Icon::Refresh.view()} "Periksa printer"
                    </button>
                }
                .into_any()
            }}
        }
        .into_any()
    }
}

/// How the last job of `tab` ended.
#[component]
pub fn Outcome(tab: Tab) -> impl IntoView {
    let app = App::get();
    let copied = RwSignal::new(false);
    move || {
        let notice = app.notice.get().filter(|notice| notice.tab == tab)?;
        let Notice {
            good, text, open, ..
        } = notice;
        let details = text.clone();
        Some(view! {
            <div class=if good { "box good" } else { "box bad" } role=if good { "status" } else { "alert" }>
                {if good { Icon::Check } else { Icon::Warning }.view()}
                <div>
                    <p>{text}</p>
                    {open.map(|id| view! {
                        <button type="button" class="link" on:click=move |_| crate::history::open(app, id)>
                            "Buka file"
                        </button>
                    })}
                    {(!good).then(|| view! {
                        <button
                            type="button"
                            class="link"
                            on:click=move |_| crate::settings::copy_details(details.clone(), copied)
                        >
                            {move || if copied.get() { "Rincian disalin" } else { "Salin rincian" }}
                        </button>
                    })}
                </div>
            </div>
        })
    }
}

/// The running job: pages so far and a way out.
#[component]
pub fn Running(#[prop(into)] title: Signal<String>, children: Children) -> impl IntoView {
    let app = App::get();
    let share = move || {
        let Progress { done, total } = app.progress.get();
        (done * 100).checked_div(total).unwrap_or(0)
    };
    view! {
        <section class="running" aria-live="polite">
            <h2>{title}</h2>
            {move || {
                let Progress { done, total } = app.progress.get();
                (total > 0).then(|| view! {
                    <p class="count">
                        <strong>{(done + 1).min(total)}</strong>
                        {format!(" dari {total} lembar")}
                    </p>
                })
            }}
            <div
                class="bar"
                role="progressbar"
                aria-valuemin="0"
                aria-valuemax="100"
                aria-valuenow=move || share().to_string()
            >
                <div style=move || format!("width: {}%", share())></div>
            </div>
            {children()}
        </section>
        <div class="bottom">
            <button
                type="button"
                class="secondary stop"
                disabled=move || app.cancelling.get()
                on:click=move |_| app.cancel()
            >
                {move || if app.cancelling.get() { "Membatalkan…" } else { "Batalkan" }}
            </button>
            <p class="hint">"Kertas yang sudah ditarik tetap keluar."</p>
        </div>
    }
}

/// How the app reaches the printer, for the settings page.
pub fn connection(status: &PrinterStatus) -> Option<(&'static str, &'static str)> {
    match status {
        PrinterStatus::Ready { connection, .. } => Some(match connection {
            Connection::WindowsSpooler => ("Antrean Windows", "Driver scan HP (WIA)"),
            Connection::AndroidUsbHost => ("Langsung lewat USB", "Langsung lewat USB"),
        }),
        _ => None,
    }
}

#[component]
fn Logo() -> impl IntoView {
    view! {
        <svg class="logo" viewBox="0 0 1024 1024" aria-hidden="true">
            <rect width="1024" height="1024" rx="224" fill="#0a6e8a" />
            <rect x="312" y="176" width="400" height="300" rx="28" fill="#fff" />
            <rect x="176" y="400" width="672" height="320" rx="72" fill="#e2f1f5" />
            <rect x="312" y="620" width="400" height="228" rx="28" fill="#fff" />
            <circle cx="732" cy="500" r="26" fill="#1a6b43" />
            <path
                d="M412 662 L512 812 L612 662"
                fill="none"
                stroke="#0a6e8a"
                stroke-width="56"
                stroke-linecap="round"
                stroke-linejoin="round"
            />
        </svg>
    }
}
