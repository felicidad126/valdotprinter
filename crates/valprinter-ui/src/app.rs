use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use valprinter_core::device::{Connection, PrinterStatus};
use valprinter_core::job::{
    ColorMode, CopySettings, JobOutcome, PrintQuality, PrintSettings, ScanFormat, ScanOutcome,
    ScanSettings,
};
use valprinter_core::media::MediaSize;

use crate::tauri::{self, NoArgs};

/// How often the status card looks at the printer again, so plugging the cable in or out
/// shows up by itself.
const STATUS_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Print,
    Scan,
    Copy,
}

#[derive(Clone, PartialEq, Eq)]
enum Notice {
    Done(String),
    Failed(String),
}

#[derive(Serialize)]
struct PrintArgs<'a> {
    settings: &'a PrintSettings,
}

#[derive(Serialize)]
struct ScanArgs<'a> {
    settings: &'a ScanSettings,
}

#[derive(Serialize)]
struct CopyArgs<'a> {
    settings: &'a CopySettings,
}

#[component]
pub fn App() -> impl IntoView {
    let (status, set_status) = signal(None::<Result<PrinterStatus, String>>);
    let (tab, set_tab) = signal(Tab::Print);
    let (notice, set_notice) = signal(None::<Notice>);
    let (busy, set_busy) = signal(false);

    let checking = StoredValue::new(false);
    let check = move || {
        if checking.get_value() {
            return;
        }
        checking.set_value(true);
        spawn_local(async move {
            let result = tauri::invoke::<PrinterStatus>("printer_status", &NoArgs {}).await;
            checking.set_value(false);
            // Redrawing an unchanged card would make it flicker on every check.
            if status.get_untracked().as_ref() != Some(&result) {
                set_status.set(Some(result));
            }
        });
    };
    let refresh = move || {
        set_status.set(None);
        check();
    };
    check();
    if tauri::available() {
        set_interval(
            move || {
                // A running job keeps the printer to itself.
                if !busy.get_untracked() {
                    check();
                }
            },
            STATUS_INTERVAL,
        );
    }

    // Runs one job and reports the outcome in the notice bar.
    let run = move |job: Job| {
        set_busy.set(true);
        set_notice.set(None);
        spawn_local(async move {
            let outcome = job.await;
            set_notice.set(Some(outcome));
            set_busy.set(false);
        });
    };

    view! {
        <main class="shell">
            <header class="top">
                <div class="brand">
                    <span class="logo" aria-hidden="true">"V"</span>
                    <h1>"ValPrinter"</h1>
                </div>
                <span class="device">"HP DeskJet Ink Advantage 2335"</span>
            </header>

            <Show when=move || !tauri::available()>
                <p class="preview">
                    "Mode pratinjau di browser. Buka app ValPrinter di laptop atau tablet untuk terhubung ke printer."
                </p>
            </Show>

            <StatusCard status=status on_refresh=refresh />

            <nav class="tabs" role="tablist">
                <TabButton tab=Tab::Print current=tab set=set_tab label="Cetak" />
                <TabButton tab=Tab::Scan current=tab set=set_tab label="Scan" />
                <TabButton tab=Tab::Copy current=tab set=set_tab label="Copy" />
            </nav>

            <section class="panel">
                {move || match tab.get() {
                    Tab::Print => view! { <PrintPanel busy=busy run=run /> }.into_any(),
                    Tab::Scan => view! { <ScanPanel busy=busy run=run /> }.into_any(),
                    Tab::Copy => view! { <CopyPanel busy=busy run=run /> }.into_any(),
                }}
            </section>

            {move || {
                notice
                    .get()
                    .map(|n| match n {
                        Notice::Done(text) => view! { <p class="notice ok" role="status">{text}</p> },
                        Notice::Failed(text) => view! { <p class="notice err" role="alert">{text}</p> },
                    })
            }}
        </main>
    }
}

#[component]
fn StatusCard(
    status: ReadSignal<Option<Result<PrinterStatus, String>>>,
    on_refresh: impl Fn() + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let ask_permission = move |_| {
        spawn_local(async move {
            let _ = tauri::invoke::<bool>("request_usb_permission", &NoArgs {}).await;
            on_refresh();
        });
    };

    view! {
        <article class="card status">
            {move || match status.get() {
                None => view! {
                    <div class="row">
                        <span class="dot wait"></span>
                        <div><strong>"Memeriksa printer…"</strong></div>
                    </div>
                }
                .into_any(),
                Some(Ok(PrinterStatus::Ready { name, connection, detail, scan, scan_problem })) => {
                    let via = match connection {
                        Connection::WindowsSpooler => "Antrean printer Windows · data RAW",
                        Connection::AndroidUsbHost => "Kabel USB langsung",
                    };
                    let scan_text = if scan { "Scan siap" } else { "Scan belum bisa dipakai" };
                    view! {
                        <div class="row">
                            <span class="dot ok"></span>
                            <div>
                                <strong>"Siap · " {name}</strong>
                                <p class="muted">{via} " · " {scan_text}</p>
                                {detail.map(|text| view! { <p class="muted">{text}</p> })}
                                {scan_problem.map(|text| view! { <p class="muted">{text}</p> })}
                            </div>
                        </div>
                    }
                    .into_any()
                }
                Some(Ok(PrinterStatus::NeedsPermission { device_name })) => view! {
                    <div class="row">
                        <span class="dot warn"></span>
                        <div>
                            <strong>"Izin USB dibutuhkan"</strong>
                            <p class="muted">"Android perlu izin untuk membuka " {device_name} "."</p>
                        </div>
                    </div>
                    <button class="primary" on:click=ask_permission>"Izinkan akses USB"</button>
                }
                .into_any(),
                Some(Ok(PrinterStatus::Offline { name, reason })) => view! {
                    <div class="row">
                        <span class="dot warn"></span>
                        <div>
                            <strong>"Belum bisa mencetak · " {name}</strong>
                            <p class="muted">{reason}</p>
                        </div>
                    </div>
                }
                .into_any(),
                Some(Ok(PrinterStatus::NotFound)) => view! {
                    <div class="row">
                        <span class="dot off"></span>
                        <div>
                            <strong>"Printer belum terhubung"</strong>
                            <p class="muted">"Colok kabel USB ke printer dan nyalakan printernya."</p>
                        </div>
                    </div>
                }
                .into_any(),
                Some(Ok(PrinterStatus::Unsupported { reason })) => view! {
                    <div class="row">
                        <span class="dot off"></span>
                        <div>
                            <strong>"Belum didukung di device ini"</strong>
                            <p class="muted">{reason}</p>
                        </div>
                    </div>
                }
                .into_any(),
                Some(Err(err)) => view! {
                    <div class="row">
                        <span class="dot off"></span>
                        <div>
                            <strong>"Status printer tidak terbaca"</strong>
                            <p class="muted">{err}</p>
                        </div>
                    </div>
                }
                .into_any(),
            }}
            <button class="ghost" on:click=move |_| on_refresh()>"Periksa lagi"</button>
        </article>
    }
}

#[component]
fn TabButton(
    tab: Tab,
    current: ReadSignal<Tab>,
    set: WriteSignal<Tab>,
    label: &'static str,
) -> impl IntoView {
    view! {
        <button
            role="tab"
            class="tab"
            class:active=move || current.get() == tab
            aria-selected=move || (current.get() == tab).to_string()
            on:click=move |_| set.set(tab)
        >
            {label}
        </button>
    }
}

#[component]
fn PrintPanel(
    busy: ReadSignal<bool>,
    run: impl Fn(Job) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let settings = RwSignal::new(PrintSettings::default());

    let print_test = move |_| {
        let current = settings.get_untracked();
        run(Box::pin(async move {
            match tauri::invoke::<JobOutcome>("print_test_page", &PrintArgs { settings: &current })
                .await
            {
                Ok(out) => Notice::Done(format!("Terkirim {} halaman ke printer.", out.pages)),
                Err(err) => Notice::Failed(err),
            }
        }));
    };

    view! {
        <div class="form">
            <MediaField value=Signal::derive(move || settings.get().media) on_change=move |m| settings.update(|s| s.media = m) />
            <ColorField value=Signal::derive(move || settings.get().color) on_change=move |c| settings.update(|s| s.color = c) />
            <QualityField value=Signal::derive(move || settings.get().quality) on_change=move |q| settings.update(|s| s.quality = q) />
            <CopiesField value=Signal::derive(move || settings.get().copies) on_change=move |n| settings.update(|s| s.copies = n) />
        </div>
        <p class="hint">"Saat ini baru bisa mencetak halaman uji. Cetak file PDF dan gambar menyusul."</p>
        <button class="primary" disabled=move || busy.get() on:click=print_test>"Cetak halaman uji"</button>
    }
}

#[component]
fn ScanPanel(
    busy: ReadSignal<bool>,
    run: impl Fn(Job) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let settings = RwSignal::new(ScanSettings::default());

    let scan = move |_| {
        let current = settings.get_untracked();
        run(Box::pin(async move {
            match tauri::invoke::<ScanOutcome>("scan", &ScanArgs { settings: &current }).await {
                Ok(out) => Notice::Done(format!("Hasil scan disimpan di {}", out.path)),
                Err(err) => Notice::Failed(err),
            }
        }));
    };

    let set_dpi = move |ev| {
        if let Ok(dpi) = event_target_value(&ev).parse() {
            settings.update(|s| s.dpi = dpi);
        }
    };
    let set_format = move |ev| {
        let format = match event_target_value(&ev).as_str() {
            "jpeg" => ScanFormat::Jpeg,
            "png" => ScanFormat::Png,
            _ => ScanFormat::Pdf,
        };
        settings.update(|s| s.format = format);
    };

    view! {
        <div class="form">
            <label>
                <span>"Resolusi"</span>
                <select on:change=set_dpi>
                    {ScanSettings::RESOLUTIONS
                        .iter()
                        .map(|dpi| {
                            let dpi = *dpi;
                            view! {
                                <option value=dpi.to_string() selected=move || settings.get().dpi == dpi>
                                    {format!("{dpi} dpi")}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
            </label>
            <ColorField value=Signal::derive(move || settings.get().color) on_change=move |c| settings.update(|s| s.color = c) />
            <label>
                <span>"Format"</span>
                <select on:change=set_format>
                    <option value="pdf">"PDF"</option>
                    <option value="jpeg">"JPEG"</option>
                    <option value="png">"PNG"</option>
                </select>
            </label>
            <MediaField value=Signal::derive(move || settings.get().media) on_change=move |m| settings.update(|s| s.media = m) />
        </div>
        <button class="primary" disabled=move || busy.get() on:click=scan>"Scan"</button>
    }
}

#[component]
fn CopyPanel(
    busy: ReadSignal<bool>,
    run: impl Fn(Job) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let settings = RwSignal::new(CopySettings {
        copies: 1,
        ..CopySettings::default()
    });

    let copy = move |_| {
        let current = settings.get_untracked();
        run(Box::pin(async move {
            match tauri::invoke::<JobOutcome>("copy", &CopyArgs { settings: &current }).await {
                Ok(out) => Notice::Done(format!("Copy selesai: {} halaman.", out.pages)),
                Err(err) => Notice::Failed(err),
            }
        }));
    };

    view! {
        <div class="form">
            <CopiesField value=Signal::derive(move || settings.get().copies) on_change=move |n| settings.update(|s| s.copies = n) />
            <ColorField value=Signal::derive(move || settings.get().color) on_change=move |c| settings.update(|s| s.color = c) />
            <MediaField value=Signal::derive(move || settings.get().media) on_change=move |m| settings.update(|s| s.media = m) />
            <QualityField value=Signal::derive(move || settings.get().quality) on_change=move |q| settings.update(|s| s.quality = q) />
        </div>
        <p class="hint">"Letakkan dokumen menghadap ke bawah di kaca scanner. Copy = scan lalu cetak."</p>
        <button class="primary" disabled=move || busy.get() on:click=copy>"Copy"</button>
    }
}

type Job = std::pin::Pin<Box<dyn std::future::Future<Output = Notice>>>;

#[component]
fn MediaField(value: Signal<MediaSize>, on_change: impl Fn(MediaSize) + 'static) -> impl IntoView {
    let change = move |ev| {
        let label = event_target_value(&ev);
        if let Some(media) = MediaSize::ALL.into_iter().find(|m| m.label() == label) {
            on_change(media);
        }
    };
    view! {
        <label>
            <span>"Kertas"</span>
            <select on:change=change>
                {MediaSize::ALL
                    .into_iter()
                    .map(|m| view! { <option value=m.label() selected=move || value.get() == m>{m.label()}</option> })
                    .collect_view()}
            </select>
        </label>
    }
}

#[component]
fn ColorField(value: Signal<ColorMode>, on_change: impl Fn(ColorMode) + 'static) -> impl IntoView {
    let change = move |ev| {
        on_change(match event_target_value(&ev).as_str() {
            "grayscale" => ColorMode::Grayscale,
            _ => ColorMode::Color,
        })
    };
    view! {
        <label>
            <span>"Warna"</span>
            <select on:change=change>
                <option value="color" selected=move || value.get() == ColorMode::Color>"Berwarna"</option>
                <option value="grayscale" selected=move || value.get() == ColorMode::Grayscale>"Hitam putih"</option>
            </select>
        </label>
    }
}

#[component]
fn QualityField(
    value: Signal<PrintQuality>,
    on_change: impl Fn(PrintQuality) + 'static,
) -> impl IntoView {
    let change = move |ev| {
        on_change(match event_target_value(&ev).as_str() {
            "draft" => PrintQuality::Draft,
            "best" => PrintQuality::Best,
            _ => PrintQuality::Normal,
        })
    };
    view! {
        <label>
            <span>"Kualitas"</span>
            <select on:change=change>
                <option value="draft" selected=move || value.get() == PrintQuality::Draft>"Hemat tinta"</option>
                <option value="normal" selected=move || value.get() == PrintQuality::Normal>"Normal"</option>
                <option value="best" selected=move || value.get() == PrintQuality::Best>"Terbaik"</option>
            </select>
        </label>
    }
}

#[component]
fn CopiesField(value: Signal<u16>, on_change: impl Fn(u16) + 'static) -> impl IntoView {
    let change = move |ev| {
        if let Ok(n) = event_target_value(&ev).parse::<u16>() {
            on_change(n.clamp(1, PrintSettings::MAX_COPIES));
        }
    };
    view! {
        <label>
            <span>"Salinan"</span>
            <input
                type="number"
                min="1"
                max=PrintSettings::MAX_COPIES.to_string()
                inputmode="numeric"
                prop:value=move || value.get().to_string()
                on:change=change
            />
        </label>
    }
}
