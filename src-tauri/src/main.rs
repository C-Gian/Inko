#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use inko_core::app::{App, AppConfig, Reply};
use serde_json::{json, Value};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};

struct Host {
    app: Arc<App>,
    /// L'utente ha confermato la chiusura.
    leaving: AtomicBool,
    /// File passati all'avvio: si aprono quando la finestra è pronta a mostrare eventuali errori.
    waiting: Mutex<Vec<PathBuf>>,
}

/// Unico comando esposto alla finestra: tutto passa da `App::call`.
#[tauri::command]
async fn inko(handle: AppHandle, host: State<'_, Host>, cmd: String, args: Value) -> Result<Response, Value> {
    match cmd.as_str() {
        "quit" => {
            host.leaving.store(true, Ordering::SeqCst);
            handle.exit(0);
            return Ok(Response::new("null".to_string()));
        }
        "ready" => {
            let files = std::mem::take(&mut *host.waiting.lock().unwrap_or_else(|e| e.into_inner()));
            open_files(&handle, files);
            return Ok(Response::new("null".to_string()));
        }
        "theme" => {
            if let Some(w) = handle.get_webview_window("main") {
                let light = args["light"] == true;
                let _ = w.set_theme(Some(if light { tauri::Theme::Light } else { tauri::Theme::Dark }));
            }
            return Ok(Response::new("null".to_string()));
        }
        _ => {}
    }
    let app = host.app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || app.call(&cmd, &args)).await.map_err(|_| json!({ "code": "internal" }))??;
    Ok(match r {
        Reply::Json(v) => Response::new(v.to_string()),
        Reply::Bytes(b, _) => Response::new(b),
    })
}

fn files(args: impl IntoIterator<Item = String>, cwd: &std::path::Path) -> Vec<PathBuf> {
    args.into_iter().skip(1).filter(|a| !a.starts_with('-')).map(|a| cwd.join(a)).filter(|p| p.is_file()).collect()
}

fn open_files(handle: &AppHandle, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let (app, h) = (handle.state::<Host>().app.clone(), handle.clone());
    std::thread::spawn(move || {
        if let Err(mut e) = app.open(paths.clone(), None) {
            e["paths"] = json!(paths);
            let _ = h.emit("open-error", e);
        }
    });
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|h, args, cwd| {
            if let Some(w) = h.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
            open_files(h, files(args, std::path::Path::new(&cwd)));
        }))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![inko])
        .setup(|t| {
            let handle = t.handle().clone();
            let signal = Arc::new((Mutex::new(false), Condvar::new()));
            let s = signal.clone();
            let h = handle.clone();
            let app = App::start(AppConfig {
                dir: t.path().app_config_dir()?,
                notify: Arc::new(move || {
                    *s.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    s.1.notify_one();
                }),
                discover: true,
                install: Box::new(move |p| {
                    // Opzioni dell'installer: solo barra di avanzamento, riavvio alla fine, aggiornamento.
                    std::process::Command::new(p).args(["/P", "/R", "/UPDATE"]).spawn()?;
                    h.state::<Host>().leaving.store(true, Ordering::SeqCst);
                    h.exit(0);
                    Ok(())
                }),
                updates: Default::default(),
            });

            // Le modifiche allo stato arrivano a raffica: alla finestra se ne manda una ogni 60 ms al massimo.
            let (a, h) = (app.clone(), handle.clone());
            std::thread::spawn(move || loop {
                let mut dirty = signal.0.lock().unwrap_or_else(|e| e.into_inner());
                while !*dirty {
                    dirty = signal.1.wait(dirty).unwrap_or_else(|e| e.into_inner());
                }
                *dirty = false;
                drop(dirty);
                let _ = h.emit("state", a.state());
                std::thread::sleep(Duration::from_millis(60));
            });

            let light = app.light();
            t.manage(Host { app, leaving: false.into(), waiting: Mutex::new(files(std::env::args(), &std::env::current_dir().unwrap_or_default())) });
            let bg = if light { (0xE3, 0xE7, 0xEC) } else { (0x12, 0x15, 0x1C) };
            // Al centro dello spazio libero, senza finire sotto la barra delle applicazioni negli schermi bassi.
            let (mut w, mut h, mut at) = (1040.0f64, 740.0f64, None);
            if let Ok(Some(m)) = t.primary_monitor() {
                let (k, area) = (m.scale_factor(), m.work_area());
                let (aw, ah) = (area.size.width as f64 / k, area.size.height as f64 / k);
                // Bordi e barra del titolo stanno fuori dalla misura interna.
                let (bw, bh) = (16.0, 40.0);
                w = w.min(aw - bw).max(420.0);
                h = h.min(ah - bh).max(560.0);
                at = Some((area.position.x as f64 / k + ((aw - w - bw) / 2.0).max(0.0), area.position.y as f64 / k + ((ah - h - bh) / 2.0).max(0.0)));
            }
            let mut win = WebviewWindowBuilder::new(t, "main", WebviewUrl::default());
            win = match at {
                Some((x, y)) => win.position(x, y),
                None => win.center(),
            };
            win
                .title("Inko")
                .inner_size(w, h)
                .min_inner_size(420.0, 560.0)
                .theme(Some(if light { tauri::Theme::Light } else { tauri::Theme::Dark }))
                .background_color(tauri::webview::Color(bg.0, bg.1, bg.2, 255))
                .build()?;
            Ok(())
        })
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                let host = w.state::<Host>();
                if !host.leaving.load(Ordering::SeqCst) && (host.app.busy() || host.app.unsaved_scans()) {
                    api.prevent_close();
                    let _ = w.emit("close-asked", json!({ "busy": host.app.busy() }));
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("avvio di Inko non riuscito");
}
