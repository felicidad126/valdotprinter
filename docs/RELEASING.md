# Membuat rilis

Workflow `.github/workflows/release.yml` dijalankan dari tombol **Run workflow** di GitHub atau dengan push tag `v*`. Ia membuat draft release, membangun installer Windows dan APK Android, lalu mengunggahnya bersama `latest.json`. Draft diperiksa dulu, lalu dipublikasikan dengan tangan; updater hanya membaca rilis yang sudah dipublikasikan.

## Sekali saja: kunci dan secrets

Ada dua kunci: kunci updater Tauri (Windows) dan keystore APK (Android). Buat keduanya di komputer sendiri, simpan di luar repo, dan cadangkan di password manager atau flashdisk. Jangan pernah meng-commit file kunci, dan jangan menempelkan kunci privat atau password di chat atau issue. Yang boleh dibagikan hanya public key updater.

Perintah di bawah untuk PowerShell di Windows; padanannya untuk Linux ditulis di bawah tiap perintah.

Untuk rilis uji coba, kedua kunci boleh dilewati dulu; workflow tetap jalan dan catatan draft menyebut apa yang kurang:

- Tanpa kunci updater: installer Windows tetap dibuat, tapi tanpa file update (`latest.json` dan `.sig`).
- Tanpa keystore: APK ditandatangani kunci sementara yang dibuat khusus untuk run itu lalu hilang. Android menolak memasang APK berkunci tim di atasnya, jadi uninstall versi uji coba itu sebelum memasang rilis berkeystore tim.
- Keystore yang diisi sebagian (misalnya alias tanpa password) tetap menghentikan workflow.

### 1. Kunci updater Tauri (Windows)

Paket update wajib ditandatangani; pemeriksaan ini tidak bisa dimatikan. Perlu Node.js.

```powershell
npx @tauri-apps/cli@2 signer generate -w "$env:USERPROFILE\.tauri\valprinter.key"
```

Di Linux: `npx @tauri-apps/cli@2 signer generate -w ~/.tauri/valprinter.key`.

Perintah ini menanyakan password (boleh kosong) lalu menulis dua file:

- `valprinter.key.pub`: public key. Salin isinya ke `plugins.updater.pubkey` di `app/tauri.conf.json`, menggantikan `GANTI_DENGAN_PUBLIC_KEY_DARI_TAURI_SIGNER_GENERATE`, lalu commit.
- `valprinter.key`: kunci privat. Isinya menjadi secret `TAURI_SIGNING_PRIVATE_KEY`.

Jika kunci privat hilang, app yang sudah terpasang tidak bisa menerima update lagi.

### 2. Keystore APK (Android)

Perlu `keytool` dari JDK. Jika belum ada, pasang dengan `winget install EclipseAdoptium.Temurin.21.JDK` lalu buka PowerShell baru. Android Studio juga membawanya di `C:\Program Files\Android\Android Studio\jbr\bin\keytool.exe`.

```powershell
keytool -genkeypair -v -keystore valprinter.jks -keyalg RSA -keysize 2048 -validity 10000 -alias valprinter
```

Isi nama dan organisasi bebas. Password keystore dipakai juga sebagai password kunci. Lalu salin keystore sebagai teks base64 ke clipboard:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes((Resolve-Path valprinter.jks))) | Set-Clipboard
```

Di Linux: `base64 -w0 valprinter.jks`, lalu salin hasilnya.

Setiap update APK wajib ditandatangani keystore yang sama; Android menolak update dari kunci lain.

### 3. Secrets di GitHub

Buka repo di GitHub, lalu Settings, Secrets and variables, Actions, **New repository secret**:

| Secret | Isi |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | isi file `valprinter.key` |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | password kunci updater; lewati jika kosong |
| `ANDROID_KEY_BASE64` | teks base64 dari langkah 2 |
| `ANDROID_KEY_ALIAS` | `valprinter` |
| `ANDROID_KEY_PASSWORD` | password keystore |

Sebelum membuat draft, workflow Release memeriksa semua secret di atas dan mencoba membuka keystore dengan alias dan password-nya. Jika ada yang kurang atau salah, workflow berhenti dengan pesan yang menyebut secret mana.

## Setiap rilis

1. Naikkan `version` di `package.json`. Ini sumber versi app (installer, APK, `latest.json`); samakan juga `[workspace.package]` di `Cargo.toml` agar rapi.
2. Commit ke `main`, lalu jalankan workflow Release dengan salah satu cara:
   - **Dari browser, tanpa Git:** buka tab Actions di repo, pilih **Release** di kiri, klik **Run workflow**, pastikan branch `main`, lalu **Run workflow**. Tag `v<versi>` dibuat otomatis dari commit itu saat draft dipublikasikan.
   - **Dengan Git:** buat tag yang sama persis dengan versinya, lalu push.

     ```bash
     git tag v0.1.0
     ```

     ```bash
     git push origin v0.1.0
     ```

   Draft dari percobaan sebelumnya untuk versi yang sama dipakai lagi, dan file di dalamnya diganti. Jika versi itu sudah punya tag atau rilis yang dipublikasikan, workflow berhenti dengan pesan: naikkan versi.
3. Tunggu workflow Release selesai. Jika gagal (misalnya ada secret yang kurang), perbaiki penyebabnya lalu klik **Re-run failed jobs** di halaman run itu, atau **Run workflow** lagi; draft yang sama dipakai. Hasilnya draft release berisi:
   - `ValPrinter_<versi>_x64-setup.exe` dan `.msi`, plus file `.sig`
   - `ValPrinter_<versi>_android_universal.apk` (berisi library arm64)
   - `latest.json`
4. Coba installer dan APK di laptop dan tablet tim, lalu tekan **Publish release**.

## Catatan Fase 1

- Installer Windows belum bertanda tangan Authenticode. Pengguna melewati SmartScreen lewat **More info**, lalu **Run anyway**. Beli sertifikat sebelum rilis ke luar tim.
- `latest.json` berisi URL ke aset di rilis ini. Endpoint updater di app memakai `releases/latest/download/latest.json`, yang selalu menunjuk rilis terbaru yang dipublikasikan.
