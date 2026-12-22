use crate::storage::{Lang, ThemeMode};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{COLORREF, ERROR_SUCCESS, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
    REG_DWORD, REG_VALUE_TYPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON, SM_CYSMICON,
};

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub back: COLORREF,
    pub card: COLORREF,
    pub tint: COLORREF,
    pub border: COLORREF,
    pub grid: COLORREF,
    pub blue: COLORREF,
    pub blue_line: COLORREF,
    pub blue_soft: COLORREF,
    pub ink: COLORREF,
    pub muted: COLORREF,
    pub teal: COLORREF,
    pub warn: COLORREF,
    pub danger: COLORREF,
    pub ok_green: COLORREF,
    pub ok_bg: COLORREF,
    pub warn_bg: COLORREF,
    pub purple: COLORREF,
    pub amber_line: COLORREF,
    pub edit_bg: COLORREF,
    pub row_hover: COLORREF,
    pub shadow: COLORREF,
    pub switch_off: COLORREF,
    pub switch_border: COLORREF,
    pub bar_track: COLORREF,
    pub tip_border: COLORREF,
    pub guide: COLORREF,
}

impl Palette {
    pub const fn light() -> Self {
        Self {
            dark: false,
            back: rgb(241, 247, 255),
            card: rgb(255, 255, 255),
            tint: rgb(229, 239, 255),
            border: rgb(214, 226, 242),
            grid: rgb(186, 202, 224),
            blue: rgb(29, 86, 190),
            blue_line: rgb(39, 105, 225),
            blue_soft: rgb(235, 243, 255),
            ink: rgb(20, 40, 72),
            muted: rgb(78, 99, 130),
            teal: rgb(12, 118, 111),
            warn: rgb(157, 73, 22),
            danger: rgb(185, 48, 48),
            ok_green: rgb(22, 130, 86),
            ok_bg: rgb(225, 245, 236),
            warn_bg: rgb(252, 238, 224),
            purple: rgb(122, 74, 196),
            amber_line: rgb(214, 118, 34),
            edit_bg: rgb(248, 251, 255),
            row_hover: rgb(242, 247, 255),
            shadow: rgb(224, 233, 247),
            switch_off: rgb(204, 217, 233),
            switch_border: rgb(177, 193, 214),
            bar_track: rgb(228, 236, 247),
            tip_border: rgb(166, 190, 228),
            guide: rgb(143, 169, 208),
        }
    }

    pub const fn dark() -> Self {
        Self {
            dark: true,
            back: rgb(17, 22, 31),
            card: rgb(25, 32, 44),
            tint: rgb(29, 44, 68),
            border: rgb(46, 58, 78),
            grid: rgb(62, 78, 102),
            blue: rgb(102, 158, 255),
            blue_line: rgb(92, 150, 250),
            blue_soft: rgb(35, 48, 70),
            ink: rgb(232, 240, 252),
            muted: rgb(148, 166, 194),
            teal: rgb(45, 194, 180),
            warn: rgb(242, 169, 78),
            danger: rgb(244, 106, 106),
            ok_green: rgb(66, 204, 146),
            ok_bg: rgb(22, 56, 44),
            warn_bg: rgb(64, 44, 22),
            purple: rgb(176, 136, 245),
            amber_line: rgb(240, 158, 68),
            edit_bg: rgb(20, 26, 36),
            row_hover: rgb(33, 43, 60),
            shadow: rgb(10, 14, 20),
            switch_off: rgb(62, 76, 98),
            switch_border: rgb(82, 98, 124),
            bar_track: rgb(40, 51, 68),
            tip_border: rgb(74, 102, 146),
            guide: rgb(108, 136, 178),
        }
    }

    pub fn resolve(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
            ThemeMode::System => {
                if system_prefers_light() {
                    Self::light()
                } else {
                    Self::dark()
                }
            }
        }
    }
}

pub fn system_prefers_light() -> bool {
    let subkey: Vec<u16> =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
            .encode_utf16()
            .collect();
    let value_name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut key: HKEY = 0;
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if status != ERROR_SUCCESS {
        return true;
    }
    let mut data: u32 = 1;
    let mut size: u32 = size_of::<u32>() as u32;
    let mut kind: REG_VALUE_TYPE = 0;
    let res = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            null(),
            &mut kind,
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    unsafe { RegCloseKey(key) };
    if res == ERROR_SUCCESS && kind == REG_DWORD {
        data != 0
    } else {
        true
    }
}

#[inline]
pub const fn tr(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub unsafe fn create_numeric_tray_icon(watts: f64, battery_power: bool, paused: bool) -> HICON {
    let w = GetSystemMetrics(SM_CXSMICON).max(16);
    let h = GetSystemMetrics(SM_CYSMICON).max(16);
    let screen = GetDC(0);
    let dc = CreateCompatibleDC(screen);
    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut core::ffi::c_void = null_mut();
    let color_bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
    if color_bmp == 0 || bits.is_null() {
        if color_bmp != 0 {
            DeleteObject(color_bmp);
        }
        DeleteDC(dc);
        ReleaseDC(0, screen);
        return 0;
    }
    let old_bmp = SelectObject(dc, color_bmp);

    let bg_color = if paused {
        rgb(108, 120, 140)
    } else if watts >= 65.0 {
        rgb(198, 92, 28)
    } else if battery_power {
        rgb(12, 134, 122)
    } else {
        rgb(29, 86, 190)
    };
    let bg_brush = CreateSolidBrush(bg_color);
    let bg_pen = CreatePen(PS_SOLID as i32, 1, bg_color);
    let old_b = SelectObject(dc, bg_brush);
    let old_p = SelectObject(dc, bg_pen);
    let rad = (w / 4).max(3);
    RoundRect(dc, 0, 0, w, h, rad * 2, rad * 2);
    SelectObject(dc, old_b);
    SelectObject(dc, old_p);
    DeleteObject(bg_brush);
    DeleteObject(bg_pen);

    let label = if paused {
        "II".to_string()
    } else if watts >= 100.0 {
        format!("{:.0}", watts.min(999.0))
    } else {
        format!("{:.0}", watts.max(0.0))
    };
    let font_h = if label.len() >= 3 {
        -(h * 56 / 100).max(9)
    } else {
        -(h * 68 / 100).max(10)
    };
    let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
    let f = CreateFontW(
        font_h,
        0,
        0,
        0,
        FW_BOLD as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        ANTIALIASED_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32,
        face.as_ptr(),
    );
    let old_f = SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, rgb(255, 255, 255));
    let mut r = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    let mut wide_label: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
    DrawTextW(
        dc,
        wide_label.as_mut_ptr(),
        -1,
        &mut r,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(dc, old_f);
    DeleteObject(f);

    // Keep rounded-rect corners transparent; mark drawn pixels fully opaque
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
    for px in pixels.iter_mut() {
        if *px != 0 {
            *px |= 0xff00_0000;
        }
    }

    SelectObject(dc, old_bmp);
    DeleteDC(dc);
    ReleaseDC(0, screen);

    let mask_bytes = vec![0u8; (((w + 15) / 16) * 2 * h) as usize];
    let mask_bmp = CreateBitmap(w, h, 1, 1, mask_bytes.as_ptr().cast());
    let mut info: ICONINFO = zeroed();
    info.fIcon = 1;
    info.hbmMask = mask_bmp;
    info.hbmColor = color_bmp;
    let icon = CreateIconIndirect(&info);
    DeleteObject(mask_bmp);
    DeleteObject(color_bmp);
    icon
}
