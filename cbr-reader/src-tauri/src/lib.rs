use std::{
    collections::hash_map::DefaultHasher,
    fs::{self, File},
    hash::Hasher,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::Serialize;
use tauri::{http, AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_fs::{FsExt, OpenOptions};

/// Estado del cómic abierto: páginas ya extraídas a la caché, en orden de lectura.
#[derive(Default)]
struct Book {
    id: u64,
    pages: Vec<PathBuf>,
}

#[derive(Default)]
struct AppState(Mutex<Book>);

#[derive(Serialize)]
struct Opened {
    id: u64,
    name: String,
    /// Identificador estable del archivo (tamaño + hash del inicio) para recordar la página.
    key: String,
    count: usize,
}

#[derive(Serialize, Clone)]
struct Progress {
    done: usize,
    total: Option<usize>,
}

fn is_image(name: &str) -> bool {
    let lower = name.to_lowercase();
    // Se ignoran los metadatos de macOS y los ficheros ocultos.
    if lower.split(['/', '\\']).any(|p| p == "__macosx" || p.starts_with('.')) {
        return false;
    }
    ext_of(&lower).is_some()
}

fn ext_of(name: &str) -> Option<&'static str> {
    let ext = name.rsplit('.').next()?.to_lowercase();
    ["jpg", "jpeg", "png", "gif", "webp", "avif", "bmp"]
        .into_iter()
        .find(|e| *e == ext)
}

fn mime_of(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        _ => "image/jpeg",
    }
}

#[derive(PartialEq)]
enum Kind {
    Rar,
    Zip,
}

/// Detecta el formato por los bytes iniciales, no por la extensión
/// (hay .cbr que en realidad son ZIP y al revés).
fn sniff(path: &Path) -> Result<Kind, String> {
    let mut magic = [0u8; 4];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(|e| format!("No se pudo leer el archivo: {e}"))?;
    match &magic {
        b"Rar!" => Ok(Kind::Rar),
        [b'P', b'K', ..] => Ok(Kind::Zip),
        _ => Err("Formato no soportado (se esperaba CBR/RAR o CBZ/ZIP).".into()),
    }
}

/// Extrae las imágenes de `archive` a `dir`. Devuelve (nombre dentro del cómic, fichero extraído).
fn extract(
    on_progress: impl Fn(usize, Option<usize>),
    kind: Kind,
    archive: &Path,
    dir: &Path,
) -> Result<Vec<(String, PathBuf)>, String> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let emit = on_progress;

    let save = |out: &mut Vec<(String, PathBuf)>, name: String, data: &[u8]| -> Result<(), String> {
        let ext = ext_of(&name).unwrap_or("jpg");
        let target = dir.join(format!("{:05}.{ext}", out.len()));
        File::create(&target)
            .and_then(|mut f| f.write_all(data))
            .map_err(|e| format!("No se pudo escribir en la caché: {e}"))?;
        out.push((name, target));
        Ok(())
    };

    match kind {
        Kind::Zip => {
            let mut zip = zip::ZipArchive::new(File::open(archive).map_err(|e| e.to_string())?)
                .map_err(|e| format!("ZIP no válido: {e}"))?;
            let wanted: Vec<usize> = (0..zip.len())
                .filter(|&i| {
                    zip.by_index_raw(i)
                        .map(|f| f.is_file() && is_image(f.name()))
                        .unwrap_or(false)
                })
                .collect();
            let total = wanted.len();
            for (n, i) in wanted.into_iter().enumerate() {
                let mut f = zip.by_index(i).map_err(|e| format!("Entrada dañada: {e}"))?;
                let name = f.name().to_string();
                let mut buf = Vec::with_capacity(f.size() as usize);
                f.read_to_end(&mut buf).map_err(|e| format!("Error al descomprimir: {e}"))?;
                save(&mut out, name, &buf)?;
                emit(n + 1, Some(total));
            }
        }
        Kind::Rar => {
            let mut cursor = unrar::Archive::new(archive)
                .open_for_processing()
                .map_err(|e| format!("RAR no válido: {e}"))?;
            while let Some(header) = cursor.read_header().map_err(|e| format!("RAR dañado: {e}"))? {
                let entry = header.entry();
                let name = entry.filename.to_string_lossy().to_string();
                if entry.is_file() && is_image(&name) {
                    let (data, next) = header.read().map_err(|e| format!("Error al descomprimir: {e}"))?;
                    save(&mut out, name, &data)?;
                    emit(out.len(), None);
                    cursor = next;
                } else {
                    cursor = header.skip().map_err(|e| format!("RAR dañado: {e}"))?;
                }
            }
        }
    }
    Ok(out)
}

fn load(app: &AppHandle, source: FilePath) -> Result<Opened, String> {
    let cache = app.path().app_cache_dir().map_err(|e| e.to_string())?;

    // Se copia a la caché: en Android el archivo llega como content:// y unrar necesita una ruta real.
    // (Mismo flujo en todas las plataformas.)
    let work = cache.join("comic");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let src_copy = work.join("origen.bin");
    let mut input = app
        .fs()
        .open(source.clone(), OpenOptions::new().read(true).clone())
        .map_err(|e| format!("No se pudo abrir el archivo: {e}"))?;
    let size = {
        let mut output = File::create(&src_copy).map_err(|e| e.to_string())?;
        let mut head = [0u8; 65536];
        let n = {
            let mut got = 0;
            while got < head.len() {
                match input.read(&mut head[got..]) {
                    Ok(0) => break,
                    Ok(k) => got += k,
                    Err(e) => return Err(e.to_string()),
                }
            }
            got
        };
        output.write_all(&head[..n]).map_err(|e| e.to_string())?;
        let rest = io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
        let mut h = DefaultHasher::new();
        h.write(&head[..n]);
        (n as u64 + rest, h.finish())
    };

    let kind = sniff(&src_copy)?;
    let pages_dir = work.join("paginas");
    fs::create_dir_all(&pages_dir).map_err(|e| e.to_string())?;
    let mut entries = extract(
        |done, total| {
            let _ = app.emit("open-progress", Progress { done, total });
        },
        kind,
        &src_copy,
        &pages_dir,
    )?;
    let _ = fs::remove_file(&src_copy);
    if entries.is_empty() {
        return Err("No se han encontrado imágenes dentro del archivo.".into());
    }
    entries.sort_by(|a, b| natord::compare_ignore_case(&a.0, &b.0));

    let name = match &source {
        FilePath::Path(p) => p.file_name().map(|s| s.to_string_lossy().to_string()),
        FilePath::Url(_) => None,
    }
    .unwrap_or_else(|| "Cómic".to_string());

    let state: State<AppState> = app.state();
    let mut book = state.0.lock().unwrap();
    book.id += 1;
    book.pages = entries.into_iter().map(|(_, p)| p).collect();
    Ok(Opened { id: book.id, name, key: format!("{}-{:x}", size.0, size.1), count: book.pages.len() })
}

/// Abre el selector de archivos del sistema y carga el cómic elegido.
#[tauri::command]
async fn open_comic(app: AppHandle) -> Result<Option<Opened>, String> {
    let Some(picked) = app.dialog().file().blocking_pick_file() else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || load(&app, picked).map(Some))
        .await
        .map_err(|e| e.to_string())?
}

/// Carga un cómic desde una ruta (arrastrar y soltar en escritorio).
#[tauri::command]
async fn open_path(app: AppHandle, path: String) -> Result<Opened, String> {
    tauri::async_runtime::spawn_blocking(move || load(&app, FilePath::Path(path.into())))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .manage(AppState::default())
        // Las páginas se sirven como comic://localhost/<id_libro>/<n> para que <img> las cargue directamente.
        .register_uri_scheme_protocol("comic", |ctx, request| {
            let respond = |code: u16, mime: &str, body: Vec<u8>| {
                http::Response::builder()
                    .status(code)
                    .header("Content-Type", mime)
                    .header("Access-Control-Allow-Origin", "*")
                    .body(body)
                    .unwrap()
            };
            let mut parts = request.uri().path().trim_matches('/').split('/');
            let (Some(Ok(id)), Some(Ok(idx))) = (
                parts.next().map(str::parse::<u64>),
                parts.next().map(str::parse::<usize>),
            ) else {
                return respond(400, "text/plain", b"bad request".to_vec());
            };
            let state: State<AppState> = ctx.app_handle().state();
            let path = {
                let book = state.0.lock().unwrap();
                if book.id != id { None } else { book.pages.get(idx).cloned() }
            };
            match path.and_then(|p| fs::read(&p).ok().map(|b| (mime_of(&p), b))) {
                Some((mime, bytes)) => respond(200, mime, bytes),
                None => respond(404, "text/plain", b"not found".to_vec()),
            }
        })
        .invoke_handler(tauri::generate_handler![open_comic, open_path])
        .run(tauri::generate_context!())
        .expect("error al iniciar la aplicación");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
    }

    #[test]
    fn natural_sort_and_filters() {
        let mut v = vec!["c/10.jpg", "c/2.jpg", "c/1.jpg"];
        v.sort_by(|a, b| natord::compare_ignore_case(a, b));
        assert_eq!(v, ["c/1.jpg", "c/2.jpg", "c/10.jpg"]);
        assert!(is_image("a/b.PNG") && !is_image("__MACOSX/a.jpg") && !is_image("a/.hidden.jpg") && !is_image("a/b.txt"));
    }

    #[test]
    fn extracts_rar_and_zip() {
        for (f, kind) in [("test.cbr", Kind::Rar), ("test.cbz", Kind::Zip)] {
            let src = fixture(f);
            assert!(sniff(&src).unwrap() == kind, "{f}: formato");
            let dir = std::env::temp_dir().join(format!("cbr-test-{f}"));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let calls = std::cell::Cell::new(0);
            let mut pages = extract(|_, _| calls.set(calls.get() + 1), kind, &src, &dir).unwrap();
            pages.sort_by(|a, b| natord::compare_ignore_case(&a.0, &b.0));
            let names: Vec<_> = pages.iter().map(|p| p.0.as_str()).collect();
            assert_eq!(names, ["cap/01.jpg", "cap/02.jpg", "cap/03.jpg", "cap/10.jpg", "cap/11.jpg"], "{f}");
            assert_eq!(calls.get(), 5, "{f}: progreso");
            for (_, p) in &pages {
                let b = fs::read(p).unwrap();
                assert_eq!(&b[..2], &[0xff, 0xd8], "{f}: no es un JPEG válido");
            }
        }
    }

    #[test]
    fn rejects_unknown_format() {
        let p = std::env::temp_dir().join("cbr-test-basura.bin");
        fs::write(&p, b"hola mundo").unwrap();
        assert!(sniff(&p).is_err());
    }
}
