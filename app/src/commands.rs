//! Commands the UI calls through `invoke`. Each one moves to a worker thread, because the
//! backends block on USB, the spooler, WIA, or Android's permission dialog.

use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use valprinter_core::copy;
use valprinter_core::device::PrinterStatus;
use valprinter_core::job::{
    AppInfo, CardSide, CopySettings, FileInfo, FileSettings, History, JobOutcome, PageChoice,
    PageEdit, PrintSettings, Progress, ScanFormat, ScanOutcome, ScanSettings, ScannedPage, Side,
    Task, parse_pages, sheet_sides,
};
use valprinter_core::media::MediaSize;

use crate::files::{self, Files};
use crate::history::{Record, Store};
use crate::jobs::{self, Control};
use crate::platform;
use crate::scans::{self, Scans};

type CmdResult<T> = Result<T, String>;

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

/// The history. Set up by whoever needs it first: the screen may ask before the app is done
/// starting.
fn store(app: &AppHandle) -> State<'_, Store> {
    if app.try_state::<Store>().is_none() {
        let folder = app
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("valprinter"));
        app.manage(Store::new(folder));
    }
    app.state()
}

/// Work that reads a file from outside. It gets a thread with room for deeply nested PDFs,
/// and if a damaged file crashes the decoder the user sees an error and the app lives on.
async fn reading_file<T: Send + 'static>(
    work: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    blocking(move || {
        std::thread::Builder::new()
            .name("file".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(work)
            .map_err(|e| e.to_string())?
            .join()
            .unwrap_or_else(|_| {
                log::error!("the file's decoder crashed");
                Err("file ini tidak bisa dibaca. Mungkin rusak".into())
            })
    })
    .await
}

#[tauri::command]
pub async fn printer_status(app: AppHandle) -> CmdResult<PrinterStatus> {
    blocking(move || platform::printer_status(&app)).await
}

#[tauri::command]
pub async fn request_usb_permission(app: AppHandle) -> CmdResult<bool> {
    blocking(move || platform::request_usb_permission(&app)).await
}

#[tauri::command]
pub async fn print_test_page(app: AppHandle, settings: PrintSettings) -> CmdResult<JobOutcome> {
    settings.validate().map_err(|e| e.to_string())?;
    blocking(move || {
        let control = app.state::<Control>();
        let count = u32::from(settings.copies);
        control.start(count);
        let result = platform::print(
            &app,
            jobs::TEST_PAGE,
            settings.quality,
            count,
            &control,
            &|sheets, control, sink| jobs::test_page(&settings, sheets, control, sink),
        );
        let record = Record {
            task: Task::Print,
            name: "Halaman uji",
            planned: count,
            side: Side::All,
            file: None,
        };
        store(&app).print(&record, &result);
        result
    })
    .await
}

/// How far the running job is.
#[tauri::command]
pub fn job_progress(control: State<Control>) -> Progress {
    control.progress()
}

#[tauri::command]
pub fn job_cancel(control: State<Control>) {
    control.cancel();
}

/// Announces a file of `size` bytes. Its content follows through [`file_add`].
#[tauri::command]
pub async fn file_start(app: AppHandle, name: String, size: u64) -> CmdResult<u32> {
    app.state::<Files>().start(name, size)
}

#[tauri::command]
pub async fn file_add(app: AppHandle, id: u32, piece: String) -> CmdResult<()> {
    app.state::<Files>().add(id, &piece)
}

#[tauri::command]
pub async fn file_open(app: AppHandle, id: u32) -> CmdResult<FileInfo> {
    reading_file(move || app.state::<Files>().open(id)).await
}

#[tauri::command]
pub async fn file_close(app: AppHandle, id: u32) {
    app.state::<Files>().close(id);
}

#[tauri::command]
pub async fn file_preview(
    app: AppHandle,
    id: u32,
    page: u32,
    settings: FileSettings,
) -> CmdResult<String> {
    reading_file(move || files::preview(&*app.state::<Files>().get(id)?, page, &settings)).await
}

#[tauri::command]
pub async fn print_file(app: AppHandle, id: u32, settings: FileSettings) -> CmdResult<JobOutcome> {
    settings.print.validate().map_err(|e| e.to_string())?;
    reading_file(move || {
        let file = app.state::<Files>().get(id)?;
        let pages =
            parse_pages(&settings.pages, file.document.pages()).map_err(|e| e.to_string())?;
        let sides = sheet_sides(&pages, settings.print.copies, settings.side);
        let title = format!("ValPrinter - {}", file.name);
        let control = app.state::<Control>();
        control.start(sides.len() as u32);
        let result = platform::print(
            &app,
            &title,
            settings.print.quality,
            sides.len() as u32,
            &control,
            &|sheets, control, sink| {
                jobs::file(
                    &settings,
                    &file.document,
                    &title,
                    &sides[sheets],
                    control,
                    sink,
                )
            },
        )
        .map(|out| JobOutcome {
            pages: jobs::pages(&sides, out.pages),
            ..out
        });
        let record = Record {
            task: Task::Print,
            name: &file.name,
            planned: pages.len() as u32 * u32::from(settings.print.copies),
            side: settings.side,
            file: Some(&file.bytes),
        };
        store(&app).print(&record, &result);
        result
    })
    .await
}

/// The file another program or app handed over, if there is one.
#[tauri::command]
pub async fn file_incoming(app: AppHandle) -> CmdResult<Option<FileInfo>> {
    reading_file(move || {
        platform::incoming(&app)?
            .map(|(name, bytes)| {
                app.state::<Files>()
                    .insert(name.clone(), bytes)
                    .map_err(|e| format!("{name}: {e}"))
            })
            .transpose()
    })
    .await
}

/// Scans one page and keeps it until it is saved.
#[tauri::command]
pub async fn scan_page(app: AppHandle, settings: ScanSettings) -> CmdResult<ScannedPage> {
    settings.validate().map_err(|e| e.to_string())?;
    reading_file(move || {
        let scans = app.state::<Scans>();
        scans.is_full()?;
        let result = platform::scan(&app, &settings).and_then(|scan| scans.add(scan));
        if let Err(err) = &result {
            store(&app).scan(&scan_record(1), &Err(err.clone()));
        }
        result
    })
    .await
}

fn scan_record(pages: u32) -> Record<'static> {
    Record {
        task: Task::Scan,
        name: "Scan",
        planned: pages,
        side: Side::All,
        file: None,
    }
}

#[tauri::command]
pub async fn scan_preview(app: AppHandle, id: u32, edit: PageEdit) -> CmdResult<String> {
    blocking(move || app.state::<Scans>().preview(id, &edit)).await
}

#[tauri::command]
pub async fn scan_remove(app: AppHandle, id: u32) {
    app.state::<Scans>().remove(id);
}

#[tauri::command]
pub async fn scan_clear(app: AppHandle) {
    app.state::<Scans>().clear();
}

/// Saves the chosen pages under `name`. They stay open, to save them another way too.
#[tauri::command]
pub async fn scan_save(
    app: AppHandle,
    pages: Vec<PageChoice>,
    name: String,
    format: ScanFormat,
) -> CmdResult<ScanOutcome> {
    reading_file(move || {
        let count = pages.len() as u32;
        let result = app
            .state::<Scans>()
            .files(&pages, format)
            .and_then(|files| {
                let stem = scans::file_stem(&name);
                let saved = platform::save_scans(&app, &stem, format, &files)?;
                Ok(ScanOutcome {
                    path: saved.path,
                    pages: count,
                    files: files.len() as u32,
                    open: saved.open,
                })
            });
        store(&app).scan(&scan_record(count), &result);
        result
    })
    .await
}

/// Hands the chosen pages to the print tab.
#[tauri::command]
pub async fn scan_print(
    app: AppHandle,
    pages: Vec<PageChoice>,
    name: String,
) -> CmdResult<FileInfo> {
    reading_file(move || {
        let mut files = app.state::<Scans>().files(&pages, ScanFormat::Pdf)?;
        let name = format!("{}.pdf", scans::file_stem(&name));
        app.state::<Files>().insert(name, files.swap_remove(0))
    })
    .await
}

/// Scans one side of an ID card and returns its picture.
#[tauri::command]
pub async fn card_scan(
    app: AppHandle,
    settings: CopySettings,
    side: CardSide,
) -> CmdResult<String> {
    reading_file(move || {
        let (mut scan, _) = copy::plan(&settings);
        scan.media = MediaSize::Card;
        let page = platform::scan(&app, &scan)?;
        app.state::<Scans>().set_side(side, page)
    })
    .await
}

/// Turns one side of the card around and returns its new picture.
#[tauri::command]
pub async fn card_turn(app: AppHandle, side: CardSide) -> CmdResult<String> {
    blocking(move || app.state::<Scans>().turn_side(side)).await
}

#[tauri::command]
pub async fn card_clear(app: AppHandle) {
    app.state::<Scans>().clear_card();
}

/// Prints both sides of the card on one sheet, once per copy.
#[tauri::command]
pub async fn card_copy(app: AppHandle, settings: CopySettings) -> CmdResult<JobOutcome> {
    blocking(move || {
        let (_, print) = copy::plan(&settings);
        print.validate().map_err(|e| e.to_string())?;
        let sheet = app.state::<Scans>().card_sheet(print.media)?;
        let control = app.state::<Control>();
        let count = u32::from(print.copies);
        control.start(count);
        let result = platform::print(
            &app,
            jobs::COPY,
            print.quality,
            count,
            &control,
            &|sheets, control, sink| jobs::copy(&print, &sheet, sheets, control, sink),
        );
        let record = Record {
            task: Task::Copy,
            name: "Kartu ID",
            planned: count,
            side: Side::All,
            file: None,
        };
        store(&app).print(&record, &result);
        result
    })
    .await
}

#[tauri::command]
pub async fn copy(app: AppHandle, settings: CopySettings) -> CmdResult<JobOutcome> {
    blocking(move || {
        let control = app.state::<Control>();
        let count = u32::from(settings.copies.max(1));
        control.start(count);
        let result = platform::copy(&app, &settings, &control);
        let record = Record {
            task: Task::Copy,
            name: "Copy",
            planned: count,
            side: Side::All,
            file: None,
        };
        store(&app).print(&record, &result);
        result
    })
    .await
}

#[tauri::command]
pub async fn history(app: AppHandle) -> CmdResult<History> {
    blocking(move || Ok(store(&app).load())).await
}

#[tauri::command]
pub async fn history_clear(app: AppHandle) -> CmdResult<()> {
    blocking(move || {
        store(&app)
            .clear()
            .map_err(|e| format!("riwayat gagal dihapus: {e}"))
    })
    .await
}

/// Opens a printed file from the history, to print it again.
#[tauri::command]
pub async fn history_file(app: AppHandle, id: u64) -> CmdResult<FileInfo> {
    reading_file(move || {
        let history = store(&app);
        let entry = history.entry(id).ok_or(GONE)?;
        let bytes = history.file(id).map_err(|_| GONE)?;
        app.state::<Files>().insert(entry.name, bytes)
    })
    .await
}

/// Shows a scan from the history in another program.
#[tauri::command]
pub async fn history_open(app: AppHandle, id: u64) -> CmdResult<()> {
    blocking(move || {
        let entry = store(&app).entry(id);
        let target = entry.and_then(|e| e.open).ok_or(GONE)?;
        platform::open(&app, &target)
    })
    .await
}

const GONE: &str = "file ini sudah tidak disimpan. Pilih filenya lagi";

#[tauri::command]
pub async fn app_info(app: AppHandle) -> CmdResult<AppInfo> {
    blocking(move || {
        Ok(AppInfo {
            version: app.package_info().version.to_string(),
            android: cfg!(target_os = "android"),
            scan_folder: platform::scan_folder(&app),
        })
    })
    .await
}

#[tauri::command]
pub async fn open_scan_folder(app: AppHandle) -> CmdResult<()> {
    blocking(move || platform::open_scan_folder(&app)).await
}

const RELEASES: &str = "https://github.com/felicidad126/valdotprinter/releases";

#[tauri::command]
pub async fn open_releases(app: AppHandle) -> CmdResult<()> {
    app.opener()
        .open_url(RELEASES, None::<&str>)
        .map_err(|e| format!("browser tidak bisa dibuka: {e}"))
}

/// The end of the app's log, to send along with a problem.
#[tauri::command]
pub async fn read_log(app: AppHandle) -> CmdResult<String> {
    const LINES: usize = 300;
    blocking(move || {
        let folder = app.path().app_log_dir().map_err(|e| e.to_string())?;
        let newest = std::fs::read_dir(&folder)
            .map_err(|e| format!("log tidak bisa dibaca: {e}"))?
            .flatten()
            .filter(|file| file.path().extension().is_some_and(|e| e == "log"))
            .max_by_key(|file| file.metadata().and_then(|m| m.modified()).ok())
            .ok_or("belum ada log")?;
        let log = std::fs::read(newest.path()).map_err(|e| e.to_string())?;
        let log = String::from_utf8_lossy(&log);
        let lines: Vec<&str> = log.lines().collect();
        Ok(lines[lines.len().saturating_sub(LINES)..].join("\n"))
    })
    .await
}
