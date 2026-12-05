//! Where a project lives in the browser.
//!
//! A tab has no filesystem, so the `.qrate` the user picks is copied into SQLite's in-memory VFS
//! under a path, and every `Path`-taking function in this crate keeps working against that copy.
//! The browser's SQLite is built single-threaded, so [`Turn`] lets one thread at a time reach it.
//! Writes are copied back to the picked file's handle by [`autosave`], or offered as a download
//! where the browser has no File System Access API.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui::App;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use sqlite_wasm_rs::{MemVfsUtil, WasmOsCallback};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;

const ROOT: &str = "/browser";

static BUSY: AtomicBool = AtomicBool::new(false);
static CHANGED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    /// Main thread only: a `JsValue` cannot cross to a worker.
    static HANDLES: RefCell<HashMap<PathBuf, JsValue>> = RefCell::new(HashMap::new());
}

/// This thread's exclusive use of SQLite, held for as long as a connection is open. Re-entrant,
/// and it spins rather than parks, because the browser's main thread may not block.
pub(crate) struct Turn;

impl Turn {
    pub(crate) fn take() -> Self {
        if DEPTH.get() == 0 {
            while BUSY
                .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                std::hint::spin_loop();
            }
        }
        DEPTH.set(DEPTH.get() + 1);
        Turn
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        DEPTH.set(DEPTH.get() - 1);
        if DEPTH.get() == 0 {
            BUSY.store(false, Ordering::Release);
        }
    }
}

/// A read-write connection: when it closes, its file is due to be copied back out.
pub(crate) struct Conn {
    conn: rusqlite::Connection,
    path: Option<PathBuf>,
    _turn: Turn,
}

impl Conn {
    pub(crate) fn open_with_flags(
        path: &Path,
        flags: rusqlite::OpenFlags,
    ) -> rusqlite::Result<Self> {
        let turn = Turn::take();
        let writes = !flags.contains(rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY);
        Ok(Self {
            conn: rusqlite::Connection::open_with_flags(path, flags)?,
            path: writes.then(|| path.to_path_buf()),
            _turn: turn,
        })
    }
}

impl std::ops::Deref for Conn {
    type Target = rusqlite::Connection;
    fn deref(&self) -> &rusqlite::Connection {
        &self.conn
    }
}

impl std::ops::DerefMut for Conn {
    fn deref_mut(&mut self) -> &mut rusqlite::Connection {
        &mut self.conn
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            mark_changed(path);
        }
    }
}

/// Only ever locked during a [`Turn`], so it is never contended and never parks the main thread.
fn changed<R>(f: impl FnOnce(&mut HashSet<PathBuf>) -> R) -> R {
    let _turn = Turn::take();
    let mut changed = CHANGED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(changed.get_or_insert_default())
}

fn mark_changed(path: PathBuf) {
    changed(|changed| changed.insert(path));
}

fn vfs() -> MemVfsUtil<WasmOsCallback> {
    MemVfsUtil::new()
}

fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Whether `path` names a project copied into this tab.
pub fn exists(path: &Path) -> bool {
    let _turn = Turn::take();
    vfs().exists(&key(path))
}

/// Copy a picked file into the tab under its own name, replacing an earlier copy of it.
pub fn import(name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let path = Path::new(ROOT).join(name);
    let _turn = Turn::take();
    vfs().delete_db(&key(&path));
    vfs()
        .import_db(&key(&path), bytes)
        .map_err(|error| anyhow!("{name} is not a qrate project: {error}"))?;
    Ok(path)
}

pub fn export(path: &Path) -> Result<Vec<u8>> {
    let _turn = Turn::take();
    vfs()
        .export_db(&key(path))
        .map_err(|error| anyhow!("could not read {} back: {error}", path.display()))
}

fn global() -> JsValue {
    js_sys::global().into()
}

fn get(target: &JsValue, name: &str) -> Result<JsValue> {
    Reflect::get(target, &name.into()).map_err(|error| anyhow!("{name}: {error:?}"))
}

async fn call(target: &JsValue, name: &str, args: &[JsValue]) -> Result<JsValue> {
    let function: Function = get(target, name)?
        .dyn_into()
        .map_err(|_| anyhow!("this browser has no {name}"))?;
    let value = function
        .apply(target, &args.iter().collect::<Array>())
        .map_err(|error| anyhow!("{name} failed: {error:?}"))?;
    match value.dyn_into::<Promise>() {
        Ok(promise) => JsFuture::from(promise)
            .await
            .map_err(|error| anyhow!("{name} failed: {error:?}")),
        Err(value) => Ok(value),
    }
}

fn object(fields: &[(&str, JsValue)]) -> JsValue {
    let object = Object::new();
    for (name, value) in fields {
        let _ = Reflect::set(&object, &(*name).into(), value);
    }
    object.into()
}

async fn bytes_of(file: &JsValue) -> Result<Vec<u8>> {
    Ok(Uint8Array::new(&call(file, "arrayBuffer", &[]).await?).to_vec())
}

/// What the user chose: its name, its bytes, and the handle to write it back through, where the
/// browser has one.
pub struct Picked {
    pub name: String,
    pub bytes: Vec<u8>,
    handle: Option<JsValue>,
}

/// The browser's open dialog, filtered to `.qrate`. `None` when the user cancels.
pub async fn pick_project() -> Result<Option<Picked>> {
    let window = global();
    if get(&window, "showOpenFilePicker")?.is_function() {
        let accept = object(&[("application/x-qrate", Array::of1(&".qrate".into()).into())]);
        let types = Array::of1(&object(&[
            ("description", "qrate project".into()),
            ("accept", accept),
        ]));
        let options = object(&[("types", types.into()), ("multiple", false.into())]);
        let Ok(handles) = call(&window, "showOpenFilePicker", &[options]).await else {
            return Ok(None);
        };
        let handle = Array::from(&handles).get(0);
        // Asked now, while the click that opened the dialog still counts, so autosave can write.
        let readwrite = object(&[("mode", "readwrite".into())]);
        if let Err(error) = call(&handle, "requestPermission", &[readwrite]).await {
            log::warn!("the browser did not allow saving back to the picked project: {error:#}");
        }
        let file = call(&handle, "getFile", &[]).await?;
        return Ok(Some(Picked {
            name: get(&file, "name")?.as_string().unwrap_or_default(),
            bytes: bytes_of(&file).await?,
            handle: Some(handle),
        }));
    }
    pick_with_input().await
}

/// Firefox and Safari: a hidden `<input type=file>`, which gives a copy but no way to write back.
async fn pick_with_input() -> Result<Option<Picked>> {
    let document = get(&global(), "document")?;
    let input = call(&document, "createElement", &["input".into()]).await?;
    Reflect::set(&input, &"type".into(), &"file".into()).ok();
    Reflect::set(&input, &"accept".into(), &".qrate".into()).ok();
    let chosen = Promise::new(&mut |resolve, _| {
        Reflect::set(&input, &"onchange".into(), &resolve).ok();
        Reflect::set(&input, &"oncancel".into(), &resolve).ok();
    });
    call(&input, "click", &[]).await?;
    JsFuture::from(chosen).await.ok();
    let file = get(&get(&input, "files")?, "0")?;
    if file.is_undefined() {
        return Ok(None);
    }
    Ok(Some(Picked {
        name: get(&file, "name")?.as_string().unwrap_or_default(),
        bytes: bytes_of(&file).await?,
        handle: None,
    }))
}

impl Picked {
    /// Copy it into the tab and remember where it came from. Returns the path to open it by.
    pub fn import(self) -> Result<PathBuf> {
        let path = import(&self.name, &self.bytes)?;
        HANDLES.with_borrow_mut(|handles| match self.handle {
            Some(handle) => handles.insert(path.clone(), handle),
            None => handles.remove(&path),
        });
        Ok(path)
    }
}

/// Write the project back to the file it came from, or hand it over as a download when it has no
/// handle. `download` is false for autosave, which must never start downloads on its own.
pub async fn save(path: &Path, download: bool) -> Result<()> {
    let bytes = export(path)?;
    let array: JsValue = Uint8Array::from(bytes.as_slice()).into();
    match HANDLES.with_borrow(|handles| handles.get(path).cloned()) {
        Some(handle) => {
            let stream = call(&handle, "createWritable", &[]).await?;
            call(&stream, "write", &[array]).await?;
            call(&stream, "close", &[]).await?;
            Ok(())
        }
        None if download => {
            offer_download(path, array)?;
            changed(|changed| changed.remove(path));
            Ok(())
        }
        None => Ok(()),
    }
}

fn offer_download(path: &Path, array: JsValue) -> Result<()> {
    let name = path.file_name().context("the project has no file name")?;
    let blob_class: Function = get(&global(), "Blob")?
        .dyn_into()
        .map_err(|_| anyhow!("no Blob"))?;
    let blob = Reflect::construct(&blob_class, &Array::of1(&Array::of1(&array)))
        .map_err(|error| anyhow!("could not build the download: {error:?}"))?;
    let url_class = get(&global(), "URL")?;
    let create: Function = get(&url_class, "createObjectURL")?.unchecked_into();
    let url = create
        .call1(&url_class, &blob)
        .map_err(|error| anyhow!("could not build the download: {error:?}"))?;
    let document = get(&global(), "document")?;
    let create_element: Function = get(&document, "createElement")?.unchecked_into();
    let anchor = create_element
        .call1(&document, &"a".into())
        .map_err(|error| anyhow!("{error:?}"))?;
    Reflect::set(&anchor, &"href".into(), &url).ok();
    Reflect::set(
        &anchor,
        &"download".into(),
        &name.to_string_lossy().as_ref().into(),
    )
    .ok();
    let click: Function = get(&anchor, "click")?.unchecked_into();
    click.call0(&anchor).map_err(|error| anyhow!("{error:?}"))?;
    let revoke: Function = get(&url_class, "revokeObjectURL")?.unchecked_into();
    revoke.call1(&url_class, &url).ok();
    Ok(())
}

/// Whether any project in this tab has writes its file does not have yet.
pub fn unsaved() -> bool {
    changed(|changed| !changed.is_empty())
}

/// Copy changed projects back to their files once a second, and warn before the tab closes over
/// changes that only exist in it.
pub fn autosave(cx: &mut App) {
    if let Ok(before_unload) = get(&global(), "addEventListener") {
        let warn = wasm_bindgen::closure::Closure::<dyn Fn(JsValue)>::new(|event: JsValue| {
            if unsaved() {
                if let Ok(prevent) = get(&event, "preventDefault") {
                    let _ = prevent.unchecked_into::<Function>().call0(&event);
                }
            }
        });
        let listen: Function = before_unload.unchecked_into();
        let _ = listen.call2(&global(), &"beforeunload".into(), warn.as_ref());
        warn.forget();
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            // A project with no handle stays changed until the user downloads it.
            let due: Vec<PathBuf> = changed(|changed| {
                let due: Vec<PathBuf> = HANDLES.with_borrow(|handles| {
                    changed
                        .iter()
                        .filter(|path| handles.contains_key(*path))
                        .cloned()
                        .collect()
                });
                changed.retain(|path| !due.contains(path));
                due
            });
            for path in due {
                if let Err(error) = save(&path, false).await {
                    log::error!(
                        "could not save {} back to its file: {error:#}",
                        path.display()
                    );
                    mark_changed(path);
                }
            }
        }
    })
    .detach();
}

/// The browser's `localStorage`, which holds the app-wide settings. Main thread only.
pub(crate) fn local_storage() -> Result<JsValue> {
    let storage = get(&global(), "localStorage")?;
    if storage.is_null() || storage.is_undefined() {
        bail!("this browser keeps no local storage, so settings last only this visit");
    }
    Ok(storage)
}
