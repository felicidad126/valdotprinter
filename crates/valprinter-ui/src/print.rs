//! The print tab: pick a PDF or an image, see how it lands on the paper, print it.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use valprinter_core::job::{
    Duplex, FileInfo, FileKind, FileSettings, JobOutcome, Orientation, PrintQuality, PrintSettings,
    Scale, Side, Task, parse_pages, sheet_sides,
};
use valprinter_core::media::MediaSize;
use valprinter_core::pcl3gui::PageLayout;
use wasm_bindgen_futures::JsFuture;

use crate::app::{App, Head, Notice, Outcome, Running, Tab, WhenReady, sent};
use crate::fields::{COLORS, Choice, QUALITIES, Segments, Stepper, Switch};
use crate::history::{Recent, human_size};
use crate::icons::Icon;
use crate::tauri::{self, NoArgs};

/// What the file picker offers. The app itself looks at the content, not the name.
const ACCEPT: &str = "application/pdf,image/jpeg,image/png,image/webp,image/bmp,image/gif";
/// Bytes per message to the app.
const PIECE: u32 = 1024 * 1024;

#[derive(Serialize)]
struct TestPageArgs<'a> {
    settings: &'a PrintSettings,
}

#[derive(Serialize)]
struct StartArgs<'a> {
    name: &'a str,
    size: u64,
}

#[derive(Serialize)]
struct AddArgs {
    id: u32,
    piece: String,
}

#[derive(Serialize)]
struct FileArgs {
    id: u32,
}

#[derive(Serialize)]
struct PreviewArgs<'a> {
    id: u32,
    page: u32,
    settings: &'a FileSettings,
}

#[derive(Serialize)]
struct PrintFileArgs<'a> {
    id: u32,
    settings: &'a FileSettings,
}

/// Lives in the app, not the tab, so the file stays put while the user looks at another tab.
#[derive(Clone, Copy)]
pub struct PrintState {
    file: RwSignal<Option<FileInfo>>,
    /// Name of the file being read.
    loading: RwSignal<Option<String>>,
    settings: RwSignal<FileSettings>,
    /// Which of the selected pages the preview shows, from 0.
    shown: RwSignal<usize>,
    /// The fronts of a two-sided print are out; the user is turning the paper over.
    turning: RwSignal<bool>,
    /// Counts the files picked, so a slow one that was replaced does not come back.
    picked: StoredValue<u32>,
}

impl PrintState {
    pub fn new() -> Self {
        Self {
            file: RwSignal::new(None),
            loading: RwSignal::new(None),
            settings: RwSignal::new(FileSettings::default()),
            shown: RwSignal::new(0),
            turning: RwSignal::new(false),
            picked: StoredValue::new(0),
        }
    }

    /// Opens a file the user picked or dropped.
    pub fn load(self, app: App, source: web_sys::File) {
        let name = source.name();
        self.open(app, name, async move { send(&source).await.map(Some) });
    }

    /// Opens the file another app handed over, if there is one.
    pub fn take_incoming(self, app: App) {
        spawn_local(async move {
            match tauri::invoke::<Option<FileInfo>>("file_incoming", &NoArgs {}).await {
                Ok(None) => {}
                answer => self.open(app, String::new(), async move { answer }),
            }
        });
    }

    /// Opens a file printed before.
    pub fn reopen(self, app: App, id: u64, name: String) {
        #[derive(Serialize)]
        struct Args {
            id: u64,
        }
        self.open(app, name, async move {
            tauri::invoke("history_file", &Args { id }).await.map(Some)
        });
    }

    /// Shows `name` as soon as `opening` has it ready.
    pub fn open(
        self,
        app: App,
        name: String,
        opening: impl Future<Output = Result<Option<FileInfo>, String>> + 'static,
    ) {
        self.picked.update_value(|n| *n += 1);
        let turn = self.picked.get_value();
        self.file.set(None);
        self.turning.set(false);
        self.loading.set(Some(name.clone()));
        app.notice.set(None);
        app.tab.set(Tab::Print);
        spawn_local(async move {
            let opened = opening.await;
            if self.picked.get_value() != turn {
                return;
            }
            self.loading.set(None);
            match opened {
                Ok(info) => {
                    self.shown.set(0);
                    // The paper and quality stay as they are; the rest depends on the file.
                    self.settings.update(|s| {
                        s.pages.clear();
                        s.orientation = Orientation::Auto;
                        s.scale = Scale::Fit;
                        s.print.duplex = Duplex::Off;
                        s.print.copies = 1;
                    });
                    self.file.set(info);
                }
                Err(err) => {
                    let text = if name.is_empty() {
                        err
                    } else {
                        format!("{name}: {err}.")
                    };
                    app.notice.set(Some(Notice {
                        tab: Tab::Print,
                        good: false,
                        text,
                        open: None,
                    }));
                }
            }
        });
    }

    fn close(self, app: App) {
        self.turning.set(false);
        app.notice.set(None);
        if let Some(file) = self.file.get_untracked() {
            self.file.set(None);
            spawn_local(async move {
                let _ = tauri::invoke::<()>("file_close", &FileArgs { id: file.id }).await;
            });
        }
    }

    /// Prints one run: everything, or one side of the sheets.
    fn print(self, app: App, id: u32, side: Side) {
        let mut settings = self.settings.get_untracked();
        settings.side = side;
        app.run(Task::Print, async move {
            let args = PrintFileArgs {
                id,
                settings: &settings,
            };
            let answer = tauri::invoke::<JobOutcome>("print_file", &args).await;
            let more = side == Side::Front && matches!(&answer, Ok(out) if !out.cancelled);
            self.turning.set(more);
            let both = side == Side::Back && matches!(&answer, Ok(out) if !out.cancelled);
            let mut notice = sent(Tab::Print, "Cetak", answer);
            if both {
                notice.text = "Cetak dua sisi selesai terkirim ke printer.".into();
            }
            (!more).then_some(notice)
        });
    }
}

/// Hands the file to the app piece by piece.
async fn send(source: &web_sys::File) -> Result<FileInfo, String> {
    let unreadable = |_| "file tidak bisa dibaca".to_string();
    let size = source.size() as u64;
    let name = source.name();
    let id: u32 = tauri::invoke("file_start", &StartArgs { name: &name, size }).await?;
    let mut at = 0;
    while at < size {
        let end = (at + u64::from(PIECE)).min(size);
        let blob = source
            .slice_with_f64_and_f64(at as f64, end as f64)
            .map_err(unreadable)?;
        let buffer = JsFuture::from(blob.array_buffer())
            .await
            .map_err(unreadable)?;
        let piece = STANDARD.encode(js_sys::Uint8Array::new(&buffer).to_vec());
        tauri::invoke::<()>("file_add", &AddArgs { id, piece }).await?;
        at = end;
    }
    tauri::invoke("file_open", &FileArgs { id }).await
}

pub fn print_test_page(app: App, tab: Tab) {
    app.run(Task::Print, async move {
        let settings = PrintSettings::default();
        let args = TestPageArgs {
            settings: &settings,
        };
        let answer = tauri::invoke::<JobOutcome>("print_test_page", &args).await;
        Some(sent(tab, "Halaman uji", answer))
    });
}

#[component]
pub fn PrintPage() -> impl IntoView {
    let app = App::get();
    let state = app.print;
    let input = NodeRef::<html::Input>::new();
    let pick = Callback::new(move |()| {
        if let Some(input) = input.get_untracked() {
            input.click();
        }
    });
    let picked = move |_| {
        let Some(input) = input.get_untracked() else {
            return;
        };
        if let Some(file) = input.files().and_then(|files| files.get(0)) {
            state.load(app, file);
        }
        // Otherwise picking the same file again would not count as a change.
        input.set_value("");
    };

    view! {
        <input
            type="file"
            class="hidden"
            tabindex="-1"
            aria-hidden="true"
            accept=ACCEPT
            node_ref=input
            on:change=picked
        />
        {move || match state.file.get() {
            Some(file) if state.turning.get() && !app.is_busy() => {
                view! { <TurnPage file=file /> }.into_any()
            }
            Some(file) => view! { <FilePage file=file pick=pick /> }.into_any(),
            None => view! { <EmptyPage pick=pick /> }.into_any(),
        }}
    }
}

#[component]
fn EmptyPage(pick: Callback<()>) -> impl IntoView {
    let app = App::get();
    let state = app.print;
    view! {
        <section class="stage">
            <Head title="Cetak" subtitle="PDF, JPG, atau PNG" />
            <div class="canvas plain">
                <div class="drop">
                    {move || match state.loading.get() {
                        Some(name) => view! {
                            <strong>"Membuka file…"</strong>
                            <p>{name}</p>
                        }
                        .into_any(),
                        None => view! {
                            <strong class="with-mouse">"Seret file ke sini"</strong>
                            <strong class="with-touch">"Pilih file atau foto"</strong>
                            <p>"Pratinjau muncul sebelum dicetak"</p>
                            <button type="button" class="primary" on:click=move |_| pick.run(())>
                                "Pilih file"
                            </button>
                        }
                        .into_any(),
                    }}
                </div>
            </div>
        </section>
        <aside class="panel">
            <Recent />
            <Outcome tab=Tab::Print />
            <div class="bottom">
                <p class="hint with-mouse">
                    "Dari File Explorer: klik kanan file, pilih " <b>"Buka dengan"</b> ", lalu ValPrinter."
                </p>
                <p class="hint with-touch">
                    "Dari WhatsApp: buka file, ketuk " <b>"Bagikan"</b> ", lalu pilih ValPrinter."
                </p>
                <WhenReady>
                    <button
                        type="button"
                        class="secondary"
                        disabled=move || app.is_busy()
                        on:click=move |_| print_test_page(app, Tab::Print)
                    >
                        {move || if app.is_busy() { "Mencetak…" } else { "Cetak halaman uji" }}
                    </button>
                </WhenReady>
            </div>
        </aside>
    }
}

/// How many sheets of paper a print takes.
fn sheets(settings: &FileSettings, pages: usize) -> usize {
    let per_copy = match settings.print.duplex {
        Duplex::Off => pages,
        _ => pages.div_ceil(2),
    };
    per_copy * usize::from(settings.print.copies)
}

#[component]
fn FilePage(file: FileInfo, pick: Callback<()>) -> impl IntoView {
    let app = App::get();
    let state = app.print;
    let settings = state.settings;
    let FileInfo {
        id, kind, pages, ..
    } = file;
    let selection = Memo::new(move |_| {
        settings.with(|s| parse_pages(&s.pages, pages).map_err(|e| e.to_string()))
    });
    let printing = move || app.running.get() == Some(Task::Print);

    let about = match kind {
        FileKind::Pdf => format!("{pages} halaman · {}", human_size(file.bytes)),
        FileKind::Image => format!("Gambar · {}", human_size(file.bytes)),
    };

    view! {
        <section class="stage">
            <Head title=file.name subtitle=about>
                <button type="button" class="secondary" disabled=move || app.is_busy() on:click=move |_| pick.run(())>
                    "Ganti file"
                </button>
                <button type="button" class="secondary" disabled=move || app.is_busy() on:click=move |_| state.close(app)>
                    "Tutup"
                </button>
            </Head>
            <div class="canvas">
                <Preview id=id pages=pages selection=selection />
            </div>
        </section>
        <aside class="panel">
            {move || if printing() {
                view! { <PrintingPanel /> }.into_any()
            } else {
                view! { <Options id=id kind=kind pages=pages selection=selection /> }.into_any()
            }}
        </aside>
    }
}

#[component]
fn PrintingPanel() -> impl IntoView {
    let settings = App::get().print.settings;
    let print = settings.with_untracked(|s| s.print.clone());
    let color = COLORS.iter().find(|(c, _)| *c == print.color);
    let quality = QUALITIES.iter().find(|(q, _)| *q == print.quality);
    view! {
        <Running title="Sedang mencetak">
            <dl>
                <div><dt>"Kertas"</dt><dd>{format!("{}, {} salinan", print.media.label(), print.copies)}</dd></div>
                <div><dt>"Warna"</dt><dd>{color.map(|(_, text)| *text)}</dd></div>
                <div><dt>"Kualitas"</dt><dd>{quality.map(|(_, text)| *text)}</dd></div>
            </dl>
        </Running>
    }
}

const ORIENTATIONS: [(Orientation, &str); 3] = [
    (Orientation::Auto, "Otomatis"),
    (Orientation::Portrait, "Tegak"),
    (Orientation::Landscape, "Mendatar"),
];

fn scales(kind: FileKind) -> Vec<(Scale, String)> {
    let mut scales = vec![(Scale::Fit, "Pas halaman".to_string())];
    // An image has no size of its own to print at 100%.
    if kind == FileKind::Pdf {
        scales.push((Scale::Full, "Asli 100%".into()));
    }
    scales.push((Scale::ThreeQuarters, "75%".into()));
    scales.push((Scale::Half, "50%".into()));
    scales
}

#[component]
fn Options(
    id: u32,
    kind: FileKind,
    pages: u32,
    selection: Memo<Result<Vec<u32>, String>>,
) -> impl IntoView {
    let app = App::get();
    let state = app.print;
    let settings = state.settings;
    let chosen = move || selection.with(|pages| pages.as_ref().map_or(0, Vec::len));
    let papers = MediaSize::ALL
        .iter()
        .map(|media| (*media, media.label().to_string()))
        .collect::<Vec<_>>();
    let two_sided = move || settings.with(|s| s.print.duplex != Duplex::Off);
    let is_photo = move || settings.with(|s| s.print.media == MediaSize::Photo4R);
    let type_pages = move |ev| {
        state.shown.set(0);
        settings.update(|s| s.pages = event_target_value(&ev));
    };
    let print = move |_| {
        // One page has no back to print.
        let side = if two_sided() && chosen() > 1 {
            Side::Front
        } else {
            Side::All
        };
        state.print(app, id, side);
    };

    view! {
        <Stepper label="Salinan" value=Signal::derive(move || settings.with(|s| s.print.copies)) on_change=move |n| settings.update(|s| s.print.copies = n) />
        <Segments label="Warna" options=COLORS value=Signal::derive(move || settings.with(|s| s.print.color)) on_change=move |c| settings.update(|s| s.print.color = c) />
        <div class="pair">
            <Choice label="Kertas" options=papers value=Signal::derive(move || settings.with(|s| s.print.media)) on_change=move |m| settings.update(|s| s.print.media = m) />
            <Choice label="Skala" options=scales(kind) value=Signal::derive(move || settings.with(|s| s.scale)) on_change=move |v| settings.update(|s| s.scale = v) />
            {(pages > 1).then(|| view! {
                <label class="field">
                    <span class="label">"Halaman"</span>
                    <input
                        class="input"
                        type="text"
                        placeholder=format!("Semua (1-{pages})")
                        prop:value=move || settings.with(|s| s.pages.clone())
                        on:input=type_pages
                    />
                </label>
            })}
            <Choice label="Arah" options=ORIENTATIONS.map(|(o, text)| (o, text.to_string())).to_vec() value=Signal::derive(move || settings.with(|s| s.orientation)) on_change=move |o| settings.update(|s| s.orientation = o) />
        </div>
        <Segments label="Kualitas" options=QUALITIES value=Signal::derive(move || settings.with(|s| s.print.quality)) on_change=move |q| settings.update(|s| s.print.quality = q) />
        {(pages > 1).then(|| view! {
            <Switch
                label="Dua sisi"
                hint="Kertas dibalik manual"
                value=Signal::derive(two_sided)
                on_change=move |on| settings.update(|s| s.print.duplex = if on { Duplex::ManualLongEdge } else { Duplex::Off })
            />
        })}
        {move || is_photo().then(|| view! {
            <p class="hint">
                "Pasang kertas foto 10 × 15 cm rapat ke sisi kanan baki, sisi cetak menghadap ke depan. "
                {settings.with(|s| s.print.quality == PrintQuality::Draft).then_some("Hemat tinta tidak tersedia untuk kertas foto, jadi dicetak Normal.")}
            </p>
        })}
        {move || selection.get().err().map(|text| view! {
            <div class="box bad" role="alert">{Icon::Warning.view()}<div><p>{text}</p></div></div>
        })}
        <Outcome tab=Tab::Print />
        <div class="bottom">
            <WhenReady>
                <button
                    type="button"
                    class="primary"
                    disabled=move || app.is_busy() || chosen() == 0
                    on:click=print
                >
                    {Icon::Print.view()}
                    {move || {
                        let copies = usize::from(settings.with(|s| s.print.copies));
                        format!("Cetak {} halaman", chosen() * copies)
                    }}
                </button>
            </WhenReady>
            <p class="hint">
                {move || settings.with(|s| {
                    let sides = if two_sided() && chosen() > 1 { ", dua sisi" } else { "" };
                    format!("Siapkan {} lembar {}{sides}", sheets(s, chosen()), s.print.media.label())
                })}
            </p>
        </div>
    }
}

/// Between the two sides: how to put the paper back in.
#[component]
fn TurnPage(file: FileInfo) -> impl IntoView {
    let app = App::get();
    let state = app.print;
    let settings = state.settings.get_untracked();
    let pages = parse_pages(&settings.pages, file.pages).unwrap_or_default();
    let list = |side| {
        let numbers: Vec<String> = sheet_sides(&pages, 1, side)
            .into_iter()
            .flatten()
            .map(|page| page.to_string())
            .collect();
        match numbers.len() {
            0..=8 => numbers.join(", "),
            n => format!("{}, … {}", numbers[..6].join(", "), numbers[n - 1]),
        }
    };
    let sheets = sheets(&settings, pages.len());
    let (fronts, backs) = (list(Side::Front), list(Side::Back));
    let id = file.id;

    view! {
        <section class="stage">
            <Head title=file.name subtitle=format!("{} halaman · dua sisi", pages.len()) />
            <div class="canvas">
                <div class="turn">
                    <svg viewBox="0 0 420 200" role="img" aria-label="Tumpukan kertas dibalik, sisi kosong di depan">
                        <g fill="#fff" stroke="#c9c6bc">
                            <rect x="22" y="22" width="112" height="158" />
                            <rect x="28" y="16" width="112" height="158" />
                            <rect x="34" y="10" width="112" height="158" />
                            <rect x="274" y="22" width="112" height="158" />
                            <rect x="280" y="16" width="112" height="158" />
                            <rect x="286" y="10" width="112" height="158" />
                        </g>
                        <path d="M48 30h52M48 46h84M48 58h84M48 70h84M48 82h60M48 104h84M48 116h84M48 128h40" stroke="#b8b5ac" stroke-width="4" />
                        <path d="M172 96c18-34 58-34 76-4" fill="none" stroke="#0a6e8a" stroke-width="6" stroke-linecap="round" />
                        <path d="M250 70l0 24l-24 0" fill="none" stroke="#0a6e8a" stroke-width="6" stroke-linecap="round" stroke-linejoin="round" />
                        <text x="210" y="132" text-anchor="middle" fill="#0a6e8a" font-size="16" font-weight="600">"Balik"</text>
                    </svg>
                    <ol>
                        <li>{format!("Ambil {sheets} lembar dari baki keluar. Jangan ubah urutannya.")}</li>
                        <li>"Balik tumpukannya seperti membalik halaman buku, sisi kosong menghadap ke depan."</li>
                        <li>"Masukkan ke baki kertas dengan bagian atas halaman di bawah: tepi yang tadi keluar duluan, masuk duluan lagi."</li>
                    </ol>
                </div>
            </div>
        </section>
        <aside class="panel">
            <section class="running">
                <h2 class="turn-title">"Giliran Anda"</h2>
                <p class="big">"Balik kertas untuk sisi kedua"</p>
                <div class="halves"><i class="done"></i><i></i></div>
                <dl>
                    <div><dt>"Sudah dicetak"</dt><dd>{format!("Halaman {fronts}")}</dd></div>
                    <div><dt>"Berikutnya"</dt><dd>{format!("Halaman {backs}")}</dd></div>
                    <div><dt>"Kertas"</dt><dd>{format!("{sheets} lembar {}", settings.print.media.label())}</dd></div>
                </dl>
            </section>
            <div class="bottom">
                <WhenReady>
                    <button type="button" class="primary" on:click=move |_| state.print(app, id, Side::Back)>
                        "Lanjut, kertas sudah dibalik"
                    </button>
                </WhenReady>
                <button type="button" class="secondary" on:click=move |_| state.turning.set(false)>
                    "Berhenti di sini"
                </button>
                <p class="hint">"Printer menunggu, tidak ada batas waktu."</p>
            </div>
        </aside>
    }
}

/// The sheet of paper as it will come out, with the area the printer can reach marked.
#[component]
fn Preview(id: u32, pages: u32, selection: Memo<Result<Vec<u32>, String>>) -> impl IntoView {
    let state = App::get().print;
    let settings = state.settings;
    let picture = RwSignal::new(None::<Result<String, String>>);
    let asked = StoredValue::new(0u32);

    let shown = Memo::new(move |_| {
        let at = state.shown.get();
        selection.with(|pages| {
            let pages = pages.as_ref().ok()?;
            pages.get(at).or(pages.last()).copied()
        })
    });
    // Only what changes the picture. Copies and quality do not.
    let request = Memo::new(move |_| {
        let current = settings.get();
        let print = PrintSettings {
            media: current.print.media,
            color: current.print.color,
            ..PrintSettings::default()
        };
        shown.get().map(|page| {
            let settings = FileSettings {
                print,
                pages: String::new(),
                ..current
            };
            (page, settings)
        })
    });
    Effect::new(move |_| {
        let Some((page, settings)) = request.get() else {
            return;
        };
        asked.update_value(|n| *n += 1);
        let turn = asked.get_value();
        spawn_local(async move {
            let args = PreviewArgs {
                id,
                page,
                settings: &settings,
            };
            let answer = tauri::invoke::<String>("file_preview", &args).await;
            // The page may be gone by now, or a newer request on its way.
            if asked.try_get_value() == Some(turn) {
                picture.set(Some(answer));
            }
        });
    });

    let last =
        move || selection.with(|pages| pages.as_ref().map_or(0, |p| p.len().saturating_sub(1)));
    let at = move || state.shown.get().min(last());
    let shape = move || {
        let layout = PageLayout::preview(&settings.with(|s| s.print.clone()), 100);
        let (width, height) = layout.sheet();
        let share = |margin: u32, side: u32| f64::from(margin) * 100.0 / f64::from(side);
        format!(
            "--shape: {:.4}; --side: {:.2}%; --top: {:.2}%",
            f64::from(width) / f64::from(height),
            share(layout.left, width),
            share(layout.top, height)
        )
    };

    view! {
        <div class="preview">
            <div class="sheet" style=shape>
                {move || match picture.get() {
                    Some(Ok(url)) => view! { <img src=url alt="Pratinjau halaman" /> }.into_any(),
                    Some(Err(err)) => view! { <p>{err}</p> }.into_any(),
                    None => view! { <p>"Menyiapkan pratinjau…"</p> }.into_any(),
                }}
            </div>
            <div class="pager">
                {(pages > 1).then(|| view! {
                    <button
                        type="button"
                        aria-label="Halaman sebelumnya"
                        disabled=move || at() == 0
                        on:click=move |_| state.shown.set(at().saturating_sub(1))
                    >{Icon::Previous.view()}</button>
                })}
                <p>
                    <b>{move || {
                        let media = settings.with(|s| s.print.media.label());
                        match shown.get() {
                            Some(page) if pages > 1 => format!("Halaman {page} dari {pages}, {media}"),
                            _ => media.to_string(),
                        }
                    }}</b>
                    "Garis putus-putus: batas area cetak"
                </p>
                {(pages > 1).then(|| view! {
                    <button
                        type="button"
                        aria-label="Halaman berikutnya"
                        disabled=move || { at() >= last() }
                        on:click=move |_| state.shown.set(at() + 1)
                    >{Icon::Next.view()}</button>
                })}
            </div>
        </div>
    }
}
