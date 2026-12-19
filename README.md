# PoE Overlay — Ange Async Shop Assistant

Lightweight, zero-hook, ToS-safe Windows overlay for Path of Exile 2 (designed for future PoE1 expansion) built with **Rust + Tauri v2**.

## Architecture
- **Data Plane:** Zero-auth official Trade API (`securable` listings) + local SQLite ledger for price history, listing age, and offline last-seen snapshots.
- **Detection Plane:** Zero-hook Win32 foreground/bounds tracking + incremental `Client.txt` hideout watcher + tiny-ROI vision & 12×12 cell occupancy fingerprinting.
- **Render Plane:** Transparent, always-on-top, click-through overlay aligned to the Manage Shop grid + companion settings/inspector window.
