//! Main-thread bridge to the bundled AVKit preview view.
use anyhow::Result;
use std::{
    ffi::{c_void, CString},
    path::{Path, PathBuf},
};

type Create = unsafe extern "C" fn(*mut c_void, *const i8) -> *mut c_void;
type Frame = unsafe extern "C" fn(*mut c_void, f64, f64, f64, f64, i32);
type Seek = unsafe extern "C" fn(*mut c_void, u64);
type Close = unsafe extern "C" fn(*mut c_void);
type Position = unsafe extern "C" fn(*mut c_void) -> u64;

struct Api {
    create: Create,
    frame: Frame,
    seek: Seek,
    play: Close,
    position: Position,
    close: Close,
}

#[cfg(target_os = "macos")]
fn api() -> Result<&'static Api> {
    use std::sync::OnceLock;
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let bundled = exe
            .parent()
            .and_then(Path::parent)
            .map(|p| p.join("Resources/native/libMediaPreview.dylib"));
        let path = bundled
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("target/prod/native/libMediaPreview.dylib"));
        let path = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        let lib = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if lib.is_null() {
            return Err(
                "Native preview library unavailable. Rebuild the production bundle.".into(),
            );
        }
        let create = libc::dlsym(lib, c"ml_preview_create".as_ptr());
        let frame = libc::dlsym(lib, c"ml_preview_frame".as_ptr());
        let seek = libc::dlsym(lib, c"ml_preview_seek".as_ptr());
        let play = libc::dlsym(lib, c"ml_preview_play".as_ptr());
        let position = libc::dlsym(lib, c"ml_preview_position".as_ptr());
        let close = libc::dlsym(lib, c"ml_preview_close".as_ptr());
        if [create, frame, seek, play, position, close]
            .iter()
            .any(|p| p.is_null())
        {
            libc::dlclose(lib);
            return Err("Native preview library has missing entry points".into());
        }
        // Keep the Swift library loaded for the process lifetime.
        Ok(Api {
            create: std::mem::transmute::<*mut c_void, Create>(create),
            frame: std::mem::transmute::<*mut c_void, Frame>(frame),
            seek: std::mem::transmute::<*mut c_void, Seek>(seek),
            play: std::mem::transmute::<*mut c_void, Close>(play),
            position: std::mem::transmute::<*mut c_void, Position>(position),
            close: std::mem::transmute::<*mut c_void, Close>(close),
        })
    })
    .as_ref()
    .map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(not(target_os = "macos"))]
fn api() -> Result<&'static Api> {
    anyhow::bail!("Native preview requires macOS")
}

pub struct Preview {
    handle: *mut c_void,
    api: &'static Api,
}
impl Preview {
    /// Parent must be the live AppKit NSView on the main thread.
    pub fn new(parent: *mut c_void, path: &Path) -> Result<Self> {
        let api = api()?;
        let path = CString::new(path.as_os_str().as_encoded_bytes())?;
        let handle = unsafe { (api.create)(parent, path.as_ptr()) };
        if handle.is_null() {
            anyhow::bail!("Cannot create native preview");
        }
        Ok(Self { handle, api })
    }
    pub fn frame(&self, x: f64, y: f64, w: f64, h: f64, hidden: bool) {
        unsafe { (self.api.frame)(self.handle, x, y, w, h, i32::from(hidden)) }
    }
    pub fn seek(&self, ms: u64) {
        unsafe { (self.api.seek)(self.handle, ms) }
    }
    pub fn play(&self) {
        unsafe { (self.api.play)(self.handle) }
    }
    pub fn position(&self) -> u64 {
        unsafe { (self.api.position)(self.handle) }
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        unsafe { (self.api.close)(self.handle) }
    }
}
