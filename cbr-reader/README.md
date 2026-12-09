# Lector CBR / CBZ

Lector de cómics en el navegador, sin servidor ni subida de archivos (usa libarchive compilado a WASM).

Uso: servir la carpeta (`python3 -m http.server` dentro de `cbr-reader/`) y abrir `index.html`.
(No funciona con `file://` por los módulos y el worker.)

Formatos: .cbr/.rar, .cbz/.zip, .cb7/.7z (RAR4 y RAR5, cifrado no soportado).

Atajos: ← → navegar · espacio avanzar · D doble página · R modo manga · F ajuste · T miniaturas · Enter pantalla completa · O abrir.
Recuerda la última página de cada cómic y tus preferencias.
