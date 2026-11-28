use crate::{clipboard, geometry};
use egui::{pos2, Pos2};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use windows::{
    core::{implement, w, Ref, Result},
    Win32::{
        Foundation::{HWND, POINTL},
        System::{
            Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL},
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{
                IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
};

const MAX_BYTES: usize = 64 * 1024 * 1024;

pub enum Payload {
    Files(Vec<PathBuf>),
    Text(String),
    Image(Vec<u8>),
}

impl Payload {
    pub fn entries(self) -> Vec<clipboard::Entry> {
        match self {
            Self::Files(paths) => paths
                .into_iter()
                .map(|path| clipboard::Entry::Files(vec![path]))
                .collect(),
            Self::Text(text) => vec![clipboard::Entry::Text(text)],
            Self::Image(bytes) => clipboard::image_entry(&bytes).into_iter().collect(),
        }
    }
}

#[derive(Default)]
struct State {
    outline: Vec<Pos2>,
    supported: bool,
    hovering: bool,
    drops: Vec<Payload>,
}

pub struct Target {
    hwnd: HWND,
    _interface: IDropTarget,
    state: Arc<Mutex<State>>,
}

impl Target {
    pub fn new(hwnd: HWND, ctx: egui::Context) -> Result<Self> {
        unsafe {
            OleInitialize(None)?;
        }
        let state = Arc::new(Mutex::new(State::default()));
        let formats = unsafe {
            [
                RegisterClipboardFormatW(w!("PNG")) as u16,
                RegisterClipboardFormatW(w!("UniformResourceLocatorW")) as u16,
            ]
        };
        let interface: IDropTarget = Receiver {
            state: state.clone(),
            ctx,
            formats,
        }
        .into();
        unsafe {
            let _ = RevokeDragDrop(hwnd);
            if let Err(error) = RegisterDragDrop(hwnd, &interface) {
                OleUninitialize();
                return Err(error);
            }
        }
        Ok(Self {
            hwnd,
            _interface: interface,
            state,
        })
    }

    pub fn outline(&self, points: Vec<Pos2>) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).outline = points;
    }

    pub fn hovering(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hovering
    }

    pub fn take(&self) -> Vec<Payload> {
        std::mem::take(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()).drops)
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        unsafe {
            let _ = RevokeDragDrop(self.hwnd);
            OleUninitialize();
        }
    }
}

#[implement(IDropTarget)]
struct Receiver {
    state: Arc<Mutex<State>>,
    ctx: egui::Context,
    formats: [u16; 2],
}

impl Receiver {
    fn effect(&self, point: &POINTL, effect: *mut DROPEFFECT) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let inside = state.supported
            && geometry::contains(&state.outline, pos2(point.x as f32, point.y as f32));
        if inside != state.hovering {
            state.hovering = inside;
            self.ctx.request_repaint();
        }
        unsafe {
            if !effect.is_null() {
                *effect = if inside && (*effect).0 & DROPEFFECT_COPY.0 != 0 {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
    }
}

impl IDropTarget_Impl for Receiver_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let supported = data.as_ref().is_some_and(|data| {
            [15, 13, 8, 17, self.formats[0], self.formats[1]]
                .iter()
                .any(|&format| unsafe { data.QueryGetData(&format_etc(format)).is_ok() })
        });
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .supported = supported;
        self.effect(point, effect);
        Ok(())
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.effect(point, effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.hovering = false;
        state.supported = false;
        self.ctx.request_repaint();
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.effect(point, effect);
        let accepted = !effect.is_null() && unsafe { *effect == DROPEFFECT_COPY };
        let payload = if accepted {
            data.as_ref().and_then(|data| payload(data, self.formats))
        } else {
            None
        };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(payload) = payload {
            state.drops.push(payload);
        } else if !effect.is_null() {
            unsafe {
                *effect = DROPEFFECT_NONE;
            }
        }
        state.hovering = false;
        state.supported = false;
        self.ctx.request_repaint();
        Ok(())
    }
}

fn format_etc(format: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: format,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

fn medium<T>(
    data: &IDataObject,
    format: u16,
    read: impl FnOnce(&STGMEDIUM) -> Option<T>,
) -> Option<T> {
    unsafe {
        let mut value = data.GetData(&format_etc(format)).ok()?;
        let result = if value.tymed == TYMED_HGLOBAL.0 as u32 {
            read(&value)
        } else {
            None
        };
        ReleaseStgMedium(&mut value);
        result
    }
}

fn bytes(data: &IDataObject, format: u16) -> Option<Vec<u8>> {
    medium(data, format, |medium| unsafe {
        let handle = medium.u.hGlobal;
        let size = GlobalSize(handle);
        if size == 0 || size > MAX_BYTES {
            return None;
        }
        let pointer = GlobalLock(handle);
        if pointer.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(handle);
        Some(bytes)
    })
}

fn unicode(bytes: &[u8]) -> Option<String> {
    let chars: Vec<_> = bytes
        .chunks_exact(2)
        .take(262_144)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    let mut text = String::from_utf16_lossy(&chars);
    text.truncate(text.floor_char_boundary(262_144));
    (!text.trim().is_empty()).then_some(text)
}

fn bitmap_file(dib: Vec<u8>) -> Option<Vec<u8>> {
    let word = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    let header = word(0)? as usize;
    if header < 40 || header > dib.len() {
        return None;
    }
    let bits = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let colors = if bits <= 8 {
        let used = word(32)? as usize;
        if used == 0 {
            1usize << bits
        } else {
            used
        }
    } else {
        0
    };
    let masks = if header == 40 {
        match word(16)? {
            3 => 12,
            6 => 16,
            _ => 0,
        }
    } else {
        0
    };
    let offset = 14usize
        .checked_add(header)?
        .checked_add(masks)?
        .checked_add(colors.checked_mul(4)?)?;
    if offset > dib.len() + 14 {
        return None;
    }
    let mut bmp = Vec::with_capacity(dib.len() + 14);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((dib.len() + 14) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&(offset as u32).to_le_bytes());
    bmp.extend(dib);
    Some(bmp)
}

fn payload(data: &IDataObject, formats: [u16; 2]) -> Option<Payload> {
    if let Some(paths) = medium(data, 15, |medium| unsafe {
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        if count == 0 || count > 256 {
            return None;
        }
        let mut paths = Vec::new();
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            if len == 0 || len > 32767 {
                return None;
            }
            let mut path = vec![0u16; len + 1];
            if DragQueryFileW(drop, i, Some(&mut path)) == 0 {
                return None;
            }
            paths.push(PathBuf::from(String::from_utf16_lossy(&path[..len])));
        }
        Some(paths)
    }) {
        return Some(Payload::Files(paths));
    }
    if let Some(bytes) = bytes(data, formats[0]) {
        return Some(Payload::Image(bytes));
    }
    for format in [17, 8] {
        if let Some(bytes) = bytes(data, format).and_then(bitmap_file) {
            return Some(Payload::Image(bytes));
        }
    }
    for format in [13, formats[1]] {
        if let Some(text) = bytes(data, format).and_then(|bytes| unicode(&bytes)) {
            return Some(Payload::Text(text));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_text_handles_chinese_terminators_and_empty_values() {
        let bytes: Vec<_> = "置物文字\0ignored"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(unicode(&bytes).unwrap(), "置物文字");
        assert!(unicode(&[0, 0]).is_none());
        assert!(bitmap_file(vec![0; 40]).is_none());
    }

    #[test]
    fn dropped_dib_can_be_decoded_without_changing_the_system_clipboard() {
        let image = image::RgbImage::from_pixel(2, 1, image::Rgb([210, 20, 40]));
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut encoded, image::ImageFormat::Bmp)
            .unwrap();
        let rebuilt = bitmap_file(encoded.into_inner()[14..].to_vec()).unwrap();
        let decoded = image::load_from_memory(&rebuilt).unwrap().to_rgb8();
        assert_eq!(decoded.dimensions(), (2, 1));
        assert_eq!(decoded.get_pixel(0, 0).0, [210, 20, 40]);
    }

    #[test]
    fn native_drop_target_accepts_text_and_files_only_inside_the_outline() {
        use windows::Win32::{
            System::{
                Com::{IDataObject, STGMEDIUM_0},
                Memory::{GlobalAlloc, GMEM_MOVEABLE},
            },
            UI::{
                Shell::SHCreateDataObject,
                WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP},
            },
        };
        unsafe fn set(data: &IDataObject, format: u16, bytes: &[u8]) {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
            let pointer = GlobalLock(memory);
            assert!(!pointer.is_null());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast(), bytes.len());
            let _ = GlobalUnlock(memory);
            let value = STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: memory },
                ..Default::default()
            };
            data.SetData(&format_etc(format), &value, true).unwrap();
        }
        unsafe {
            let hwnd = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("NieoLand drop test"),
                WS_POPUP,
                0,
                0,
                32,
                32,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let target = Target::new(hwnd, egui::Context::default()).unwrap();
            target.outline(vec![
                pos2(0., 0.),
                pos2(20., 0.),
                pos2(20., 20.),
                pos2(0., 20.),
            ]);
            let data: IDataObject = SHCreateDataObject(None, None, None::<&IDataObject>).unwrap();
            let text: Vec<_> = "拖拽测试\0"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            set(&data, 13, &text);
            let mut effect = DROPEFFECT_COPY;
            target
                ._interface
                .DragEnter(
                    &data,
                    MODIFIERKEYS_FLAGS(0),
                    POINTL { x: 10, y: 10 },
                    &mut effect,
                )
                .unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            assert!(target.hovering());
            target
                ._interface
                .Drop(
                    &data,
                    MODIFIERKEYS_FLAGS(0),
                    POINTL { x: 10, y: 10 },
                    &mut effect,
                )
                .unwrap();
            assert!(
                matches!(target.take().as_slice(), [Payload::Text(text)] if text == "拖拽测试")
            );
            effect = DROPEFFECT_COPY;
            target
                ._interface
                .DragEnter(
                    &data,
                    MODIFIERKEYS_FLAGS(0),
                    POINTL { x: 30, y: 30 },
                    &mut effect,
                )
                .unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            target
                ._interface
                .Drop(
                    &data,
                    MODIFIERKEYS_FLAGS(0),
                    POINTL { x: 30, y: 30 },
                    &mut effect,
                )
                .unwrap();
            assert!(target.take().is_empty());

            let mut files = vec![0u8; 20];
            files[..4].copy_from_slice(&20u32.to_le_bytes());
            files[16..20].copy_from_slice(&1u32.to_le_bytes());
            files.extend(
                "C:\\test.txt\0D:\\movie.mp4\0\0"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            );
            set(&data, 15, &files);
            effect = DROPEFFECT_COPY;
            target
                ._interface
                .DragEnter(
                    &data,
                    MODIFIERKEYS_FLAGS(0),
                    POINTL { x: 10, y: 10 },
                    &mut effect,
                )
                .unwrap();
            target
                ._interface
                .Drop(
                    &data,
                    MODIFIERKEYS_FLAGS(0),
                    POINTL { x: 10, y: 10 },
                    &mut effect,
                )
                .unwrap();
            assert!(
                matches!(target.take().as_slice(), [Payload::Files(paths)] if paths.len() == 2 && paths[1].extension().unwrap() == "mp4")
            );
            drop(data);
            drop(target);
            DestroyWindow(hwnd).unwrap();
        }
    }
}
