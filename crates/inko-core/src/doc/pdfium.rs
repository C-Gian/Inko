//! Ponte minimo verso PDFium, caricato a runtime. Tutte le chiamate passano da un unico
//! lucchetto: PDFium non è pensato per più thread.

use libloading::Library;
use std::ffi::{c_char, c_int, c_ulong, c_void, CString};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use super::{Band, DocError, Placement};

type Doc = *mut c_void;
type Page = *mut c_void;
type Bitmap = *mut c_void;
type Form = *mut c_void;

struct Api {
    _lib: Library,
    load_mem: unsafe extern "C" fn(*const c_void, usize, *const c_char) -> Doc,
    last_error: unsafe extern "C" fn() -> c_ulong,
    close_doc: unsafe extern "C" fn(Doc),
    page_count: unsafe extern "C" fn(Doc) -> c_int,
    load_page: unsafe extern "C" fn(Doc, c_int) -> Page,
    page_width: unsafe extern "C" fn(Page) -> f32,
    page_height: unsafe extern "C" fn(Page) -> f32,
    close_page: unsafe extern "C" fn(Page),
    bitmap_new: unsafe extern "C" fn(c_int, c_int, c_int, *mut c_void, c_int) -> Bitmap,
    bitmap_free: unsafe extern "C" fn(Bitmap),
    render: unsafe extern "C" fn(Bitmap, Page, c_int, c_int, c_int, c_int, c_int, c_int),
    form_new: unsafe extern "C" fn(Doc, *mut c_void) -> Form,
    form_free: unsafe extern "C" fn(Form),
    form_draw: unsafe extern "C" fn(Form, Bitmap, Page, c_int, c_int, c_int, c_int, c_int, c_int),
}
// I puntatori a funzione sono usati solo tenendo il lucchetto.
unsafe impl Send for Api {}

static API: OnceLock<Result<Mutex<Api>, String>> = OnceLock::new();

fn lib_name() -> &'static str {
    if cfg!(windows) { "pdfium.dll" } else if cfg!(target_os = "macos") { "libpdfium.dylib" } else { "libpdfium.so" }
}

fn candidates() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Ok(exe) = std::env::current_exe() {
        for d in exe.ancestors().skip(1).take(5) {
            v.push(d.join(lib_name()));
            v.push(d.join("pdfium").join(lib_name()));
            v.push(d.join("vendor/pdfium").join(lib_name()));
        }
    }
    v.push(PathBuf::from("/usr/lib/Inko/pdfium").join(lib_name()));
    #[cfg(debug_assertions)]
    v.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium").join(lib_name()));
    v
}

fn api() -> Result<MutexGuard<'static, Api>, DocError> {
    let r = API.get_or_init(|| {
        let path = candidates().into_iter().find(|p| p.is_file()).ok_or("PDFium non trovato")?;
        unsafe { load(&path) }.map(Mutex::new).map_err(|e| e.to_string())
    });
    match r {
        // Un panico in un altro thread non rende PDFium inutilizzabile.
        Ok(m) => Ok(m.lock().unwrap_or_else(|e| e.into_inner())),
        Err(e) => Err(DocError::Engine(e.clone())),
    }
}

unsafe fn load(path: &std::path::Path) -> Result<Api, libloading::Error> {
    let lib = Library::new(path)?;
    macro_rules! f {
        ($n:literal) => {
            *lib.get(concat!($n, "\0").as_bytes())?
        };
    }
    let init: unsafe extern "C" fn() = f!("FPDF_InitLibrary");
    let a = Api {
        load_mem: f!("FPDF_LoadMemDocument64"),
        last_error: f!("FPDF_GetLastError"),
        close_doc: f!("FPDF_CloseDocument"),
        page_count: f!("FPDF_GetPageCount"),
        load_page: f!("FPDF_LoadPage"),
        page_width: f!("FPDF_GetPageWidthF"),
        page_height: f!("FPDF_GetPageHeightF"),
        close_page: f!("FPDF_ClosePage"),
        bitmap_new: f!("FPDFBitmap_CreateEx"),
        bitmap_free: f!("FPDFBitmap_Destroy"),
        render: f!("FPDF_RenderPageBitmap"),
        form_new: f!("FPDFDOC_InitFormFillEnvironment"),
        form_free: f!("FPDFDOC_ExitFormFillEnvironment"),
        form_draw: f!("FPDF_FFLDraw"),
        _lib: lib,
    };
    init();
    Ok(a)
}

pub struct PdfDoc {
    doc: Doc,
    form: Form,
    // PDFium legge da questa memoria finché il documento è aperto.
    _data: Arc<Vec<u8>>,
    // Struttura FPDF_FORMFILLINFO (versione 2, nessuna callback): solo zeri dopo la versione.
    _form_info: Box<[u64; 64]>,
    pub sizes: Vec<(f32, f32)>,
}
unsafe impl Send for PdfDoc {}
unsafe impl Sync for PdfDoc {}

impl PdfDoc {
    pub fn open(data: Vec<u8>, password: Option<&str>) -> Result<PdfDoc, DocError> {
        let a = api()?;
        let data = Arc::new(data);
        let pw = password.and_then(|p| CString::new(p).ok());
        unsafe {
            let doc = (a.load_mem)(data.as_ptr().cast(), data.len(), pw.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()));
            if doc.is_null() {
                return Err(match (a.last_error)() {
                    4 => DocError::Password,
                    _ => DocError::Damaged,
                });
            }
            let mut info = Box::new([0u64; 64]);
            *(info.as_mut_ptr() as *mut c_int) = 2;
            let form = (a.form_new)(doc, info.as_mut_ptr().cast());
            let n = (a.page_count)(doc).max(0);
            let mut sizes = Vec::with_capacity(n as usize);
            for i in 0..n {
                let p = (a.load_page)(doc, i);
                sizes.push(if p.is_null() { (595.0, 842.0) } else { ((a.page_width)(p), (a.page_height)(p)) });
                if !p.is_null() {
                    (a.close_page)(p);
                }
            }
            // Da qui in poi la chiusura è compito di Drop.
            let d = PdfDoc { doc, form, _data: data, _form_info: info, sizes };
            drop(a);
            if d.sizes.is_empty() { Err(DocError::Damaged) } else { Ok(d) }
        }
    }

    pub fn draw(&self, page: usize, at: &Placement, band: &mut Band) -> Result<(), DocError> {
        const BGR: c_int = 2;
        const ANNOT: c_int = 0x01;
        const RGB_ORDER: c_int = 0x10;
        const PRINTING: c_int = 0x800;
        let a = api()?;
        unsafe {
            let p = (a.load_page)(self.doc, page as c_int);
            if p.is_null() {
                return Err(DocError::Damaged);
            }
            let (w, h) = (band.width as c_int, band.height as c_int);
            let bmp = (a.bitmap_new)(w, h, BGR, band.rgb.as_mut_ptr().cast(), w * 3);
            let ok = !bmp.is_null();
            if ok {
                let (x, y) = (at.x.round() as c_int, at.y.round() as c_int - band.y0 as c_int);
                let (pw, ph) = (at.w.round() as c_int, at.h.round() as c_int);
                let rot = at.turned as c_int;
                (a.render)(bmp, p, x, y, pw, ph, rot, ANNOT | RGB_ORDER | PRINTING);
                if !self.form.is_null() {
                    (a.form_draw)(self.form, bmp, p, x, y, pw, ph, rot, ANNOT | RGB_ORDER | PRINTING);
                }
                (a.bitmap_free)(bmp);
            }
            (a.close_page)(p);
            if ok { Ok(()) } else { Err(DocError::Engine("memoria insufficiente".into())) }
        }
    }
}

impl Drop for PdfDoc {
    fn drop(&mut self) {
        if let Ok(a) = api() {
            unsafe {
                if !self.form.is_null() {
                    (a.form_free)(self.form);
                }
                (a.close_doc)(self.doc);
            }
        }
    }
}
