//! The print tab: pick a PDF or an image, see how it lands on the paper, print it.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use valprinter_core::job::{
    FileInfo, FileKind, FileSettings, JobOutcome, Orientation, PrintSettings, Scale, parse_pages,
};
use valprinter_core::pcl3gui::PageLayout;
use wasm_bindgen_futures::JsFuture;

use crate::app::{ColorField, CopiesField, Job, MediaField, Notice, QualityField};
use crate::tauri;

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
    /// Why the last file did not open.
    problem: RwSignal<Option<String>>,
    settings: RwSignal<FileSettings>,
    /// Which of the selected pages the preview shows, from 0.
    shown: RwSignal<usize>,
    /// The outcome of the last job, which is about the file before.
    notice: WriteSignal<Option<Notice>>,
    /// Counts the files picked, so a slow one that was replaced does not come back.
    picked: StoredValue<u32>,
}

impl PrintState {
    pub fn new(notice: WriteSignal<Option<Notice>>) -> Self {
        Self {
            file: RwSignal::new(None),
            loading: RwSignal::new(None),
            problem: RwSignal::new(None),
            settings: RwSignal::new(FileSettings::default()),
            shown: RwSignal::new(0),
            notice,
            picked: StoredValue::new(0),
        }
    }

    pub fn load(self, source: web_sys::File) {
        self.picked.update_value(|n| *n += 1);
        let turn = self.picked.get_value();
        self.file.set(None);
        self.problem.set(None);
        self.notice.set(None);
        self.loading.set(Some(source.name()));
        spawn_local(async move {
            let opened = send(&source).await;
            if self.picked.get_value() != turn {
                return;
            }
            self.loading.set(None);
            match opened {
                Ok(info) => {
                    self.shown.set(0);
                    self.settings.update(|s| {
                        s.pages.clear();
                        s.orientation = Orientation::Auto;
                        s.scale = Scale::Fit;
                    });
                    self.file.set(Some(info));
                }
                Err(err) => self.problem.set(Some(format!("{}: {err}.", source.name()))),
            }
        });
    }

    fn close(self) {
        if let Some(file) = self.file.get_untracked() {
            self.file.set(None);
            spawn_local(async move {
                let _ = tauri::invoke::<()>("file_close", &FileArgs { id: file.id }).await;
            });
        }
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

#[component]
pub fn PrintPanel(
    state: PrintState,
    busy: ReadSignal<bool>,
    run: impl Fn(Job) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let input = NodeRef::<html::Input>::new();
    let pick = move |_| {
        if let Some(input) = input.get_untracked() {
            input.click();
        }
    };
    let picked = move |_| {
        let Some(input) = input.get_untracked() else {
            return;
        };
        if let Some(file) = input.files().and_then(|files| files.get(0)) {
            state.load(file);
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
            Some(file) => view! { <FilePanel state=state file=file busy=busy run=run pick=pick /> }.into_any(),
            None => view! { <EmptyPanel state=state busy=busy run=run pick=pick /> }.into_any(),
        }}
    }
}

#[component]
fn EmptyPanel(
    state: PrintState,
    busy: ReadSignal<bool>,
    run: impl Fn(Job) + Copy + Send + Sync + 'static,
    pick: impl Fn(web_sys::MouseEvent) + Copy + Send + 'static,
) -> impl IntoView {
    let print_test = move |_| {
        let settings = PrintSettings::default();
        run(Box::pin(async move {
            let args = TestPageArgs {
                settings: &settings,
            };
            sent(tauri::invoke::<JobOutcome>("print_test_page", &args).await)
        }));
    };

    view! {
        <div class="drop">
            {move || match state.loading.get() {
                Some(name) => view! {
                    <strong>"Membuka file…"</strong>
                    <p class="muted">{name}</p>
                }
                .into_any(),
                None => view! {
                    <strong class="with-mouse">"Seret file ke sini"</strong>
                    <strong class="with-touch">"Pilih file untuk dicetak"</strong>
                    <p class="muted">"PDF, JPG, atau PNG. Pratinjau muncul sebelum dicetak."</p>
                    <button class="primary" on:click=pick>"Pilih file"</button>
                }
                .into_any(),
            }}
        </div>
        {move || state.problem.get().map(|text| view! { <p class="notice err" role="alert">{text}</p> })}
        <button class="ghost" disabled=move || busy.get() on:click=print_test>"Cetak halaman uji"</button>
    }
}

#[component]
fn FilePanel(
    state: PrintState,
    file: FileInfo,
    busy: ReadSignal<bool>,
    run: impl Fn(Job) + Copy + Send + Sync + 'static,
    pick: impl Fn(web_sys::MouseEvent) + Copy + Send + 'static,
) -> impl IntoView {
    let settings = state.settings;
    let FileInfo {
        id, kind, pages, ..
    } = file;
    let selection = Memo::new(move |_| {
        settings.with(|s| parse_pages(&s.pages, pages).map_err(|e| e.to_string()))
    });
    let sheets = move || {
        let copies = usize::from(settings.with(|s| s.print.copies));
        selection.with(|pages| pages.as_ref().map_or(0, |p| p.len() * copies))
    };

    let print = move |_| {
        let current = settings.get_untracked();
        run(Box::pin(async move {
            let args = PrintFileArgs {
                id,
                settings: &current,
            };
            sent(tauri::invoke::<JobOutcome>("print_file", &args).await)
        }));
    };

    let about = match kind {
        FileKind::Pdf => format!("{pages} halaman · {}", human_size(file.bytes)),
        FileKind::Image => format!("Gambar · {}", human_size(file.bytes)),
    };

    view! {
        <div class="file">
            <div class="file-name">
                <strong>{file.name}</strong>
                <p class="muted">{about}</p>
            </div>
            <button class="ghost" disabled=move || busy.get() on:click=pick>"Ganti file"</button>
            <button class="ghost" disabled=move || busy.get() on:click=move |_| state.close()>"Tutup"</button>
        </div>
        <div class="split">
            <Preview id=id pages=pages state=state selection=selection />
            <div class="fields">
                <div class="form">
                    <CopiesField value=Signal::derive(move || settings.with(|s| s.print.copies)) on_change=move |n| settings.update(|s| s.print.copies = n) />
                    <ColorField value=Signal::derive(move || settings.with(|s| s.print.color)) on_change=move |c| settings.update(|s| s.print.color = c) />
                    <MediaField value=Signal::derive(move || settings.with(|s| s.print.media)) on_change=move |m| settings.update(|s| s.print.media = m) />
                    <ScaleField kind=kind state=state />
                    {(pages > 1).then(|| view! { <PagesField pages=pages state=state /> })}
                    <OrientationField state=state />
                    <QualityField value=Signal::derive(move || settings.with(|s| s.print.quality)) on_change=move |q| settings.update(|s| s.print.quality = q) />
                </div>
                {move || selection.get().err().map(|text| view! { <p class="notice err" role="alert">{text}</p> })}
                <button
                    class="primary"
                    disabled=move || busy.get() || sheets() == 0
                    on:click=print
                >
                    {move || if busy.get() { "Mencetak…".to_string() } else { format!("Cetak {} halaman", sheets()) }}
                </button>
                <p class="hint">
                    {move || format!("Siapkan {} lembar {}.", sheets(), settings.with(|s| s.print.media.label()))}
                </p>
            </div>
        </div>
    }
}

/// The sheet of paper as it will come out, with the area the printer can reach marked.
#[component]
fn Preview(
    id: u32,
    pages: u32,
    state: PrintState,
    selection: Memo<Result<Vec<u32>, String>>,
) -> impl IntoView {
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
            (
                page,
                FileSettings {
                    print,
                    pages: String::new(),
                    ..current
                },
            )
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
            // The panel may be gone by now, or a newer request on its way.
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
            "aspect-ratio: {width} / {height}; --side: {:.2}%; --top: {:.2}%",
            share(layout.left, width),
            share(layout.top, height)
        )
    };

    view! {
        <div class="preview-pane">
            <div class="sheet" style=shape>
                {move || match picture.get() {
                    Some(Ok(url)) => view! { <img src=url alt="Pratinjau halaman" /> }.into_any(),
                    Some(Err(err)) => view! { <p class="muted">{err}</p> }.into_any(),
                    None => view! { <p class="muted">"Menyiapkan pratinjau…"</p> }.into_any(),
                }}
            </div>
            <div class="pager">
                {(pages > 1).then(|| view! {
                    <button
                        class="ghost"
                        aria-label="Halaman sebelumnya"
                        disabled=move || at() == 0
                        on:click=move |_| state.shown.set(at().saturating_sub(1))
                    >"‹"</button>
                })}
                <p class="muted">
                    {move || {
                        let media = settings.with(|s| s.print.media.label());
                        match shown.get() {
                            Some(page) if pages > 1 => format!("Halaman {page} dari {pages}, {media}"),
                            _ => media.to_string(),
                        }
                    }}
                </p>
                {(pages > 1).then(|| view! {
                    <button
                        class="ghost"
                        aria-label="Halaman berikutnya"
                        disabled=move || { at() >= last() }
                        on:click=move |_| state.shown.set(at() + 1)
                    >"›"</button>
                })}
            </div>
            <p class="hint">"Garis putus-putus: batas area cetak"</p>
        </div>
    }
}

#[component]
fn ScaleField(kind: FileKind, state: PrintState) -> impl IntoView {
    let settings = state.settings;
    let options: &[(&str, Scale, &str)] = match kind {
        FileKind::Pdf => &[
            ("fit", Scale::Fit, "Pas halaman"),
            ("full", Scale::Full, "Asli 100%"),
            ("three_quarters", Scale::ThreeQuarters, "75%"),
            ("half", Scale::Half, "50%"),
        ],
        // An image has no size of its own to print at 100%.
        FileKind::Image => &[
            ("fit", Scale::Fit, "Pas halaman"),
            ("three_quarters", Scale::ThreeQuarters, "75%"),
            ("half", Scale::Half, "50%"),
        ],
    };
    let change = move |ev| {
        let value = event_target_value(&ev);
        if let Some((_, scale, _)) = options.iter().find(|(name, ..)| *name == value) {
            settings.update(|s| s.scale = *scale);
        }
    };
    view! {
        <label>
            <span>"Skala"</span>
            <select on:change=change>
                {options
                    .iter()
                    .map(|&(name, scale, label)| view! {
                        <option value=name selected=move || settings.with(|s| s.scale == scale)>{label}</option>
                    })
                    .collect_view()}
            </select>
        </label>
    }
}

#[component]
fn OrientationField(state: PrintState) -> impl IntoView {
    let settings = state.settings;
    let options = [
        ("auto", Orientation::Auto, "Otomatis"),
        ("portrait", Orientation::Portrait, "Tegak"),
        ("landscape", Orientation::Landscape, "Mendatar"),
    ];
    let change = move |ev| {
        let value = event_target_value(&ev);
        if let Some((_, orientation, _)) = options.iter().find(|(name, ..)| *name == value) {
            settings.update(|s| s.orientation = *orientation);
        }
    };
    view! {
        <label>
            <span>"Arah"</span>
            <select on:change=change>
                {options
                    .map(|(name, orientation, label)| view! {
                        <option value=name selected=move || settings.with(|s| s.orientation == orientation)>{label}</option>
                    })
                    .collect_view()}
            </select>
        </label>
    }
}

#[component]
fn PagesField(pages: u32, state: PrintState) -> impl IntoView {
    let settings = state.settings;
    let change = move |ev| {
        state.shown.set(0);
        settings.update(|s| s.pages = event_target_value(&ev));
    };
    view! {
        <label>
            <span>"Halaman"</span>
            <input
                type="text"
                placeholder=format!("Semua (1-{pages})")
                prop:value=move || settings.with(|s| s.pages.clone())
                on:input=change
            />
        </label>
    }
}

fn sent(answer: Result<JobOutcome, String>) -> Notice {
    match answer {
        Ok(out) => Notice::Done(format!("Terkirim {} halaman ke printer.", out.pages)),
        Err(err) => Notice::Failed(err),
    }
}

/// File size the Indonesian way, with a decimal comma.
fn human_size(bytes: u64) -> String {
    let kb = bytes as f64 / 1024.0;
    if kb < 1000.0 {
        format!("{} KB", kb.ceil())
    } else {
        format!("{:.1} MB", kb / 1024.0).replace('.', ",")
    }
}
