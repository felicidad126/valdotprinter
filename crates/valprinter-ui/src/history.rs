//! What was printed, scanned and copied on this device.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use valprinter_core::job::{Ending, HistoryEntry, Task};

use crate::app::{App, Head, Notice, Outcome, Tab};
use crate::icons::Icon;
use crate::tauri::{self, NoArgs};

/// Most pages a month HP recommends for this printer.
const MONTHLY: u32 = 100;

#[derive(Serialize)]
struct EntryArgs {
    id: u64,
}

/// Opens the scan of history line `id` in another program.
pub fn open(app: App, id: u64) {
    spawn_local(async move {
        if let Err(text) = tauri::invoke::<()>("history_open", &EntryArgs { id }).await {
            app.notice.set(Some(Notice {
                tab: app.tab.get_untracked(),
                good: false,
                text,
                open: None,
            }));
        }
    });
}

/// Prints made this month by the calendar of this device.
fn pages_this_month(printed: &[(u64, u32)]) -> u32 {
    let month = |date: &js_sys::Date| (date.get_full_year(), date.get_month());
    let now = month(&js_sys::Date::new_0());
    printed
        .iter()
        .filter(|(time, _)| month(&date(*time)) == now)
        .map(|(_, pages)| pages)
        .sum()
}

fn date(time: u64) -> js_sys::Date {
    js_sys::Date::new(&(time as f64).into())
}

const MONTHS: [&str; 12] = [
    "Januari",
    "Februari",
    "Maret",
    "April",
    "Mei",
    "Juni",
    "Juli",
    "Agustus",
    "September",
    "Oktober",
    "November",
    "Desember",
];

/// `Hari ini 10.42`, `Kemarin 16.20`, `20 Des 19.10`.
fn when(time: u64) -> String {
    let at = date(time);
    let clock = format!("{:02}.{:02}", at.get_hours(), at.get_minutes());
    let day = |date: &js_sys::Date| (date.get_full_year(), date.get_month(), date.get_date());
    let now = js_sys::Date::new_0();
    if day(&at) == day(&now) {
        return format!("Hari ini {clock}");
    }
    now.set_date(now.get_date().saturating_sub(1));
    if day(&at) == day(&now) {
        return format!("Kemarin {clock}");
    }
    let month = MONTHS[at.get_month() as usize % 12];
    format!("{} {} {clock}", at.get_date(), &month[..3])
}

/// File size the Indonesian way, with a decimal comma.
pub fn human_size(bytes: u64) -> String {
    let kb = bytes as f64 / 1024.0;
    if kb < 1000.0 {
        format!("{} KB", kb.ceil())
    } else {
        format!("{:.1} MB", kb / 1024.0).replace('.', ",")
    }
}

fn icon(task: Task) -> Icon {
    match task {
        Task::Print => Icon::Print,
        Task::Scan => Icon::Scan,
        Task::Copy => Icon::Copy,
    }
}

/// The files printed last, one tap away from printing them again.
#[component]
pub fn Recent() -> impl IntoView {
    let app = App::get();
    let files = move || {
        let mut names = Vec::new();
        app.history.with(|history| {
            history
                .entries
                .iter()
                .filter(|entry| entry.kept)
                .filter(|entry| {
                    let new = !names.contains(&entry.name);
                    names.push(entry.name.clone());
                    new
                })
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    move || {
        let files = files();
        (!files.is_empty()).then(|| {
            view! {
                <section class="recent">
                    <h2>"Terakhir dicetak"</h2>
                    {files
                        .into_iter()
                        .map(|entry| {
                            let HistoryEntry { id, name, pages, time, .. } = entry;
                            let title = name.clone();
                            view! {
                                <button
                                    type="button"
                                    disabled=move || app.is_busy()
                                    on:click=move |_| app.print.reopen(app, id, name.clone())
                                >
                                    <span>
                                        <strong>{title}</strong>
                                        <small>{format!("{pages} halaman · {}", when(time))}</small>
                                    </span>
                                    {Icon::Next.view()}
                                </button>
                            }
                        })
                        .collect_view()}
                </section>
            }
        })
    }
}

#[component]
pub fn HistoryPage() -> impl IntoView {
    let app = App::get();
    let sure = RwSignal::new(false);
    let clear = move |_| {
        // The first press asks, the second one does it.
        if !sure.get_untracked() {
            sure.set(true);
            return;
        }
        sure.set(false);
        spawn_local(async move {
            if let Err(text) = tauri::invoke::<()>("history_clear", &NoArgs {}).await {
                app.notice.set(Some(Notice {
                    tab: Tab::History,
                    good: false,
                    text,
                    open: None,
                }));
            }
            app.load_history().await;
        });
    };
    let empty = move || app.history.with(|h| h.entries.is_empty());

    view! {
        <section class="stage wide">
            <Head title="Riwayat" subtitle="100 pekerjaan terakhir, disimpan di perangkat ini">
                <button
                    type="button"
                    class="secondary"
                    class:stop=move || sure.get()
                    disabled=move || empty() || app.is_busy()
                    on:click=clear
                >
                    {move || if sure.get() { "Yakin hapus?" } else { "Hapus riwayat" }}
                </button>
            </Head>
            <div class="canvas plain scroll">
                <Monthly />
                <Outcome tab=Tab::History />
                {move || if empty() {
                    view! { <p class="hint">"Belum ada pekerjaan. Cetak, scan, dan copy akan tercatat di sini."</p> }.into_any()
                } else {
                    view! {
                        <table class="history">
                            <thead>
                                <tr>
                                    <th>"Nama"</th>
                                    <th>"Jenis"</th>
                                    <th>"Halaman"</th>
                                    <th>"Waktu"</th>
                                    <th>"Status"</th>
                                    <th>"Tindakan"</th>
                                </tr>
                            </thead>
                            <tbody>
                                {app.history.get().entries.into_iter().map(|entry| view! { <Line entry=entry /> }).collect_view()}
                            </tbody>
                        </table>
                    }
                    .into_any()
                }}
            </div>
        </section>
    }
}

#[component]
fn Monthly() -> impl IntoView {
    let app = App::get();
    let pages = move || app.history.with(|h| pages_this_month(&h.printed));
    let month = MONTHS[js_sys::Date::new_0().get_month() as usize % 12];
    view! {
        <section class="monthly">
            <div>
                <strong>{pages}</strong>
                <span>{format!("halaman di {month}")}</span>
            </div>
            <div class="scale">
                <div class="bar"><div style=move || format!("width: {}%", pages().min(MONTHLY) * 100 / MONTHLY)></div></div>
                <p><span>"0"</span><span>"50"</span><span>"100"</span></p>
            </div>
            <p class:over=move || { pages() > MONTHLY }>
                {move || if pages() > MONTHLY {
                    "Sudah lewat 100 halaman, batas bulanan yang disarankan HP untuk printer ini."
                } else {
                    "HP menyarankan 50 sampai 100 halaman per bulan."
                }}
            </p>
        </section>
    }
}

#[component]
fn Line(entry: HistoryEntry) -> impl IntoView {
    let app = App::get();
    let HistoryEntry {
        id,
        task,
        name,
        pages,
        planned,
        time,
        ending,
        problem,
        open: file,
        kept,
    } = entry;
    let kind = match task {
        Task::Print => "Cetak",
        Task::Scan => "Scan",
        Task::Copy => "Copy",
    };
    let count = if pages < planned {
        format!("{pages} dari {planned}")
    } else {
        pages.to_string()
    };
    let (tone, state) = match ending {
        Ending::Done if task == Task::Scan => ("good", "Tersimpan"),
        Ending::Done => ("good", "Selesai"),
        Ending::Cancelled => ("warn", "Dibatalkan"),
        Ending::Failed => ("bad", "Gagal"),
    };
    let again = name.clone();
    let action = move || {
        match task {
        Task::Print if kept => {
            let name = again.clone();
            Some(
                view! {
                    <button type="button" class="link" disabled=move || app.is_busy() on:click=move |_| app.print.reopen(app, id, name.clone())>
                        "Cetak lagi"
                    </button>
                }
                .into_any(),
            )
        }
        Task::Scan if file.is_some() => Some(
            view! { <button type="button" class="link" on:click=move |_| open(app, id)>"Buka"</button> }.into_any(),
        ),
        Task::Scan => Some(
            view! { <button type="button" class="link" on:click=move |_| app.tab.set(Tab::Scan)>"Scan lagi"</button> }.into_any(),
        ),
        Task::Copy => Some(
            view! { <button type="button" class="link" on:click=move |_| app.tab.set(Tab::Copy)>"Copy lagi"</button> }.into_any(),
        ),
        Task::Print => None,
    }
    };
    view! {
        <tr>
            <th scope="row">
                <span class="name">{icon(task).view()}<span title=name.clone()>{name.clone()}</span></span>
                {problem.map(|text| view! { <small>{text}</small> })}
            </th>
            <td>{kind}</td>
            <td>{count}<span class="unit">" halaman"</span></td>
            <td>{when(time)}</td>
            <td><span class=tone>{state}</span></td>
            <td>{action}</td>
        </tr>
    }
}
