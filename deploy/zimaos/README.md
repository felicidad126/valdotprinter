# ValPrinter Hub di ZimaOS (Fase 2)

Belum dibuat. Rencananya:

- Crate `valprinter-hub`: server Axum dengan REST dan WebSocket, memakai `valprinter-core` dan `valprinter-usb` seperti app, dan menyajikan UI Leptos yang sama ke browser di jaringan lokal.
- Container Docker di ZimaOS dengan `/dev/bus/usb` di-mount dan aturan cgroup `c 189:* rw`, supaya printer tetap terbaca setelah dicabut-colok.
- Image di `ghcr.io/felicidad126/valprinter-hub`, dipasang lewat `docker-compose.yml` dengan metadata `x-casaos`.
