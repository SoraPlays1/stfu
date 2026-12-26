//! The see-through window that shows the Warning above the game.

use std::ffi::c_void;

use ab_glyph::FontArc;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush,
    HBITMAP, HDC, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow,
};

use crate::monitors::Monitor;
use crate::render;

pub struct Overlay {
    window: HWND,
    font: FontArc,
    picture: Option<Picture>,
    shown_alpha: u8,
}

impl Overlay {
    /// `window` must be a layered window that belongs to this thread.
    pub fn new(window: HWND) -> Self {
        Self {
            window,
            font: render::load_font(),
            picture: None,
            shown_alpha: 0,
        }
    }

    /// Draws the Warning for this monitor, unless that's already done.
    pub fn prepare(&mut self, monitor: &Monitor) -> windows::core::Result<()> {
        if self.picture.as_ref().is_none_or(|p| p.monitor != *monitor) {
            self.hide();
            self.picture = None;
            self.picture = Some(Picture::new(monitor, &self.font)?);
        }
        Ok(())
    }

    pub fn set_opacity(&mut self, opacity: f32) {
        let alpha = (opacity * 255.0).round() as u8;
        if alpha == self.shown_alpha {
            return;
        }
        if alpha == 0 {
            self.hide();
            return;
        }
        let Some(picture) = &self.picture else {
            return;
        };
        let area = &picture.monitor;
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let updated = UpdateLayeredWindow(
                self.window,
                None,
                Some(&POINT {
                    x: area.x,
                    y: area.y,
                }),
                Some(&SIZE {
                    cx: area.width,
                    cy: area.height,
                }),
                Some(picture.dc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            if updated.is_err() {
                return; // Tried again on the next step of the fade.
            }
            if self.shown_alpha == 0 {
                // A game may have put itself on top since last time.
                let _ = SetWindowPos(
                    self.window,
                    Some(HWND_TOPMOST),
                    area.x,
                    area.y,
                    area.width,
                    area.height,
                    SWP_NOACTIVATE,
                );
                let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
        }
        self.shown_alpha = alpha;
    }

    /// While hidden there is nothing over the game, so it costs no frames.
    fn hide(&mut self) {
        unsafe {
            let _ = ShowWindow(self.window, SW_HIDE);
        }
        self.shown_alpha = 0;
    }
}

/// The drawn Warning, held in the form Windows wants it.
struct Picture {
    monitor: Monitor,
    dc: HDC,
    bitmap: HBITMAP,
}

impl Picture {
    fn new(monitor: &Monitor, font: &FontArc) -> windows::core::Result<Self> {
        let (width, height) = (monitor.width as usize, monitor.height as usize);
        let pixels = render::warning(width, height, monitor.scale, font);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: monitor.width,
                biHeight: -monitor.height, // Negative means the first row is the top.
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut memory: *mut c_void = std::ptr::null_mut();
            let bitmap =
                match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut memory, None, 0) {
                    Ok(bitmap) => bitmap,
                    Err(error) => {
                        let _ = DeleteDC(dc);
                        return Err(error);
                    }
                };
            // The bitmap is exactly width × height pixels of 4 bytes, like `pixels`.
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), memory.cast::<u32>(), pixels.len());
            let _ = GdiFlush();
            SelectObject(dc, bitmap.into());
            Ok(Self {
                monitor: monitor.clone(),
                dc,
                bitmap,
            })
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}
