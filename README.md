# ValPrinter

App untuk print, scan, dan copy ke printer **HP DeskJet Ink Advantage 2335** (seri DeskJet 2300) lewat kabel USB, ditulis dalam Rust.

- **Fase 1** (repo ini sekarang): app native [Tauri 2](https://v2.tauri.app) untuk laptop Windows dan tablet Android/Huawei (MatePad 11.5, HarmonyOS 4.2). Dibagikan lewat GitHub Releases, tanpa Play Store.
- **Fase 2**: ValPrinter Hub, container di laptop ZimaOS yang menyala 24/7, untuk device yang tidak bisa memakai kabel USB langsung (iPhone, iPad, HarmonyOS NEXT).

## Status

Sudah terbukti di printer asli (Ink Advantage 2335), dari laptop Windows dan dari MatePad 11.5 dengan HarmonyOS 4.2: cetak PDF dan gambar, Scan, dan Copy (v0.2.0), lalu cetak dua sisi, tombol batal, Riwayat, dan "Buka dengan ValPrinter" (v0.3.0).

Belum dicoba di printer asli: kertas foto 4R (v0.3.0), serta yang baru di v0.4.0, yaitu scan beberapa halaman menjadi satu PDF, alat putar, potong, dan perjelas, serta copy kartu ID.

| Bagian | Windows | Android |
| --- | --- | --- |
| Status printer | Cari antrean HP di spooler dan scanner di WIA, tandai kalau offline, cek ulang tiap 5 detik | Daftar USB, dialog izin, buka otomatis saat printer dicolok |
| Cetak | PDF, gambar, dan halaman uji: encoder PCL3 GUI lalu job langsung ke antrean printer | Sama, dikirim lewat `nusb` |
| Scan | WIA 2.0 lewat driver scan HP: satu atau banyak halaman menjadi PDF, JPEG, atau PNG, disimpan ke Documents\ValPrinter | LEDM lewat USB: sama, disimpan ke Pictures/ValPrinter (gambar) atau Download/ValPrinter (PDF) |
| Buka dari app lain | Klik kanan file, **Buka dengan**, ValPrinter (dipasang oleh `setup.exe`, tidak mengubah program bawaan) | **Bagikan** atau **Buka dengan** dari WhatsApp, Files, atau Galeri |
| Riwayat | 100 pekerjaan terakhir dan 20 file terakhir yang dicetak, disimpan di perangkat saja | Sama |
| Copy | Scan WIA (BMP, seukuran kertas), lalu dicetak ukuran asli dan dikirim bertahap ke antrean | Scan LEDM (JPEG, seukuran kertas), lalu dicetak ukuran asli dan dikirim bertahap lewat USB |
| Update | Plugin updater Tauri dari GitHub Releases | Cek `latest.json`, tawarkan APK baru (M4) |

Di `valprinter-core`, encoder PCL3 GUI di-port dari hpcups (HPLIP): DeskJet 2300 menerima baris RGB dengan kompresi mode 10. Untuk piksel yang sama, hasilnya identik byte per byte dengan hpcups di Debian/Ubuntu; [`tools/hpcups-compare`](tools/hpcups-compare/compare.sh) mengecek itu di CI. Filter "Ernie" dari hpcups sengaja tidak dipakai (GPL-2.0, dan Debian/Ubuntu juga tidak memakainya). Klien scan LEDM (HTTP lewat USB, seperti backend SANE di HPLIP) juga ada di sini dan dites dengan printer tiruan; hasil JPEG dari printer dibungkus menjadi PDF tanpa kompres ulang, atau diubah ke PNG.

Cetak menerima PDF, JPG, dan PNG (juga WebP, BMP, dan GIF), lewat tombol **Pilih file** atau diseret ke jendela app. Pratinjau memakai kode yang sama dengan hasil cetak, jadi posisi, skala, dan arahnya sama. PDF digambar oleh [hayro](https://github.com/LaurenzV/hayro) (Rust murni, sama di Windows dan Android), sepotong demi sepotong, jadi halaman 600 dpi tidak pernah utuh di memori. Halaman mendatar diputar otomatis, foto mengikuti orientasi EXIF, dan pilihan halaman seperti `1-3, 5` atau `8-1` (urutan terbalik) didukung. PDF berkata sandi ditolak dengan pesan yang jelas. Teks yang fontnya tidak disertakan di dalam PDF dicetak dengan font pengganti.

Dua sisi dicetak dalam dua putaran: semua halaman depan dulu, lalu app meminta tumpukan kertas dibalik dan dimasukkan lagi dengan sisi kosong menghadap ke depan dan bagian atas halaman di bawah, seperti petunjuk HP. Halaman belakang yang mendatar diputar ke arah sebaliknya supaya lembarannya bisa dibalik seperti buku. Pada salinan ganda dengan jumlah halaman ganjil, lembar terakhir tiap salinan ikut lewat tanpa dicetak supaya urutannya tetap cocok.

Di Windows setiap halaman dikirim sebagai satu job, dan halaman berikutnya menunggu sampai printer mengambil yang sebelumnya. Karena itu hitungan halamannya benar, dan **Batalkan** berhenti di antara dua halaman; job yang macet dihapus dari antrean. Di Android job yang dibatalkan ditutup dengan benar, jadi kertas yang sudah ditarik tetap keluar.

Kertas foto 4R dicetak sebagai kertas foto (jenis media 5) dengan margin 3 mm. Hemat tinta tidak tersedia untuk kertas foto, sesuai PPD HP, jadi dicetak Normal.

Resolusi mengikuti PPD HPLIP untuk printer ini: Hemat tinta 300 dpi, Normal dan Terbaik 600 dpi. Grayscale memakai tinta hitam saja.

Halaman hasil scan ditahan di memori sampai disimpan, jadi beberapa halaman bisa dikumpulkan dulu, diputar, dipotong, diperjelas, atau dihapus. PDF berisi semua halaman, sedangkan JPEG dan PNG menjadi satu file per halaman. Halaman yang tidak diubah masuk ke PDF atau JPEG persis seperti hasil scan, tanpa dikompres ulang. Nama file bisa diganti (bawaannya `ValPrinter-<tanggal>-<jam>`) dan tidak pernah menimpa file lain.

Copy kartu ID men-scan kedua sisi satu per satu, lalu mencetaknya ukuran asli di satu lembar. Kartu diletakkan di sudut kanan depan kaca dengan sisi panjang sejajar tepi depan. Gambar kartu hanya ada di memori dan dihapus saat keluar dari tab Copy.

Scan di Android tidak butuh izin penyimpanan. Di Android 10 ke atas (termasuk HarmonyOS 4.2), file masuk ke Pictures/ValPrinter untuk JPEG dan PNG, dan ke Download/ValPrinter untuk PDF, jadi langsung terlihat di Galeri atau Files. Di Android 8 dan 9, file masuk ke folder app: Android/data/io.github.felicidad126.valprinter/files/Documents/ValPrinter. Resolusi dibulatkan ke resolusi terdekat yang dilaporkan scanner lewat ScanCaps. Jika scanner tidak melapor Idle (misalnya scan lain masih berjalan), app tidak membuat job dan menampilkan pesan "scanner sedang sibuk".

Di Windows, app selalu meminta BMP ke driver scan, satu-satunya format yang wajib didukung semua driver flatbed WIA, lalu membuat JPEG, PDF, atau PNG sendiri. Resolusi dan luas area disesuaikan dengan nilai yang dilaporkan driver. Jika scan gagal, pesannya menyebut langkah dan kode error; rinciannya ada di `%LOCALAPPDATA%\io.github.felicidad126.valprinter\logs`.

Copy memakai aturan mesin fotokopi: sudut kaca scanner adalah sudut kertas, ukurannya tetap 1:1, dan bagian di luar area cetak (8,4 pt dari tepi) terpotong. Scan dibuat 300 dpi (150 dpi untuk Hemat tinta). Putih kertas hasil scan (nilai 235 ke atas) dicetak tanpa tinta, jadi hasil copy tidak keabuan. F4 dan Legal lebih panjang dari kaca 2335, jadi bagian bawahnya kosong. Di Android, scan dan cetak lewat kabel yang sama, satu per satu: hasil scan tidak disimpan ke file. Jika printer berhenti menerima data selama 30 detik (biasanya kertas habis atau macet), copy dibatalkan dengan pesan untuk mengecek kertas.

## Struktur

```
valdotprinter/
├─ crates/
│  ├─ valprinter-core/               # model job, encoder PCL3 GUI, klien LEDM; tanpa I/O, bisa ke wasm
│  ├─ valprinter-document/           # PDF dan gambar menjadi baris piksel siap cetak
│  ├─ valprinter-usb/                # transport USB di atas nusb (Android lewat fd, Linux, WinUSB cadangan)
│  ├─ valprinter-win/                # Windows: spooler untuk cetak, WIA untuk scan
│  ├─ valprinter-ui/                 # UI Leptos (CSR), dibangun Trunk ke /dist
│  └─ tauri-plugin-valprinter-usb/   # plugin Tauri: izin USB dan file descriptor dari Android (Kotlin)
├─ app/                              # proyek Tauri 2
│  ├─ src/                           # command yang dipanggil UI, backend per platform
│  ├─ gen/android/                   # proyek Android (filter USB 03f0:3654, signing rilis)
│  ├─ windows/hooks.nsh              # hook installer NSIS
│  └─ tauri.conf.json
├─ tools/hpcups-compare/            # uji banding encoder dengan hpcups asli
├─ .github/workflows/                # CI dan rilis ke GitHub Releases
├─ deploy/zimaos/                    # Fase 2
└─ docs/RELEASING.md
```

## Menyiapkan lingkungan

Semua platform:

- Rust stable. `rust-toolchain.toml` memasang target `wasm32-unknown-unknown` otomatis.
- Node.js LTS, untuk Tauri CLI.
- Trunk: `cargo install trunk --locked`.

Windows: Microsoft C++ Build Tools dan WebView2 (Windows 11 sudah punya). Lihat [prasyarat Tauri](https://v2.tauri.app/start/prerequisites/).

Android: JDK 21, Android SDK (platform 37), NDK 29, dan target Rust `aarch64-linux-android`. Set `ANDROID_HOME` dan `NDK_HOME`.

## Perintah

```bash
npm install
```

Jalankan app di laptop Windows dengan hot reload:

```bash
npm run dev
```

Jalankan di tablet yang tersambung lewat `adb`:

```bash
npm run android:dev
```

Build APK arm64:

```bash
npm run android:build
```

Tes logika printer:

```bash
cargo test -p valprinter-core -p valprinter-document -p valprinter-usb
```

Tes backend Windows, dengan scanner WIA tiruan (di Windows):

```bash
cargo test -p valprinter-win
```

Bandingkan encoder dengan hpcups (Ubuntu/Debian; butuh `printer-driver-hpcups`, `cups-ppdc`, `libcups2-dev`):

```bash
tools/hpcups-compare/compare.sh
```

Lihat UI saja di browser (mode pratinjau, tanpa printer):

```bash
trunk serve
```

## Memasang

**Windows.** Unduh `ValPrinter_<versi>_x64-setup.exe` dari [Releases](https://github.com/felicidad126/valdotprinter/releases). Installer Fase 1 belum bertanda tangan, jadi SmartScreen memperingatkan: pilih **More info**, lalu **Run anyway**. Jika Smart App Control aktif di Windows 11, installer diblokir; cek statusnya di Windows Security.

**Android / Huawei.** Unduh APK dari Releases, izinkan instalasi dari sumber ini, lalu pasang. Di HarmonyOS 4.2, matikan Pure Mode (Enhanced Protection) jika APK ditolak. Colok printer ke port USB-C lewat kabel atau adaptor OTG; Android menawarkan membuka ValPrinter. Centang "Selalu buka" agar izin USB tidak ditanya lagi.

## Rilis

Lihat [docs/RELEASING.md](docs/RELEASING.md): kunci updater, keystore APK, dan cara membuat rilis dari tag.

## Lisensi

Lisensi proyek belum dipilih. Bagian yang mengikuti HPLIP tercatat di [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
