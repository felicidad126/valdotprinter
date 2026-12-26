//! The scan tab: scan page after page, tidy them up, then save them as one file.

use leptos::ev::PointerEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use valprinter_core::job::{
    ColorMode, Crop, FileInfo, PageChoice, PageEdit, ScanFormat, ScanOutcome, ScanSettings,
    ScannedPage, Task,
};
use valprinter_core::media::MediaSize;
use wasm_bindgen::JsCast;

use crate::app::{App, Head, Notice, Outcome, Tab, WhenReady};
use crate::fields::{COLORS, Choice, Segments, sizes};
use crate::icons::Icon;
use crate::tauri::{self, NoArgs};

#[derive(Serialize)]
struct ScanArgs<'a> {
    settings: &'a ScanSettings,
}

#[derive(Serialize)]
struct PageArgs {
    id: u32,
}

#[derive(Serialize, PartialEq)]
struct SaveArgs {
    pages: Vec<PageChoice>,
    name: String,
    format: ScanFormat,
}

#[derive(Serialize)]
struct PrintArgs {
    pages: Vec<PageChoice>,
    name: String,
}

const FORMATS: &[(ScanFormat, &str)] = &[
    (ScanFormat::Pdf, "PDF"),
    (ScanFormat::Jpeg, "JPEG"),
    (ScanFormat::Png, "PNG"),
];

const RESOLUTIONS: &[(u32, &str)] = &[(150, "150 dpi"), (300, "300 dpi"), (600, "600 dpi")];

/// A scanned page on the screen.
#[derive(Clone, Copy, PartialEq)]
struct Sheet {
    about: ScannedPage,
    edit: RwSignal<PageEdit>,
    /// Turned and cleared up, but not cut.
    picture: RwSignal<Option<String>>,
}

impl Sheet {
    fn new(about: ScannedPage, edit: PageEdit) -> Self {
        let sheet = Self {
            about,
            edit: RwSignal::new(edit),
            picture: RwSignal::new(None),
        };
        sheet.draw();
        sheet
    }

    /// Fetches the picture for the page as it is edited now.
    fn draw(self) {
        spawn_local(async move {
            let edit = self.edit.get_untracked();
            let args = PageChoice {
                id: self.about.id,
                edit,
            };
            let url = tauri::invoke::<String>("scan_preview", &args).await;
            // An edit since then draws its own picture.
            let same = |now: PageEdit| (now.turns, now.clear) == (edit.turns, edit.clear);
            if self.edit.try_get_untracked().is_some_and(same) {
                self.picture.set(url.ok());
            }
        });
    }

    /// Signals live as long as the app, so a page that goes lets go of its picture.
    fn forget(self) {
        self.picture.set(None);
    }

    /// Width by height as turned.
    fn shape(self) -> f64 {
        let ScannedPage { width, height, .. } = self.about;
        let shape = f64::from(width) / f64::from(height);
        if self.edit.get().turns % 2 == 1 {
            1.0 / shape
        } else {
            shape
        }
    }
}

/// Lives in the app, so a stack of pages survives a look at another tab.
#[derive(Clone, Copy)]
pub struct ScanState {
    settings: RwSignal<ScanSettings>,
    pages: RwSignal<Vec<Sheet>>,
    /// Id of the page in the middle.
    shown: RwSignal<u32>,
    name: RwSignal<String>,
    /// Whether everything on the screen is in a file.
    saved: RwSignal<bool>,
    saving: RwSignal<bool>,
}

impl ScanState {
    pub fn new() -> Self {
        Self {
            settings: RwSignal::new(ScanSettings::default()),
            pages: RwSignal::new(Vec::new()),
            shown: RwSignal::new(0),
            name: RwSignal::new(String::new()),
            saved: RwSignal::new(false),
            saving: RwSignal::new(false),
        }
    }

    fn scan(self, app: App) {
        app.run(Task::Scan, async move {
            let settings = self.settings.get_untracked();
            let args = ScanArgs {
                settings: &settings,
            };
            match tauri::invoke::<ScannedPage>("scan_page", &args).await {
                Ok(page) => {
                    if self.pages.with_untracked(Vec::is_empty) {
                        self.name.set(default_name());
                    }
                    let sheet = Sheet::new(page, PageEdit::for_scan(settings.media));
                    self.pages.update(|pages| pages.push(sheet));
                    self.shown.set(page.id);
                    self.saved.set(false);
                    None
                }
                Err(text) => Some(problem(text)),
            }
        });
    }

    /// Something changed, so an earlier file no longer has it all.
    fn touch(self, app: App) {
        self.saved.set(false);
        app.notice.set(None);
    }

    fn choices(self) -> Vec<PageChoice> {
        self.pages.with_untracked(|pages| {
            pages
                .iter()
                .map(|page| PageChoice {
                    id: page.about.id,
                    edit: page.edit.get_untracked(),
                })
                .collect()
        })
    }

    fn to_save(self) -> SaveArgs {
        SaveArgs {
            pages: self.choices(),
            name: self.name.get_untracked(),
            format: self.settings.with_untracked(|s| s.format),
        }
    }

    fn save(self, app: App) {
        self.saving.set(true);
        app.notice.set(None);
        spawn_local(async move {
            let args = self.to_save();
            let answer = tauri::invoke::<ScanOutcome>("scan_save", &args).await;
            app.load_history().await;
            self.saving.set(false);
            app.notice.set(Some(match answer {
                Ok(out) => {
                    // Not if something was changed in the meantime.
                    self.saved.set(self.to_save() == args);
                    let more = match out.files {
                        0 | 1 => String::new(),
                        files => format!(" dan {} file lainnya", files - 1),
                    };
                    let newest = app.history.with_untracked(|h| h.entries.first().cloned());
                    Notice {
                        tab: Tab::Scan,
                        good: true,
                        text: format!("Tersimpan: {}{more}", out.path),
                        open: newest
                            .filter(|entry| entry.open.is_some())
                            .map(|entry| entry.id),
                    }
                }
                Err(text) => problem(text),
            }));
        });
    }

    /// Opens the pages in the print tab, as they would be saved.
    fn print(self, app: App) {
        let args = PrintArgs {
            pages: self.choices(),
            name: self.name.get_untracked(),
        };
        let name = args.name.clone();
        app.print.open(app, name, async move {
            tauri::invoke::<FileInfo>("scan_print", &args)
                .await
                .map(Some)
        });
    }

    fn remove(self, app: App, id: u32) {
        self.touch(app);
        let next = self.pages.with_untracked(|pages| {
            let at = pages.iter().position(|page| page.about.id == id)?;
            let next = pages
                .get(at + 1)
                .or(at.checked_sub(1).and_then(|at| pages.get(at)));
            next.map(|page| page.about.id)
        });
        self.shown.set(next.unwrap_or(0));
        self.pages.update(|pages| {
            pages.retain(|page| {
                let keep = page.about.id != id;
                if !keep {
                    page.forget();
                }
                keep
            });
        });
        spawn_local(async move {
            let _ = tauri::invoke::<()>("scan_remove", &PageArgs { id }).await;
        });
    }

    fn clear(self, app: App) {
        self.touch(app);
        self.pages.update(|pages| {
            for page in pages.drain(..) {
                page.forget();
            }
        });
        spawn_local(async move {
            let _ = tauri::invoke::<()>("scan_clear", &NoArgs {}).await;
        });
    }
}

fn problem(text: String) -> Notice {
    Notice {
        tab: Tab::Scan,
        good: false,
        text,
        open: None,
    }
}

/// `ValPrinter-20261231-235959`, by the clock of this device.
fn default_name() -> String {
    let now = js_sys::Date::new_0();
    format!(
        "ValPrinter-{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.get_full_year(),
        now.get_month() + 1,
        now.get_date(),
        now.get_hours(),
        now.get_minutes(),
        now.get_seconds()
    )
}

#[component]
pub fn ScanPage() -> impl IntoView {
    let state = App::get().scan;
    let empty = Memo::new(move |_| state.pages.with(Vec::is_empty));
    move || {
        if empty.get() {
            view! { <StartPage /> }.into_any()
        } else {
            view! { <ResultPage /> }.into_any()
        }
    }
}

#[component]
fn StartPage() -> impl IntoView {
    let app = App::get();
    let state = app.scan;
    let settings = state.settings;
    let hint = move || match settings.with(|s| s.dpi) {
        150 => "File kecil, cukup untuk dibaca di layar",
        600 => "Detail tinggi, scan lebih lama",
        _ => "Pas untuk dokumen dan arsip",
    };

    view! {
        <section class="stage">
            <Head title="Scan" subtitle="Beberapa halaman bisa digabung jadi satu PDF" />
            <div class="canvas">
                <Glass media=Signal::derive(move || settings.with(|s| s.media)) hint=Some("Muka dokumen ke bawah") />
            </div>
        </section>
        <aside class="panel">
            <FormatField />
            <div>
                <Segments label="Resolusi" options=RESOLUTIONS value=Signal::derive(move || settings.with(|s| s.dpi)) on_change=move |d| settings.update(|s| s.dpi = d) />
                <p class="hint">{hint}</p>
            </div>
            <Segments label="Warna" options=COLORS value=Signal::derive(move || settings.with(|s| s.color)) on_change=move |c| settings.update(|s| s.color = c) />
            <Choice label="Ukuran dokumen" options=sizes(&MediaSize::SCANS) value=Signal::derive(move || settings.with(|s| s.media)) on_change=move |m| settings.update(|s| s.media = m) />
            <Outcome tab=Tab::Scan />
            <div class="bottom">
                <WhenReady scanning=true>
                    <button type="button" class="primary" disabled=move || app.is_busy() on:click=move |_| state.scan(app)>
                        {Icon::Scan.view()}
                        {move || if app.is_busy() { "Memindai…" } else { "Scan" }}
                    </button>
                </WhenReady>
                <p class="hint">"Hasil bisa dicek dulu sebelum disimpan"</p>
            </div>
        </aside>
    }
}

#[component]
fn FormatField() -> impl IntoView {
    let app = App::get();
    let state = app.scan;
    let settings = state.settings;
    let change = move |format| {
        settings.update(|s| s.format = format);
        state.touch(app);
    };
    view! {
        <Segments label="Simpan sebagai" options=FORMATS value=Signal::derive(move || settings.with(|s| s.format)) on_change=change />
    }
}

#[component]
fn ResultPage() -> impl IntoView {
    let app = App::get();
    let state = app.scan;
    let settings = state.settings;
    let count = move || state.pages.with(Vec::len);
    let is_pdf = move || settings.with(|s| s.format == ScanFormat::Pdf);
    let current = Memo::new(move |_| {
        let id = state.shown.get();
        state.pages.with(|pages| {
            let page = pages.iter().find(|page| page.about.id == id);
            page.or(pages.first()).copied()
        })
    });
    // The first press asks, the second one does it.
    let sure = RwSignal::new(false);
    let restart = move |_| {
        if state.saved.get_untracked() || sure.get_untracked() {
            state.clear(app);
        } else {
            sure.set(true);
        }
    };
    let locked = move || app.is_busy() || state.saving.get();

    view! {
        <section class="stage">
            <header class="head">
                <div class="head-text">
                    <h1>"Hasil scan"</h1>
                    <p>{move || {
                        let color = match settings.with(|s| s.color) {
                            ColorMode::Color => "berwarna",
                            ColorMode::Grayscale => "hitam putih",
                        };
                        let dpi = current.get().map_or(0, |page| page.about.dpi);
                        format!("{} halaman · {dpi} dpi · {color}", count())
                    }}</p>
                </div>
                <button type="button" class="secondary" class:stop=move || sure.get() disabled=locked on:click=restart>
                    {move || if sure.get() { "Buang hasil ini?" } else { "Scan baru" }}
                </button>
            </header>
            <div class="canvas result">
                <ul class="pages" aria-label="Halaman hasil scan">
                    <For each=move || state.pages.get() key=|page| page.about.id let:page>
                        <li>
                            <button
                                type="button"
                                aria-label=move || format!("Lihat halaman {}", number(state, page))
                                aria-current=move || (current.get() == Some(page)).then_some("true")
                                on:click=move |_| state.shown.set(page.about.id)
                            >
                                <Picture page=page />
                                <b>{move || number(state, page)}</b>
                            </button>
                        </li>
                    </For>
                    <li>
                        <button type="button" class="more" disabled=move || locked() || !app.can_scan() on:click=move |_| state.scan(app)>
                            {Icon::Plus.view()}
                            {move || if app.is_busy() { "Memindai…" } else { "Scan lagi" }}
                        </button>
                    </li>
                </ul>
                {move || current.get().map(|page| view! { <Editor page=page /> })}
            </div>
        </section>
        <aside class="panel">
            <label class="field">
                <span class="label">"Nama file"</span>
                <input
                    class="input"
                    type="text"
                    prop:value=move || state.name.get()
                    on:input=move |ev| {
                        state.name.set(event_target_value(&ev));
                        state.touch(app);
                    }
                />
            </label>
            <div>
                <FormatField />
                <p class="hint">
                    {move || match (is_pdf(), count()) {
                        (_, 1) => "1 halaman, 1 file".to_string(),
                        (true, n) => format!("{n} halaman jadi satu file"),
                        (false, n) => format!("{n} file, satu per halaman"),
                    }}
                </p>
            </div>
            <p class="hint">
                "Folder: "
                {move || app.info.with(|info| info.as_ref().map(|info| info.scan_folder.clone()))}
            </p>
            <Outcome tab=Tab::Scan />
            <div class="bottom">
                <button type="button" class="primary" disabled=move || locked() || state.saved.get() on:click=move |_| state.save(app)>
                    {move || match (state.saving.get(), state.saved.get(), is_pdf()) {
                        (true, ..) => "Menyimpan…".to_string(),
                        (_, true, _) => "Tersimpan".to_string(),
                        (_, _, true) => "Simpan PDF".to_string(),
                        _ => format!("Simpan {} gambar", count()),
                    }}
                </button>
                <button type="button" class="secondary" disabled=locked on:click=move |_| state.print(app)>
                    {Icon::Print.view()} "Cetak"
                </button>
                <p class="hint">"Halaman berikutnya: ganti dokumen di kaca, lalu tekan Scan lagi."</p>
            </div>
        </aside>
    }
}

/// Which page this is, from 1.
fn number(state: ScanState, page: Sheet) -> usize {
    state
        .pages
        .with(|pages| pages.iter().position(|other| *other == page))
        .map_or(0, |at| at + 1)
}

/// The page as it will be saved.
#[component]
fn Picture(page: Sheet) -> impl IntoView {
    let cut = move || {
        let Crop {
            left,
            top,
            right,
            bottom,
        } = page.edit.get().crop;
        let share = |v: f32| f64::from(v) * 100.0;
        format!(
            "clip-path: inset({:.1}% {:.1}% {:.1}% {:.1}%)",
            share(top),
            share(1.0 - right),
            share(1.0 - bottom),
            share(left)
        )
    };
    move || {
        page.picture
            .get()
            .map(|url| view! { <img src=url alt="" style=cut /> })
    }
}

/// Smallest part of a page a cut may leave, as a share of its side. Any smaller and the
/// corners lie on top of each other, so a finger takes the wrong one.
const SMALLEST: f32 = 0.1;

/// A corner of the cut: whether it is the right one, and the bottom one.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Corner {
    right: bool,
    bottom: bool,
}

impl Corner {
    fn place(self, crop: &Crop) -> (f32, f32) {
        (
            if self.right { crop.right } else { crop.left },
            if self.bottom { crop.bottom } else { crop.top },
        )
    }

    fn move_to(self, crop: &mut Crop, x: f32, y: f32) {
        if self.right {
            crop.right = x.clamp(crop.left + SMALLEST, 1.0);
        } else {
            crop.left = x.clamp(0.0, crop.right - SMALLEST);
        }
        if self.bottom {
            crop.bottom = y.clamp(crop.top + SMALLEST, 1.0);
        } else {
            crop.top = y.clamp(0.0, crop.bottom - SMALLEST);
        }
    }
}

const CORNERS: [(Corner, &str); 4] = [
    (
        Corner {
            right: false,
            bottom: false,
        },
        "Sudut kiri atas",
    ),
    (
        Corner {
            right: true,
            bottom: false,
        },
        "Sudut kanan atas",
    ),
    (
        Corner {
            right: false,
            bottom: true,
        },
        "Sudut kiri bawah",
    ),
    (
        Corner {
            right: true,
            bottom: true,
        },
        "Sudut kanan bawah",
    ),
];

/// The page in large, with the tools to tidy it up.
#[component]
fn Editor(page: Sheet) -> impl IntoView {
    let app = App::get();
    let state = app.scan;
    let edit = page.edit;
    let cutting = move || edit.get().crop != Crop::default();
    let sheet = NodeRef::<leptos::html::Div>::new();
    let held = RwSignal::new(None::<Corner>);
    let sure = RwSignal::new(false);

    let turn = move |_| {
        edit.update(PageEdit::turn);
        page.draw();
        state.touch(app);
    };
    let clear = move |_| {
        edit.update(|e| e.clear = !e.clear);
        page.draw();
        state.touch(app);
    };
    let cut = move |_| {
        edit.update(|e| {
            e.crop = if e.crop == Crop::default() {
                Crop {
                    left: 0.05,
                    top: 0.05,
                    right: 0.95,
                    bottom: 0.95,
                }
            } else {
                Crop::default()
            };
        });
        state.touch(app);
    };
    let remove = move |_| {
        if sure.get_untracked() {
            state.remove(app, page.about.id);
        } else {
            sure.set(true);
        }
    };
    let hold = move |ev: PointerEvent, corner| {
        ev.prevent_default();
        // The corner follows the finger even when that leaves the page.
        if let Some(handle) = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        {
            let _ = handle.set_pointer_capture(ev.pointer_id());
        }
        held.set(Some(corner));
    };
    let drag = move |ev: PointerEvent| {
        let (Some(corner), Some(sheet)) = (held.get_untracked(), sheet.get_untracked()) else {
            return;
        };
        let area = sheet.get_bounding_client_rect();
        let x = (f64::from(ev.client_x()) - area.left()) / area.width();
        let y = (f64::from(ev.client_y()) - area.top()) / area.height();
        edit.update(|e| corner.move_to(&mut e.crop, x as f32, y as f32));
    };
    let release = move |_| {
        if held.get_untracked().is_some() {
            held.set(None);
            state.touch(app);
        }
    };
    let nudge = move |ev: web_sys::KeyboardEvent, corner: Corner| {
        let (dx, dy) = match ev.key().as_str() {
            "ArrowLeft" => (-0.01, 0.0),
            "ArrowRight" => (0.01, 0.0),
            "ArrowUp" => (0.0, -0.01),
            "ArrowDown" => (0.0, 0.01),
            _ => return,
        };
        ev.prevent_default();
        edit.update(|e| {
            let (x, y) = corner.place(&e.crop);
            corner.move_to(&mut e.crop, x + dx, y + dy);
        });
        state.touch(app);
    };
    let frame = move || {
        let Crop {
            left,
            top,
            right,
            bottom,
        } = edit.get().crop;
        format!(
            "left: {}%; top: {}%; right: {}%; bottom: {}%",
            left * 100.0,
            top * 100.0,
            (1.0 - right) * 100.0,
            (1.0 - bottom) * 100.0
        )
    };

    view! {
        <div class="editor">
            <div class="sheet scan" node_ref=sheet style=move || format!("--shape: {:.4}", page.shape())>
                {move || match page.picture.get() {
                    Some(url) => view! { <img src=url alt="Halaman hasil scan" draggable="false" /> }.into_any(),
                    None => view! { <p>"Menyiapkan halaman…"</p> }.into_any(),
                }}
                {move || cutting().then(|| view! {
                    <div class="shade"><div class="cut" style=frame></div></div>
                    <div class="corners" style=frame>
                        {CORNERS
                            .map(|(corner, label)| view! {
                                <button
                                    type="button"
                                    class="corner"
                                    class:right=corner.right
                                    class:bottom=corner.bottom
                                    aria-label=label
                                    on:pointerdown=move |ev| hold(ev, corner)
                                    on:pointermove=drag
                                    on:pointerup=release
                                    on:pointercancel=release
                                    on:keydown=move |ev| nudge(ev, corner)
                                ></button>
                            })
                            .collect_view()}
                    </div>
                })}
            </div>
            <div class="tools" role="toolbar" aria-label="Ubah halaman">
                <button type="button" on:click=turn>{Icon::Refresh.view()}"Putar"</button>
                <button type="button" aria-pressed=move || cutting().to_string() on:click=cut>{Icon::Crop.view()}"Potong"</button>
                <button type="button" aria-pressed=move || edit.get().clear.to_string() on:click=clear>{Icon::Clear.view()}"Perjelas"</button>
                <button type="button" class="bad" on:click=remove>
                    {Icon::Trash.view()}
                    {move || if sure.get() { "Yakin?" } else { "Hapus" }}
                </button>
            </div>
        </div>
    }
}

/// The scanner's glass with the document in its corner, seen from above. `hint` says how to
/// lay it there; without one, the glass may be cleared.
#[component]
pub fn Glass(
    media: Signal<MediaSize>,
    #[prop(into)] hint: Signal<Option<&'static str>>,
) -> impl IntoView {
    // The glass measures 297 × 216 mm, with its long side along the front of the printer.
    // Its corner for documents is at the front right, and they lie on their side.
    let size = move || {
        let (width, height) = media.get().tenth_mm();
        (
            (f64::from(height) / 10.0).min(297.0),
            (f64::from(width) / 10.0).min(216.0),
        )
    };
    view! {
        <div class="glass">
            <svg viewBox="-14 -14 325 244" role="img" aria-label="Dokumen di sudut kanan depan kaca scanner">
                <rect x="-14" y="-14" width="325" height="244" rx="9" fill="#3a3e48" />
                <rect x="-3" y="-3" width="303" height="222" rx="3" fill="#23262d" />
                <rect width="297" height="216" rx="1" fill="#bfd6dd" />
                <rect
                    x=move || (297.0 - size().0).to_string()
                    y=move || (216.0 - size().1).to_string()
                    width=move || size().0.to_string()
                    height=move || size().1.to_string()
                    fill="#fff"
                    stroke="#0a6e8a"
                    stroke-width="1.6"
                />
                <text
                    x=move || (297.0 - size().0 / 2.0).to_string()
                    y=move || (216.0 - size().1 / 2.0).to_string()
                    text-anchor="middle"
                    dominant-baseline="middle"
                    font-size="16"
                    font-weight="600"
                    fill="#0a6e8a"
                >
                    {move || media.get().label()}
                </text>
                <path d="M305 181v43h-43" fill="none" stroke="#e5b400" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
            <p>
                {move || match hint.get() {
                    Some(hint) => view! { {hint} ", rapat ke " <b>"sudut kanan depan kaca"</b> }.into_any(),
                    None => "Kartu boleh diangkat".into_any(),
                }}
            </p>
        </div>
    }
}
