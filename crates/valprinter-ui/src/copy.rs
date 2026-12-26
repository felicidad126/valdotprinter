//! The copy tab: a document from the glass straight to paper, or both sides of an ID card on
//! one sheet.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use valprinter_core::job::{CardSide, CopySettings, JobOutcome, Task};
use valprinter_core::media::MediaSize;

use crate::app::{App, Head, Notice, Outcome, Running, Tab, WhenReady, sent};
use crate::fields::{COLORS, Choice, QUALITIES, Segments, Stepper, sizes};
use crate::icons::Icon;
use crate::scan::Glass;
use crate::tauri::{self, NoArgs};

#[derive(Serialize)]
struct CopyArgs<'a> {
    settings: &'a CopySettings,
}

#[derive(Serialize)]
struct SideArgs {
    side: CardSide,
}

#[derive(Serialize)]
struct CardArgs<'a> {
    settings: &'a CopySettings,
    side: CardSide,
}

const MODES: &[(bool, &str)] = &[(false, "Dokumen"), (true, "Kartu ID")];

#[component]
pub fn CopyPage() -> impl IntoView {
    let app = App::get();
    let settings = RwSignal::new(CopySettings {
        copies: 1,
        ..CopySettings::default()
    });
    let card = RwSignal::new(false);
    // Pictures of the scanned sides.
    let front = RwSignal::new(None::<String>);
    let back = RwSignal::new(None::<String>);
    let forget = move || {
        front.set(None);
        back.set(None);
        spawn_local(async move {
            let _ = tauri::invoke::<()>("card_clear", &NoArgs {}).await;
        });
    };
    // An ID card is nothing to leave lying around.
    on_cleanup(move || {
        spawn_local(async move {
            let _ = tauri::invoke::<()>("card_clear", &NoArgs {}).await;
        });
    });

    let copy = move |_| {
        let current = settings.get_untracked();
        let command = if card.get_untracked() {
            "card_copy"
        } else {
            "copy"
        };
        app.run(Task::Copy, async move {
            let args = CopyArgs { settings: &current };
            let answer = tauri::invoke::<JobOutcome>(command, &args).await;
            Some(sent(Tab::Copy, "Copy", answer))
        });
    };
    let scan_side = move |_| {
        let current = settings.get_untracked();
        let (side, picture) = match front.get_untracked() {
            None => (CardSide::Front, front),
            Some(_) => (CardSide::Back, back),
        };
        app.run(Task::Scan, async move {
            let args = CardArgs {
                settings: &current,
                side,
            };
            match tauri::invoke::<String>("card_scan", &args).await {
                Ok(url) => {
                    picture.try_set(Some(url));
                    None
                }
                Err(text) => Some(Notice {
                    tab: Tab::Copy,
                    good: false,
                    text,
                    open: None,
                }),
            }
        });
    };
    let has = move |side: RwSignal<Option<String>>| side.with(Option::is_some);
    // For a side that lay upside down.
    let turn = move |side: CardSide, picture: RwSignal<Option<String>>| {
        let press = move |_| {
            spawn_local(async move {
                let answer = tauri::invoke::<String>("card_turn", &SideArgs { side }).await;
                if let Ok(url) = answer {
                    picture.try_set(Some(url));
                }
            });
        };
        move || {
            has(picture).then(|| view! {
                <button type="button" class="link" disabled=move || app.is_busy() on:click=press>"Putar kalau terbalik"</button>
            })
        }
    };
    let media = Signal::derive(move || settings.with(|s| s.media));
    let on_glass = Signal::derive(move || {
        if card.get() {
            MediaSize::Card
        } else {
            media.get()
        }
    });
    let longer = move || !card.get() && matches!(media.get(), MediaSize::F4 | MediaSize::Legal);
    let copies = move || settings.with(|s| s.copies);

    view! {
        <section class="stage">
            <Head title="Copy" subtitle="Scan lalu cetak, tanpa disimpan">
                <div class="segments modes" role="group" aria-label="Yang dicopy">
                    {MODES
                        .iter()
                        .map(|&(mode, text)| view! {
                            <button
                                type="button"
                                aria-pressed=move || (card.get() == mode).to_string()
                                disabled=move || app.is_busy()
                                on:click=move |_| {
                                    app.notice.set(None);
                                    card.set(mode);
                                }
                            >
                                {text}
                            </button>
                        })
                        .collect_view()}
                </div>
            </Head>
            <div class="canvas" class:card-copy=move || card.get()>
                <Glass media=on_glass hint=Signal::derive(move || match (card.get(), has(front), has(back)) {
                    (false, ..) => Some("Muka dokumen ke bawah"),
                    (_, false, _) => Some("Kartu, sisi depan ke bawah"),
                    (_, _, false) => Some("Kartu, sisi belakang ke bawah"),
                    _ => None,
                }) />
                {move || card.get().then(|| view! {
                    <div class="arrow">{Icon::Next.view()}</div>
                    <CardSheet media=media front=front back=back />
                })}
            </div>
        </section>
        <aside class="panel">
            {move || if app.running.get() == Some(Task::Copy) {
                let title = if card.get_untracked() { "Mencetak kartu" } else { "Memindai, lalu mencetak" };
                view! {
                    <Running title=title.to_string()>
                        {(!card.get_untracked()).then(|| view! {
                            <p class="hint">"Biarkan dokumen di kaca sampai kertas pertama keluar."</p>
                        })}
                    </Running>
                }
                .into_any()
            } else {
                view! {
                    {move || card.get().then(|| view! {
                        <ol class="steps">
                            <li class:done=move || has(front)>
                                "Sisi depan"
                                <small>{move || if has(front) { "Sudah di-scan" } else { "Muka ke bawah di sudut kanan depan kaca, sisi panjang sejajar tepi depan" }}</small>
                                {turn(CardSide::Front, front)}
                            </li>
                            <li class:done=move || has(back)>
                                "Sisi belakang"
                                <small>{move || match (has(front), has(back)) {
                                    (_, true) => "Sudah di-scan",
                                    (true, _) => "Balik kartu di sudut yang sama, lalu tutup scanner",
                                    _ => "Setelah sisi depan selesai",
                                }}</small>
                                {turn(CardSide::Back, back)}
                            </li>
                        </ol>
                    })}
                    <Stepper label="Jumlah" value=Signal::derive(copies) on_change=move |n| settings.update(|s| s.copies = n) />
                    <Segments label="Warna" options=COLORS value=Signal::derive(move || settings.with(|s| s.color)) on_change=move |c| settings.update(|s| s.color = c) />
                    <Choice label="Kertas" options=sizes(&MediaSize::DOCUMENTS) value=media on_change=move |m| settings.update(|s| s.media = m) />
                    <Segments label="Kualitas" options=QUALITIES value=Signal::derive(move || settings.with(|s| s.quality)) on_change=move |q| settings.update(|s| s.quality = q) />
                    {move || longer().then(|| view! {
                        <div class="box warn">
                            {Icon::Warning.view()}
                            <div><p>"Kaca scanner lebih pendek dari kertas ini, jadi bagian bawahnya kosong."</p></div>
                        </div>
                    })}
                    <Outcome tab=Tab::Copy />
                    <div class="bottom">
                        <WhenReady scanning=true>
                            {move || if card.get() && !(has(front) && has(back)) {
                                view! {
                                    <button type="button" class="primary" disabled=move || app.is_busy() on:click=scan_side>
                                        {Icon::Scan.view()}
                                        {move || match (app.is_busy(), has(front)) {
                                            (true, _) => "Memindai…",
                                            (_, false) => "Scan sisi depan",
                                            _ => "Scan sisi belakang",
                                        }}
                                    </button>
                                }
                                .into_any()
                            } else {
                                view! {
                                    <button type="button" class="primary" disabled=move || app.is_busy() on:click=copy>
                                        {Icon::Copy.view()}
                                        {move || format!("{} {} lembar", if card.get() { "Cetak" } else { "Copy" }, copies())}
                                    </button>
                                }
                                .into_any()
                            }}
                        </WhenReady>
                        {move || (card.get() && has(front)).then(|| view! {
                            <button type="button" class="secondary" disabled=move || app.is_busy() on:click=move |_| {
                                app.notice.set(None);
                                forget();
                            }>
                                "Ulang dari awal"
                            </button>
                        })}
                        {move || card.get().then(|| view! {
                            <p class="hint">"Ukuran asli, depan dan belakang di satu halaman"</p>
                        })}
                    </div>
                }
                .into_any()
            }}
        </aside>
    }
}

/// The printed sheet with both sides where they will come out.
#[component]
fn CardSheet(
    media: Signal<MediaSize>,
    front: RwSignal<Option<String>>,
    back: RwSignal<Option<String>>,
) -> impl IntoView {
    let size = move || {
        let (width, height) = media.get().tenth_mm();
        (f64::from(width) / 10.0, f64::from(height) / 10.0)
    };
    let side = move |picture: RwSignal<Option<String>>, top: u32, label: &'static str| {
        let left = move || (size().0 - 85.6) / 2.0;
        move || {
            match picture.get() {
            Some(url) => view! {
                // The scan has 4 mm more than the card to its right and above it.
                <image href=url x=left().to_string() y=(top - 4).to_string() width="90" height="58" />
            }
            .into_any(),
            None => view! {
                <rect x=left().to_string() y=top.to_string() width="85.6" height="54" rx="3.2" fill="none" stroke="#7e838f" stroke-dasharray="4 3" />
                <text x=(size().0 / 2.0).to_string() y=(top + 31).to_string() text-anchor="middle" font-size="11" fill="#5b6070">{label}</text>
            }
            .into_any(),
        }
        }
    };
    view! {
        <div class="glass sheet-side">
            <svg class="paper" viewBox=move || format!("0 0 {} {}", size().0, size().1) role="img" aria-label="Hasil di kertas">
                <rect width="100%" height="100%" fill="#fff" />
                {side(front, 70, "Depan")}
                {side(back, 150, "Belakang")}
            </svg>
            <p>"Hasil di " {move || media.get().label()}</p>
        </div>
    }
}
