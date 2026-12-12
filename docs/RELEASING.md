# Membuat rilis

Workflow `.github/workflows/release.yml` berjalan saat tag `v*` di-push. Ia membuat draft release, membangun installer Windows dan APK Android, lalu mengunggahnya bersama `latest.json`. Draft diperiksa dulu, lalu dipublikasikan dengan tangan; updater hanya membaca rilis yang sudah dipublikasikan.

## Sekali saja: kunci dan secrets

Simpan semua kunci di luar repo. Jangan pernah meng-commit file kunci atau keystore.

### 1. Kunci updater Tauri (Windows)

Paket update wajib ditandatangani; pemeriksaan ini tidak bisa dimatikan.

```bash
npx tauri signer generate -w ~/.tauri/valprinter.key
```

- Salin isi `~/.tauri/valprinter.key.pub` ke `plugins.updater.pubkey` di `app/tauri.conf.json`, menggantikan `GANTI_DENGAN_PUBLIC_KEY_DARI_TAURI_SIGNER_GENERATE`, lalu commit.
- Di GitHub, buka Settings, Secrets and variables, Actions, lalu tambahkan:
  - `TAURI_SIGNING_PRIVATE_KEY`: isi file `~/.tauri/valprinter.key`.
  - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: password yang dipilih saat membuat kunci.

Jika kunci privat hilang, app yang sudah terpasang tidak bisa menerima update lagi.

### 2. Keystore APK (Android)

```bash
keytool -genkey -v -keystore valprinter.jks -keyalg RSA -keysize 2048 -validity 10000 -alias valprinter
```

Tambahkan secrets:

- `ANDROID_KEY_BASE64`: hasil `base64 -w0 valprinter.jks`.
- `ANDROID_KEY_ALIAS`: `valprinter`.
- `ANDROID_KEY_PASSWORD`: password keystore.

Setiap update APK wajib ditandatangani keystore yang sama; Android menolak update dari kunci lain.

## Setiap rilis

1. Naikkan `version` di `package.json`. Ini sumber versi app (installer, APK, `latest.json`); samakan juga `[workspace.package]` di `Cargo.toml` agar rapi.
2. Commit, lalu buat tag yang sama persis dengan versinya:

   ```bash
   git tag v0.1.0
   ```

   ```bash
   git push origin v0.1.0
   ```

3. Tunggu workflow Release selesai. Hasilnya draft release berisi:
   - `ValPrinter_<versi>_x64-setup.exe` dan `.msi`, plus file `.sig`
   - `ValPrinter_<versi>_android_aarch64.apk`
   - `latest.json`
4. Coba installer dan APK di laptop dan tablet tim, lalu tekan **Publish release**.

## Catatan Fase 1

- Installer Windows belum bertanda tangan Authenticode. Pengguna melewati SmartScreen lewat **More info**, lalu **Run anyway**. Beli sertifikat sebelum rilis ke luar tim.
- `latest.json` berisi URL ke aset di rilis ini. Endpoint updater di app memakai `releases/latest/download/latest.json`, yang selalu menunjuk rilis terbaru yang dipublikasikan.
