//! Files parked on the island (`shelf.json`, as in 2.5.x), and dragging files in and out.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::path::Path;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;
use windows_core::{implement, Ref, Result};

const LIMIT: usize = 60;

pub struct Shelf {
    pub items: Vec<(String, f64)>,
}

fn file() -> std::path::PathBuf {
    crate::config::data_dir().join("shelf.json")
}

pub fn name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

impl Shelf {
    pub fn load() -> Shelf {
        let items = std::fs::read(file())
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|i| Some((i["path"].as_str()?.to_string(), i["time"].as_f64().unwrap_or(0.0))))
            .collect();
        Shelf { items }
    }

    fn save(&self) {
        let v: Vec<Value> = self.items.iter().map(|(p, t)| json!({"path": p, "time": t})).collect();
        if std::fs::write(file(), serde_json::to_vec(&v).unwrap_or_default()).is_err() {
            crate::log::write("shelf: could not save");
        }
    }

    pub fn add(&mut self, paths: &[String]) {
        for p in paths {
            if !self.items.iter().any(|i| i.0.eq_ignore_ascii_case(p)) {
                self.items.insert(0, (p.clone(), super::reminders::now()));
            }
        }
        self.items.truncate(LIMIT);
        self.save();
    }

    pub fn remove(&mut self, path: &str) {
        self.items.retain(|i| i.0 != path);
        self.save();
    }

    /// Only forgets them: the files stay where they are.
    pub fn clear(&mut self) {
        self.items.clear();
        self.save();
    }
}

// ------------------------------------------------------------------ drag and drop

fn paths(d: &IDataObject) -> Vec<String> {
    unsafe {
        let f = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let Ok(mut m) = d.GetData(&f) else { return Vec::new() };
        let h = HDROP(m.u.hGlobal.0);
        let n = DragQueryFileW(h, u32::MAX, None);
        let mut v = Vec::new();
        for i in 0..n {
            let mut b = vec![0u16; DragQueryFileW(h, i, None) as usize + 1];
            let len = DragQueryFileW(h, i, Some(&mut b)) as usize;
            v.push(String::from_utf16_lossy(&b[..len]));
        }
        ReleaseStgMedium(&mut m);
        v
    }
}

#[implement(IDropTarget)]
struct Target {
    hwnd: isize,
    files: AtomicBool,
}

impl Target_Impl {
    fn effect(&self, e: *mut DROPEFFECT) {
        unsafe {
            if !e.is_null() {
                // "link": the shelf remembers where the file is, it never moves or copies it
                *e = if !self.files.load(Relaxed) {
                    DROPEFFECT_NONE
                } else if (*e).0 & DROPEFFECT_LINK.0 != 0 {
                    DROPEFFECT_LINK
                } else {
                    DROPEFFECT(DROPEFFECT_COPY.0 & (*e).0)
                };
            }
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, _k: MODIFIERKEYS_FLAGS, _p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        self.files.store(d.as_ref().is_some_and(|d| !paths(d).is_empty()), Relaxed);
        self.effect(e);
        if self.files.load(Relaxed) {
            let h = HWND(self.hwnd as _);
            crate::app::with_app(|a| {
                a.use_island(h);
                a.island.drag_over(&mut a.st, true)
            });
        }
        Ok(())
    }
    fn DragOver(&self, _k: MODIFIERKEYS_FLAGS, _p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        self.effect(e);
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        crate::app::with_app(|a| a.island.drag_over(&mut a.st, false));
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, _k: MODIFIERKEYS_FLAGS, _p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        self.effect(e);
        if let Some(d) = d.as_ref() {
            let p = paths(d);
            crate::app::with_app(|a| {
                a.st.shelf.add(&p);
                a.island.dropped(&mut a.st);
            });
        }
        Ok(())
    }
}

pub fn accept_drops(hwnd: HWND) {
    let t: IDropTarget = Target { hwnd: hwnd.0 as isize, files: AtomicBool::new(false) }.into();
    if let Err(e) = unsafe { RegisterDragDrop(hwnd, &t) } {
        crate::log::write(&format!("drop target: {e:?}"));
    }
}

/// Drag a file out to another app. Blocks (with its own message loop) until it's dropped.
pub fn drag_out(hwnd: HWND, path: &str) {
    let p = crate::util::wide_z(path);
    unsafe {
        let r = (|| -> Result<()> {
            let item: IShellItem = SHCreateItemFromParsingName(windows_core::PCWSTR(p.as_ptr()), None)?;
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
            // never "move": the original stays put
            SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_LINK)?;
            Ok(())
        })();
        if let Err(e) = r {
            crate::log::write(&format!("drag: {e:?}"));
        }
    }
}

pub fn show_in_folder(path: &str) {
    let p = crate::util::wide_z(path);
    unsafe {
        let id = ILCreateFromPathW(windows_core::PCWSTR(p.as_ptr()));
        if !id.is_null() {
            let _ = SHOpenFolderAndSelectItems(id, None, 0);
            ILFree(Some(id));
        }
    }
}

/// Windows' own "choose files" window. Blocks until it's closed.
pub fn pick(folder: bool, many: bool) -> Vec<String> {
    unsafe {
        (|| -> Result<Vec<String>> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let mut o = d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_NODEREFERENCELINKS;
            if folder {
                o |= FOS_PICKFOLDERS;
            }
            if many {
                o |= FOS_ALLOWMULTISELECT;
            }
            d.SetOptions(o)?;
            d.Show(None)?;
            let r = d.GetResults()?;
            let mut v = Vec::new();
            for i in 0..r.GetCount()? {
                let s = r.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                v.push(s.to_string().unwrap_or_default());
                CoTaskMemFree(Some(s.0 as _));
            }
            Ok(v)
        })()
        .unwrap_or_default() // cancelled
    }
}
