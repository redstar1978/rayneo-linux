//! Bilder eines virtuellen Bildschirms ueber GStreamer/PipeWire holen.
//! Die Bibliotheken werden zur Laufzeit geladen, damit zum Bauen keine -dev-Pakete noetig sind.
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::{Arc, Mutex, OnceLock};

type Ptr = *mut c_void;

struct Gst {
    parse_launch: unsafe extern "C" fn(*const c_char, *mut Ptr) -> Ptr,
    bin_get_by_name: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    set_state: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    try_pull: unsafe extern "C" fn(Ptr, u64) -> Ptr,
    get_buffer: unsafe extern "C" fn(Ptr) -> Ptr,
    extract: unsafe extern "C" fn(Ptr, usize, *mut c_void, usize) -> usize,
    unref: unsafe extern "C" fn(Ptr),
}

fn gst() -> Result<&'static Gst, String> {
    static GST: OnceLock<Result<Gst, String>> = OnceLock::new();
    GST.get_or_init(|| {
        let e = |e: libloading::Error| format!("GStreamer: {e}");
        // SAFETY: Signaturen entsprechen der stabilen GStreamer-1.0-ABI; die Bibliotheken
        // bleiben fuer die ganze Laufzeit geladen.
        unsafe {
            let core: &'static Library = Box::leak(Box::new(Library::new("libgstreamer-1.0.so.0").map_err(e)?));
            let app: &'static Library = Box::leak(Box::new(Library::new("libgstapp-1.0.so.0").map_err(e)?));
            let init = core.get::<unsafe extern "C" fn(Ptr, Ptr)>(b"gst_init\0").map_err(e)?;
            init(std::ptr::null_mut(), std::ptr::null_mut());
            Ok(Gst {
                parse_launch: *core.get(b"gst_parse_launch\0").map_err(e)?,
                bin_get_by_name: *core.get(b"gst_bin_get_by_name\0").map_err(e)?,
                set_state: *core.get(b"gst_element_set_state\0").map_err(e)?,
                try_pull: *app.get(b"gst_app_sink_try_pull_sample\0").map_err(e)?,
                get_buffer: *core.get(b"gst_sample_get_buffer\0").map_err(e)?,
                extract: *core.get(b"gst_buffer_extract\0").map_err(e)?,
                unref: *core.get(b"gst_mini_object_unref\0").map_err(e)?,
            })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Laufende Aufnahme. `frame` ist das neueste noch nicht gezeigte Bild (BGRx, w*h*4 Byte).
pub struct Source {
    pub frame: Arc<Mutex<Option<Vec<u8>>>>,
    pub w: usize,
    pub h: usize,
}

pub fn start(node: u32, w: usize, h: usize) -> Result<Source, String> {
    let size = w * h * 4;
    let g = gst()?;
    let desc = CString::new(format!(
        "pipewiresrc path={node} always-copy=true do-timestamp=true ! \
         video/x-raw,format=BGRx,width={w},height={h},max-framerate=60/1 ! \
         appsink name=s sync=false max-buffers=1 drop=true"
    ))
    .unwrap();
    // SAFETY: gueltige C-Zeichenketten; Rueckgaben werden auf NULL geprueft.
    let sink = unsafe {
        let mut error = std::ptr::null_mut();
        let pipe = (g.parse_launch)(desc.as_ptr(), &mut error);
        if pipe.is_null() || !error.is_null() {
            return Err("GStreamer-Aufnahme konnte nicht angelegt werden (pipewiresrc fehlt?)".into());
        }
        let sink = (g.bin_get_by_name)(pipe, c"s".as_ptr());
        if sink.is_null() || (g.set_state)(pipe, 4) == 0 {
            return Err("GStreamer-Aufnahme startet nicht".into());
        }
        sink as usize // Pipeline und Senke leben bis zum Prozessende
    };
    let frame = Arc::new(Mutex::new(None::<Vec<u8>>));
    let shared = frame.clone();
    std::thread::spawn(move || {
        let mut spare = Vec::new();
        loop {
            // SAFETY: sink bleibt gueltig; sample gehoert uns bis unref, extract schreibt
            // hoechstens size Byte in den gleich grossen Puffer.
            unsafe {
                let sample = (g.try_pull)(sink as Ptr, 100_000_000);
                if sample.is_null() {
                    std::thread::sleep(std::time::Duration::from_millis(2)); // auch bei Stromende nicht kreiseln
                    continue;
                }
                spare.resize(size, 0);
                let buffer = (g.get_buffer)(sample);
                let n = if buffer.is_null() { 0 } else { (g.extract)(buffer, 0, spare.as_mut_ptr().cast(), size) };
                (g.unref)(sample);
                if n != size {
                    continue;
                }
            }
            let old = shared.lock().unwrap().replace(std::mem::take(&mut spare));
            spare = old.unwrap_or_default();
        }
    });
    Ok(Source { frame, w, h })
}
