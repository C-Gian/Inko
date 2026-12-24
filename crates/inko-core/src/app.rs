//! Tutto ciò che l'interfaccia può chiedere, dietro un solo punto d'ingresso: `call`.
//! La finestra dell'app e il ponte di sviluppo usano lo stesso codice.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::caps::Media;
use crate::doc::{parse_pages, Document};
use crate::engine::{read_json, write_json, Config, Engine};
use crate::escl::{ScanCaps, ScanError};
use crate::scan::{self, Crop, ScanQuality, Scanner, Session};
use crate::spool::{render_side, Options, Side};
use crate::update::{Source, Update};

pub enum Reply {
    Json(Value),
    Bytes(Vec<u8>, &'static str),
}

struct Open {
    id: u32,
    title: String,
    doc: Arc<Document>,
}

#[derive(Default)]
struct ScanState {
    session: Option<Session>,
    busy: bool,
    error: Option<ScanError>,
    caps: Option<(String, ScanCaps)>,
    /// Pagine non ancora salvate.
    unsaved: bool,
}

#[derive(Default)]
struct UpdateState {
    /// idle, checking, none, available, downloading, installing, error
    phase: &'static str,
    info: Option<Update>,
    received: u64,
    error: Option<Value>,
}

struct Data {
    open: Option<Open>,
    next_doc: u32,
    opening: bool,
    scan: ScanState,
    update: UpdateState,
    settings: Value,
}

pub struct AppConfig {
    pub dir: PathBuf,
    pub notify: Arc<dyn Fn() + Send + Sync>,
    pub discover: bool,
    /// Avvia l'installer scaricato e chiude l'app.
    pub install: Box<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>,
    pub updates: Source,
}

pub struct App {
    pub engine: Engine,
    data: Mutex<Data>,
    cfg: AppConfig,
    stop_scan: AtomicBool,
    stop_update: AtomicBool,
}

fn arg<T: DeserializeOwned>(a: &Value, k: &str) -> Result<T, Value> {
    T::deserialize(&a[k]).map_err(|_| json!({ "code": "bad-argument" }))
}

fn code(c: impl serde::Serialize) -> Value {
    match serde_json::to_value(c) {
        Ok(Value::String(s)) => json!({ "code": s }),
        Ok(v) => v,
        Err(_) => json!({ "code": "internal" }),
    }
}

impl App {
    pub fn start(cfg: AppConfig) -> Arc<App> {
        let _ = std::fs::create_dir_all(&cfg.dir);
        crate::log::persist(&cfg.dir.join("registro.txt"));
        crate::log::info(&format!("Inko {} avviato il {}", crate::VERSION, crate::log::today()));
        crate::temp::clean_leftovers();
        let _ = std::fs::remove_dir_all(cfg.dir.join("aggiornamento"));
        let notify = cfg.notify.clone();
        let engine = Engine::start(Config { dir: cfg.dir.clone(), notify: Box::new(move || notify()), discover: cfg.discover });
        let settings: Value = read_json(&cfg.dir.join("impostazioni.json"));
        Arc::new(App {
            engine,
            data: Mutex::new(Data {
                open: None, next_doc: 1, opening: false, scan: ScanState::default(),
                update: UpdateState { phase: "idle", ..Default::default() },
                settings: if settings.is_object() { settings } else { json!({}) },
            }),
            cfg,
            stop_scan: false.into(),
            stop_update: false.into(),
        })
    }

    fn data(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change<R>(&self, f: impl FnOnce(&mut Data) -> R) -> R {
        let r = f(&mut self.data());
        (self.cfg.notify)();
        r
    }

    pub fn light(&self) -> bool {
        self.data().settings["theme"] == "light"
    }

    /// Stampa, scansione o installazione in corso: non è il momento di chiudere o aggiornare.
    pub fn busy(&self) -> bool {
        self.engine.busy() || self.data().scan.busy
    }

    pub fn unsaved_scans(&self) -> bool {
        let d = self.data();
        d.scan.unsaved && d.scan.session.as_ref().is_some_and(|s| !s.views().is_empty())
    }

    pub fn state(&self) -> Value {
        let mut v = serde_json::to_value(self.engine.snapshot()).unwrap_or_default();
        let d = self.data();
        v["version"] = json!(crate::VERSION);
        v["canUpdate"] = json!(cfg!(windows));
        v["doc"] = match &d.open {
            Some(o) => json!({
                "id": o.id, "title": o.title, "photo": o.doc.is_photo(),
                "pages": (0..o.doc.page_count()).map(|i| o.doc.page_size(i)).collect::<Vec<_>>(),
            }),
            None => Value::Null,
        };
        v["opening"] = json!(d.opening);
        v["scan"] = json!({
            "busy": d.scan.busy, "error": d.scan.error, "caps": d.scan.caps.as_ref().map(|c| &c.1),
            "pages": d.scan.session.as_ref().map(|s| s.views()).unwrap_or_default(), "unsaved": d.scan.unsaved,
        });
        v["update"] = json!({ "phase": d.update.phase, "info": d.update.info, "received": d.update.received, "error": d.update.error });
        v["settings"] = d.settings.clone();
        v
    }

    /// Esegue un comando. Può bloccare: va chiamata fuori dal thread dell'interfaccia.
    pub fn call(self: &Arc<Self>, cmd: &str, a: &Value) -> Result<Reply, Value> {
        let e = &self.engine;
        let done = |_: ()| Ok(Reply::Json(Value::Null));
        match cmd {
            "state" => Ok(Reply::Json(self.state())),
            "select" => {
                self.change(|d| d.scan.caps = None);
                e.select(&arg::<String>(a, "id")?);
                done(())
            }
            "forget" => {
                e.forget(&arg::<String>(a, "id")?);
                done(())
            },
            "retry" => {
                e.retry();
                done(())
            },
            "add" => e.add_by_address(&arg::<String>(a, "address")?).map(|id| Reply::Json(json!(id))).map_err(code),
            "open" => self.open(arg(a, "paths")?, a["password"].as_str()).map(|_| Reply::Json(Value::Null)),
            "close" => {
                self.change(|d| d.open = None);
                done(())
            },
            "preview" => self.preview(a),
            "print" => {
                let (doc, title) = self.data().open.as_ref().map(|o| (o.doc.clone(), o.title.clone())).ok_or(json!({ "code": "no-document" }))?;
                let o: Options = arg(a, "options")?;
                parse_pages(&o.pages, doc.page_count()).ok_or(json!({ "code": "pages" }))?;
                e.print(doc, &title, o).map(|id| Reply::Json(json!(id))).ok_or(json!({ "code": "no-printer" }))
            }
            "cancel" => {
                e.cancel(arg(a, "id")?);
                done(())
            },
            "continue" => {
                e.continue_job(arg(a, "id")?);
                done(())
            },
            "dismiss" => {
                e.dismiss(arg(a, "id")?);
                done(())
            },
            "reprint" => Ok(Reply::Json(json!(e.reprint(arg(a, "id")?, arg(a, "from")?)))),
            "settings" => {
                let new: Value = arg(a, "settings")?;
                if new.is_object() {
                    write_json(&self.cfg.dir.join("impostazioni.json"), &new);
                    self.change(|d| d.settings = new);
                }
                done(())
            }
            "report" => Ok(Reply::Json(json!(crate::report::build(e)))),

            "scan-caps" => self.scan_caps().map(|c| Reply::Json(json!(c))).map_err(code),
            "scan" => self.scan(arg(a, "quality")?, arg(a, "color")?).map(Reply::Json).map_err(code),
            "scan-stop" => {
                self.stop_scan.store(true, Ordering::SeqCst);
                done(())
            },
            "scan-page" => {
                let (id, side) = (arg(a, "id")?, arg::<u32>(a, "side")?.clamp(50, 3000));
                let b = self.data().scan.session.as_ref().and_then(|s| s.preview(id, side)).ok_or(json!({ "code": "missing" }))?;
                Ok(Reply::Bytes(b, "image/jpeg"))
            }
            "scan-edit" => {
                let id: u32 = arg(a, "id")?;
                self.change(|d| {
                    let Some(s) = &mut d.scan.session else { return };
                    match a["action"].as_str() {
                        Some("crop") => {
                            if let Ok(c) = arg::<Crop>(a, "crop") {
                                s.crop(id, c);
                            }
                        }
                        Some("rotate") => s.rotate(id),
                        Some("remove") => s.remove(id),
                        Some("up") => s.shift(id, -1),
                        Some("down") => s.shift(id, 1),
                        _ => {}
                    }
                    d.scan.unsaved = true;
                });
                done(())
            }
            "scan-clear" => done(self.change(|d| (d.scan.session, d.scan.unsaved) = (None, false))),
            "scan-save" => {
                let path = PathBuf::from(arg::<String>(a, "path")?);
                let d = self.data();
                let s = d.scan.session.as_ref().ok_or(json!({ "code": "missing" }))?;
                let r = if a["format"] == "jpg" { s.save_jpg(&path).map(|v| v.len()) } else { s.save_pdf(&path).map(|_| 1) };
                drop(d);
                match r {
                    Ok(n) => {
                        self.change(|d| d.scan.unsaved = false);
                        Ok(Reply::Json(json!(n)))
                    }
                    Err(e) => {
                        crate::log::warn(&format!("salvataggio scansione: {}", e.kind()));
                        Err(json!({ "code": "save" }))
                    }
                }
            }
            // Porta le pagine scansionate nella schermata di stampa: è la fotocopia.
            "scan-print" => {
                let dir = crate::temp::Dir::new().map_err(|_| json!({ "code": "save" }))?;
                let f = dir.path().join("Copia.pdf");
                self.data().scan.session.as_ref().ok_or(json!({ "code": "missing" }))?.save_pdf(&f).map_err(|_| json!({ "code": "save" }))?;
                self.open(vec![f], None).map(|_| Reply::Json(Value::Null))
            }

            "update-check" => self.check_update().map(Reply::Json),
            "update-install" => {
                self.install_update()?;
                Ok(Reply::Json(Value::Null))
            }
            "update-stop" => {
                self.stop_update.store(true, Ordering::SeqCst);
                done(())
            },
            _ => Err(json!({ "code": "unknown-command" })),
        }
    }

    pub fn open(&self, paths: Vec<PathBuf>, password: Option<&str>) -> Result<(), Value> {
        if paths.is_empty() {
            return Ok(());
        }
        self.change(|d| d.opening = true);
        let r = std::panic::catch_unwind(|| Document::open(&paths, password));
        let title = match &paths[..] {
            [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            many => format!("{} (+{})", many[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), many.len() - 1),
        };
        self.change(|d| {
            d.opening = false;
            match r {
                Ok(Ok(doc)) => {
                    d.open = Some(Open { id: d.next_doc, title, doc: Arc::new(doc) });
                    d.next_doc += 1;
                    Ok(())
                }
                Ok(Err(e)) => {
                    crate::log::warn(&format!("apertura documento: {e:?}"));
                    Err(code(e))
                }
                Err(_) => Err(json!({ "code": "damaged" })),
            }
        })
    }

    /// Il foglio come uscirà dalla stampante: stessi margini, stessi colori, stesso codice di disegno.
    fn preview(&self, a: &Value) -> Result<Reply, Value> {
        let width = arg::<u32>(a, "width")?.clamp(80, 2400);
        let n: usize = arg(a, "sheet")?;
        let (doc, o, media, side) = if let Some(job) = a["job"].as_u64() {
            let (spec, media, side) = self.engine.job_side(job as u32, n).ok_or(json!({ "code": "no-document" }))?;
            (spec.doc, spec.options, media, side)
        } else {
            let o: Options = arg(a, "options")?;
            let doc = self.data().open.as_ref().map(|o| o.doc.clone()).ok_or(json!({ "code": "no-document" }))?;
            let pages = parse_pages(&o.pages, doc.page_count()).ok_or(json!({ "code": "pages" }))?;
            let page = *pages.get(n).ok_or(json!({ "code": "pages" }))?;
            let s = self.engine.0.lock();
            let media = s.selected.as_ref().and_then(|id| s.device(id)).and_then(|d| d.caps.clone())
                .and_then(|c| c.media(&o.media).or(c.default_media()).cloned());
            drop(s);
            (doc, o, media, Side::page(page))
        };
        let media = media.unwrap_or(Media { key: String::new(), label: "A4".into(), width: 21000, height: 29700, margins: [423; 4], borderless: false });
        let sheet = crate::doc::Sheet::new(&media, o.borderless, width as f64 / (media.width as f64 / 2540.0));
        let mut rgb = Vec::with_capacity(sheet.width as usize * sheet.height as usize * 3);
        render_side(&doc, side, &sheet, &o, (false, false), &mut |b, _| {
            rgb.extend_from_slice(b);
            Ok(())
        }).map_err(|_| json!({ "code": "damaged" }))?;
        if !o.color {
            rgb = crate::raster::to_gray(&rgb).into_iter().flat_map(|g| [g; 3]).collect();
        }
        let img = image::RgbImage::from_raw(sheet.width, sheet.height, rgb).ok_or(json!({ "code": "internal" }))?;
        // Se il contenuto è girato sul foglio, a schermo si guarda il foglio di lato: così si legge dritto.
        let turned = side.page.is_some_and(|p| sheet.place(doc.page_size(p), o.fit, o.orient).turned);
        let img = if turned { image::imageops::rotate270(&img) } else { img };
        let mut out = std::io::Cursor::new(vec![]);
        img.write_to(&mut out, image::ImageFormat::Png).map_err(|_| json!({ "code": "internal" }))?;
        Ok(Reply::Bytes(out.into_inner(), "image/png"))
    }

    fn scanner(&self) -> Option<(String, Scanner)> {
        let s = self.engine.0.lock();
        let d = s.device(s.selected.as_ref()?)?;
        let sc = match (&d.known.scanner, &d.known.wia) {
            (Some(ep), _) => Scanner::Network(ep.clone()),
            (None, Some(id)) => Scanner::Wia(id.clone()),
            _ => return None,
        };
        Some((d.known.id.clone(), sc))
    }

    fn scan_caps(&self) -> Result<ScanCaps, ScanError> {
        let (id, s) = self.scanner().ok_or(ScanError::Unsupported)?;
        if let Some((k, c)) = &self.data().scan.caps {
            if *k == id {
                return Ok(c.clone());
            }
        }
        let c = scan::caps(&s)?;
        self.change(|d| d.scan.caps = Some((id, c.clone())));
        Ok(c)
    }

    fn scan(&self, q: ScanQuality, color: bool) -> Result<Value, ScanError> {
        let (id, s) = self.scanner().ok_or(ScanError::Unsupported)?;
        let start = self.change(|d| {
            let free = !d.scan.busy && !["downloading", "installing"].contains(&d.update.phase);
            if free {
                (d.scan.busy, d.scan.error) = (true, None);
            }
            free
        });
        if !start {
            return Err(ScanError::Busy);
        }
        self.stop_scan.store(false, Ordering::SeqCst);
        let stop = || self.stop_scan.load(Ordering::SeqCst);
        let mut r = scan::acquire(&s, q, color, &stop);
        // Lo scanner di rete non risponde ma ce n'è uno installato in Windows: si prova quello.
        if matches!(r, Err(ScanError::Unreachable | ScanError::Unsupported)) && matches!(s, Scanner::Network(_)) {
            let wia = self.engine.0.lock().device(&id).and_then(|d| d.known.wia.clone());
            if let Some(w) = wia {
                r = scan::acquire(&Scanner::Wia(w), q, color, &stop);
            }
        }
        self.change(|d| {
            d.scan.busy = false;
            let r = r.and_then(|(jpeg, dpi)| {
                if d.scan.session.is_none() {
                    d.scan.session = Some(Session::new().map_err(|_| ScanError::Failed)?);
                }
                d.scan.session.as_mut().unwrap().add(&jpeg, dpi)
            });
            match r {
                Ok(id) => {
                    d.scan.unsaved = true;
                    Ok(json!(id))
                }
                Err(e) => {
                    if e != ScanError::Cancelled {
                        d.scan.error = Some(e.clone());
                    }
                    Err(e)
                }
            }
        })
    }

    fn check_update(&self) -> Result<Value, Value> {
        if ["downloading", "installing", "checking"].contains(&self.data().update.phase) {
            return Ok(Value::Null);
        }
        self.change(|d| d.update = UpdateState { phase: "checking", ..Default::default() });
        let r = self.cfg.updates.check(crate::VERSION);
        self.change(|d| match r {
            Ok(Some(u)) => {
                (d.update.phase, d.update.info) = ("available", Some(u));
                Ok(json!(true))
            }
            Ok(None) => {
                d.update.phase = "none";
                Ok(json!(false))
            }
            Err(e) => {
                (d.update.phase, d.update.error) = ("error", Some(code(e.clone())));
                Err(code(e))
            }
        })
    }

    fn install_update(&self) -> Result<(), Value> {
        let busy = || json!({ "code": "busy" });
        if self.busy() {
            return Err(busy());
        }
        let info = self.change(|d| {
            let ok = matches!(d.update.phase, "available" | "error");
            let i = d.update.info.clone().filter(|_| ok);
            if i.is_some() {
                (d.update.phase, d.update.received, d.update.error) = ("downloading", 0, None);
            }
            i
        }).ok_or(json!({ "code": "no-update" }))?;
        self.stop_update.store(false, Ordering::SeqCst);
        let back = |phase: &'static str, err: Option<Value>| self.change(|d| (d.update.phase, d.update.error) = (phase, err));
        let mut last = 0;
        let r = self.cfg.updates.download(&info, &self.cfg.dir.join("aggiornamento"), &mut |n| {
            if n - last > info.size / 100 || n == info.size {
                last = n;
                self.change(|d| d.update.received = n);
            }
        }, &|| self.stop_update.load(Ordering::SeqCst));
        let path = match r {
            Ok(p) => p,
            Err(crate::update::UpdateError::Cancelled) => {
                back("available", None);
                return Ok(());
            }
            Err(e) => {
                back("error", Some(code(e.clone())));
                return Err(code(e));
            }
        };
        // Durante lo scaricamento può essere partita una stampa: si aspetta che finisca.
        while self.busy() {
            if self.stop_update.load(Ordering::SeqCst) {
                back("available", None);
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        back("installing", None);
        crate::log::info(&format!("installo la versione {}", info.version));
        (self.cfg.install)(&path).map_err(|e| {
            crate::log::warn(&format!("installazione: {e}"));
            back("error", Some(json!({ "code": "install" })));
            json!({ "code": "install" })
        })
    }
}
