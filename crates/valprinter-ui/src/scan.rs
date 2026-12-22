//! The scan and copy tabs. Both start with a document on the glass.

use leptos::prelude::*;
use serde::Serialize;
use valprinter_core::job::{CopySettings, JobOutcome, ScanFormat, ScanOutcome, ScanSettings, Task};
use valprinter_core::media::MediaSize;

use crate::app::{App, Head, Notice, Outcome, Running, Tab, WhenReady, sent};
use crate::fields::{COLORS, Choice, QUALITIES, Segments, Stepper, sizes};
use crate::icons::Icon;
use crate::tauri;

#[derive(Serialize)]
struct ScanArgs<'a> {
    settings: &'a ScanSettings,
}

#[derive(Serialize)]
struct CopyArgs<'a> {
    settings: &'a CopySettings,
}

const FORMATS: &[(ScanFormat, &str)] = &[
    (ScanFormat::Pdf, "PDF"),
    (ScanFormat::Jpeg, "JPEG"),
    (ScanFormat::Png, "PNG"),
];

const RESOLUTIONS: &[(u32, &str)] = &[(150, "150 dpi"), (300, "300 dpi"), (600, "600 dpi")];

#[component]
pub fn ScanPage() -> impl IntoView {
    let app = App::get();
    let settings = RwSignal::new(ScanSettings::default());
    let scan = move |_| {
        app.run(Task::Scan, async move {
            let current = settings.get_untracked();
            let args = ScanArgs { settings: &current };
            let (good, text) = match tauri::invoke::<ScanOutcome>("scan", &args).await {
                Ok(out) => (true, format!("Tersimpan di {}", out.path)),
                Err(err) => (false, err),
            };
            Some(Notice {
                tab: Tab::Scan,
                good,
                text,
                open: None,
            })
        });
    };
    let hint = move || match settings.with(|s| s.dpi) {
        150 => "File kecil, cukup untuk dibaca di layar",
        600 => "Detail tinggi, scan lebih lama",
        _ => "Pas untuk dokumen dan arsip",
    };
    let scanning = move || app.running.get() == Some(Task::Scan);

    view! {
        <section class="stage">
            <Head title="Scan" subtitle="Hasilnya langsung tersimpan" />
            <div class="canvas">
                <Glass media=Signal::derive(move || settings.with(|s| s.media)) />
            </div>
        </section>
        <aside class="panel">
            <Segments label="Simpan sebagai" options=FORMATS value=Signal::derive(move || settings.with(|s| s.format)) on_change=move |f| settings.update(|s| s.format = f) />
            <div>
                <Segments label="Resolusi" options=RESOLUTIONS value=Signal::derive(move || settings.with(|s| s.dpi)) on_change=move |d| settings.update(|s| s.dpi = d) />
                <p class="hint">{hint}</p>
            </div>
            <Segments label="Warna" options=COLORS value=Signal::derive(move || settings.with(|s| s.color)) on_change=move |c| settings.update(|s| s.color = c) />
            <Choice label="Ukuran dokumen" options=sizes(&MediaSize::ALL) value=Signal::derive(move || settings.with(|s| s.media)) on_change=move |m| settings.update(|s| s.media = m) />
            <Outcome tab=Tab::Scan />
            <div class="bottom">
                <WhenReady scanning=true>
                    <button type="button" class="primary" disabled=move || app.is_busy() on:click=scan>
                        {Icon::Scan.view()}
                        {move || if scanning() { "Memindai…" } else { "Scan" }}
                    </button>
                </WhenReady>
            </div>
        </aside>
    }
}

#[component]
pub fn CopyPage() -> impl IntoView {
    let app = App::get();
    let settings = RwSignal::new(CopySettings {
        copies: 1,
        ..CopySettings::default()
    });
    let copy = move |_| {
        app.run(Task::Copy, async move {
            let current = settings.get_untracked();
            let args = CopyArgs { settings: &current };
            let answer = tauri::invoke::<JobOutcome>("copy", &args).await;
            Some(sent(Tab::Copy, "Copy", answer))
        });
    };
    let media = Signal::derive(move || settings.with(|s| s.media));
    let longer = move || matches!(media.get(), MediaSize::F4 | MediaSize::Legal);

    view! {
        <section class="stage">
            <Head title="Copy" subtitle="Scan lalu cetak, tanpa disimpan" />
            <div class="canvas">
                <Glass media=media />
            </div>
        </section>
        <aside class="panel">
            {move || if app.running.get() == Some(Task::Copy) {
                view! {
                    <Running title="Memindai, lalu mencetak">
                        <p class="hint">"Biarkan dokumen di kaca sampai kertas pertama keluar."</p>
                    </Running>
                }
                .into_any()
            } else {
                view! {
                    <Stepper label="Jumlah" value=Signal::derive(move || settings.with(|s| s.copies)) on_change=move |n| settings.update(|s| s.copies = n) />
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
                            <button type="button" class="primary" disabled=move || app.is_busy() on:click=copy>
                                {Icon::Copy.view()}
                                {move || format!("Copy {} lembar", settings.with(|s| s.copies))}
                            </button>
                        </WhenReady>
                    </div>
                }
                .into_any()
            }}
        </aside>
    }
}

/// The scanner's glass with the document in its corner, seen from above.
#[component]
fn Glass(media: Signal<MediaSize>) -> impl IntoView {
    // The glass measures 216 × 297 mm. Its corner for documents is at the front right.
    let size = move || {
        let (width, height) = media.get().tenth_mm();
        (
            (f64::from(width) / 10.0).min(216.0),
            (f64::from(height) / 10.0).min(297.0),
        )
    };
    view! {
        <div class="glass">
            <svg viewBox="-14 -14 244 325" role="img" aria-label="Dokumen di sudut kanan depan kaca scanner">
                <rect x="-14" y="-14" width="244" height="325" rx="9" fill="#3a3e48" />
                <rect x="-3" y="-3" width="222" height="303" rx="3" fill="#23262d" />
                <rect width="216" height="297" rx="1" fill="#bfd6dd" />
                <rect
                    x=move || (216.0 - size().0).to_string()
                    y=move || (297.0 - size().1).to_string()
                    width=move || size().0.to_string()
                    height=move || size().1.to_string()
                    fill="#fff"
                    stroke="#0a6e8a"
                    stroke-width="1.6"
                />
                <text
                    x=move || (216.0 - size().0 / 2.0).to_string()
                    y=move || (297.0 - size().1 / 2.0).to_string()
                    text-anchor="middle"
                    dominant-baseline="middle"
                    font-size="16"
                    font-weight="600"
                    fill="#0a6e8a"
                >
                    {move || media.get().label()}
                </text>
                <path d="M224 262v41h-42" fill="none" stroke="#e5b400" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
            <p>"Muka dokumen ke bawah, rapat ke " <b>"sudut kanan depan kaca"</b></p>
        </div>
    }
}
