use crate::ui_theme::Palette;
use std::mem::{size_of, zeroed};
use std::ptr::null;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const MINI_CLASS: &str = "PowerMonitorMiniBar";
pub const WM_MINI_OPEN: u32 = WM_APP + 20;
pub const WM_MINI_CLOSE: u32 = WM_APP + 21;

#[derive(Clone, Copy)]
pub struct MiniState {
    pub parent: HWND,
    pub palette: Palette,
    pub total_w: f64,
    pub cpu_pct: Option<f64>,
    pub gpu_temp_c: Option<f64>,
    pub battery_power: bool,
    pub paused: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn scale(n: i32, dpi: i32) -> i32 {
    (n * dpi + 48) / 96
}

unsafe fn draw_bar(hwnd: HWND, st: &MiniState) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dest = BeginPaint(hwnd, &mut ps);
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    let w = r.right.max(1);
    let h = r.bottom.max(1);
    let dc = CreateCompatibleDC(dest);
    let bmp = CreateCompatibleBitmap(dest, w, h);
    let old = SelectObject(dc, bmp);
    let dpi = (GetDpiForWindow(hwnd) as i32).max(96);

    let bg = CreateSolidBrush(st.palette.card);
    let border = CreatePen(PS_SOLID as i32, 1, st.palette.border);
    let old_b = SelectObject(dc, bg);
    let old_p = SelectObject(dc, border);
    RoundRect(dc, 0, 0, w, h, scale(14, dpi), scale(14, dpi));
    SelectObject(dc, old_b);
    SelectObject(dc, old_p);
    DeleteObject(bg);
    DeleteObject(border);

    let f = CreateFontW(
        -scale(12, dpi),
        0,
        0,
        0,
        FW_SEMIBOLD as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32,
        wide("Microsoft YaHei UI").as_ptr(),
    );
    let old_f = SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT as i32);

    let dot_color: COLORREF = if st.paused {
        st.palette.muted
    } else if st.battery_power {
        st.palette.ok_green
    } else {
        st.palette.blue
    };
    let dot_r = scale(3, dpi).max(3);
    let dot_x = scale(12, dpi);
    let dot_y = h / 2;
    let db = CreateSolidBrush(dot_color);
    let dp = CreatePen(PS_SOLID as i32, 1, dot_color);
    let ob = SelectObject(dc, db);
    let op = SelectObject(dc, dp);
    Ellipse(dc, dot_x - dot_r, dot_y - dot_r, dot_x + dot_r, dot_y + dot_r);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    DeleteObject(db);
    DeleteObject(dp);

    let power_txt = if st.paused {
        format!("{:.1} W (II)", st.total_w)
    } else {
        format!("{:.1} W", st.total_w)
    };
    let cpu_txt = st
        .cpu_pct
        .map_or_else(|| "CPU —".to_string(), |c| format!("CPU {c:.0}%"));
    let gpu_txt = st
        .gpu_temp_c
        .map_or_else(|| "GPU —".to_string(), |t| format!("{t:.0}°C"));

    let mut pr = RECT {
        left: scale(20, dpi),
        top: 0,
        right: scale(94, dpi),
        bottom: h,
    };
    SetTextColor(dc, dot_color);
    DrawTextW(
        dc,
        wide(&power_txt).as_mut_ptr(),
        -1,
        &mut pr,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    let mut cr = RECT {
        left: scale(94, dpi),
        top: 0,
        right: scale(162, dpi),
        bottom: h,
    };
    SetTextColor(dc, st.palette.ink);
    DrawTextW(
        dc,
        wide(&cpu_txt).as_mut_ptr(),
        -1,
        &mut cr,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    let mut gr = RECT {
        left: scale(162, dpi),
        top: 0,
        right: w - scale(8, dpi),
        bottom: h,
    };
    let temp_color = match st.gpu_temp_c {
        Some(t) if t >= 85.0 => st.palette.danger,
        Some(t) if t >= 75.0 => st.palette.warn,
        _ => st.palette.muted,
    };
    SetTextColor(dc, temp_color);
    DrawTextW(
        dc,
        wide(&gpu_txt).as_mut_ptr(),
        -1,
        &mut gr,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    SelectObject(dc, old_f);
    DeleteObject(f);
    BitBlt(dest, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn mini_wndproc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MiniState;
    match msg {
        WM_NCHITTEST => HTCAPTION as isize,
        WM_NCLBUTTONDBLCLK if !ptr.is_null() => {
            PostMessageW((*ptr).parent, WM_MINI_OPEN, 0, 0);
            0
        }
        WM_NCRBUTTONUP if !ptr.is_null() => {
            PostMessageW((*ptr).parent, WM_MINI_CLOSE, 0, 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT if !ptr.is_null() => {
            draw_bar(hwnd, &*ptr);
            0
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub unsafe fn create(parent: HWND, initial: MiniState, dpi: i32) -> HWND {
    let instance = GetModuleHandleW(null());
    let cls = wide(MINI_CLASS);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(mini_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: 0,
        hCursor: LoadCursorW(0, IDC_ARROW),
        hbrBackground: 0,
        lpszMenuName: null(),
        lpszClassName: cls.as_ptr(),
        hIconSm: 0,
    };
    RegisterClassExW(&wc);
    let bw = scale(224, dpi);
    let bh = scale(30, dpi);
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let x = (sw - bw - scale(24, dpi)).max(0);
    let y = scale(24, dpi);
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        cls.as_ptr(),
        wide("PowerMonitor Mini").as_ptr(),
        WS_POPUP,
        x,
        y,
        bw,
        bh,
        0,
        0,
        instance,
        null(),
    );
    if hwnd != 0 {
        let mut st = initial;
        st.parent = parent;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(st)) as isize);
        let rgn = CreateRoundRectRgn(0, 0, bw + 1, bh + 1, scale(14, dpi), scale(14, dpi));
        SetWindowRgn(hwnd, rgn, 1);
        SetLayeredWindowAttributes(hwnd, 0, 238, LWA_ALPHA);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    hwnd
}

pub unsafe fn update(hwnd: HWND, st: MiniState) {
    if hwnd == 0 {
        return;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MiniState;
    if !ptr.is_null() {
        *ptr = st;
        InvalidateRect(hwnd, null(), 0);
    }
}

pub unsafe fn destroy(hwnd: HWND) {
    if hwnd != 0 {
        DestroyWindow(hwnd);
    }
}
