# Lector CBR / CBZ

Lector de cómics para **PC y Android**. Un único proyecto [Tauri 2](https://tauri.app):

- `ui/` — interfaz (HTML/JS, sin build). También funciona sola en el navegador usando libarchive/WASM
  (`cd ui && python3 -m http.server`).
- `src-tauri/` — núcleo en Rust: abre CBR/RAR (crate `unrar`) y CBZ/ZIP (crate `zip`), detecta el formato
  por los bytes iniciales, ordena las páginas de forma natural y las sirve a la interfaz con el esquema `comic://`.

Atajos: ← → navegar · espacio avanzar · D doble página · R modo manga · F ajuste · T miniaturas · Enter pantalla completa · O abrir.
Recuerda la última página de cada cómic y tus preferencias.

## Desarrollo en PC

```bash
cd cbr-reader
npm install
npm run tauri dev        # ventana con recarga
npm run tauri build      # instalador/binario en src-tauri/target/release/bundle
cargo test --manifest-path src-tauri/Cargo.toml   # extracción RAR/ZIP
```

En Linux hacen falta `libwebkit2gtk-4.1-dev`, `build-essential`, `libxdo-dev`, `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`.

## Android

Requisitos: Android Studio (SDK + NDK), JDK 17 y los targets de Rust:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
npm run tauri android init
npm run tauri android dev      # en el móvil/emulador
npm run tauri android build --apk
```

El workflow `.github/workflows/cbr-reader.yml` compila los instaladores de escritorio y una APK de depuración (ejecutar a mano desde la pestaña Actions).

## Estado

Probado: extracción RAR4 y ZIP (tests de Rust), arranque de la app de escritorio y la interfaz en navegador.
**Sin probar**: selector de archivos y arrastrar/soltar en la app nativa, y toda la parte de Android
(en especial que `unrar` — C++ — cross-compile con el NDK). RAR5 y archivos cifrados no se han probado.
