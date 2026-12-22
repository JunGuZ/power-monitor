#![windows_subsystem = "windows"]

mod autostart;
mod mini_bar;
mod sensors;
mod storage;
mod ui_theme;

use chrono::{DateTime, Days, Local, NaiveDate, Utc};
use mini_bar::{MiniState, WM_MINI_CLOSE, WM_MINI_OPEN};
use sensors::{ModelOverrides, PowerModelInputs, SensorHub, SensorSnapshot};
use std::{
    collections::BTreeMap,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    time::Instant,
};
use storage::{Day, DetailPoint, EnergyState, Lang, Settings, ThemeMode, DETAIL_STEP};
use ui_theme::{create_numeric_tray_icon, format_bytes, rgb, tr, Palette};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, COLORREF, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::GdiPlus::{
    CombineModeReplace, DashStyleDash, FillModeAlternate, GdipAddPathArc, GdipAddPathBezier,
    GdipAddPathLine, GdipClonePath, GdipClosePathFigure, GdipCreateFromHDC,
    GdipCreateLineBrushFromRect, GdipCreatePath, GdipCreatePen1, GdipCreateSolidFill,
    GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDrawLine,
    GdipDrawPath, GdipFillEllipse, GdipFillPath, GdipFillRectangle, GdipResetClip,
    GdipSetClipRect, GdipSetPenDashStyle, GdipSetPenEndCap, GdipSetPenStartCap,
    GdipSetPixelOffsetMode, GdipSetSmoothingMode, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, GpGraphics, GpPath, GpPen, GpSolidFill, LineCapRound,
    LinearGradientModeVertical, PixelOffsetModeHalf, PointF, RectF, SmoothingModeAntiAlias8x8,
    UnitPixel, WrapModeTileFlipXY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, WM_MOUSELEAVE,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetCapture, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus,
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attributes: *const core::ffi::c_void, owner: i32, name: *const u16) -> isize;
}

const TRAY: u32 = WM_APP + 1;
const SAMPLE: usize = 1;
const CLASS: &str = "PowerMonitorDashboard";
const LIVE: usize = 100;
const HISTORY: usize = 101;
const LAST_7: usize = 102;
const LAST_30: usize = 103;
const PREV: usize = 104;
const NEXT: usize = 105;
const PAGE_PREV: usize = 106;
const PAGE_NEXT: usize = 107;
const SETTINGS: usize = 108;
const AUTO_START: usize = 109;
const START_HIDDEN: usize = 110;
const CLOSE_TRAY: usize = 111;
const OPEN_DATA: usize = 112;
const BACK_LIST: usize = 113;
const ZOOM_SEL: usize = 114;
const RESET_VIEW: usize = 115;
const FORM_AUTO: usize = 116;
const FORM_LAPTOP: usize = 117;
const FORM_DESKTOP: usize = 118;
const MODEL_SAVE: usize = 119;
const MODEL_RESET: usize = 120;
const SET_TAB_GENERAL: usize = 121;
const SET_TAB_MODEL: usize = 122;
const TRAY_NUMERIC: usize = 123;
const MINI_BAR_BTN: usize = 124;
const THEME_SYS: usize = 125;
const THEME_LIGHT: usize = 126;
const THEME_DARK: usize = 127;
const LANG_ZH: usize = 128;
const LANG_EN: usize = 129;
const RETENTION_CYCLE: usize = 130;
const PRUNE_NOW: usize = 131;
const EXPORT_CSV: usize = 132;
const EXPORT_JSON: usize = 133;
const TOGGLE_CPU: usize = 134;
const TOGGLE_TEMP: usize = 135;
const BUTTON_COUNT: usize = 36;
const PRICE_EDIT: usize = 150;
const BASE_EDIT: usize = 151;
const CPU_EDIT: usize = 152;
const GPU_EDIT: usize = 153;
const EDIT_COUNT: usize = 4;
const EM_SETCUEBANNER: u32 = 0x1501;
const MIN_ZOOM_MINUTES: usize = 10;
const DETAIL_MINUTE_LIMIT: usize = 120;
const SHOW: usize = 201;
const EXIT: usize = 202;
const OPEN_SETTINGS: usize = 203;
const OPEN_LIVE: usize = 204;
const OPEN_HISTORY: usize = 205;
const TOGGLE_PAUSE: usize = 206;
const TRAY_MINI_TOGGLE: usize = 207;
const TRAY_NUMERIC_TOGGLE: usize = 208;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;

unsafe fn apply_window_dark_frame(hwnd: HWND, dark: bool) {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    type SetAttr = unsafe extern "system" fn(HWND, u32, *const core::ffi::c_void, u32) -> i32;
    let dll = LoadLibraryExW(wide("dwmapi.dll").as_ptr(), 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if dll == 0 {
        return;
    }
    if let Some(proc_addr) = GetProcAddress(dll, b"DwmSetWindowAttribute\0".as_ptr()) {
        let func: SetAttr = std::mem::transmute(proc_addr);
        let val: i32 = if dark { 1 } else { 0 };
        let _ = func(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&val as *const i32).cast(),
            size_of::<i32>() as u32,
        );
    }
    FreeLibrary(dll);
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn fmt_metric(value: Option<f64>, unit: &str) -> String {
    value.map_or_else(|| "—".to_string(), |v| format!("{v:.1} {unit}"))
}

type Trend = Vec<(i64, Option<f64>, Option<f64>)>;
type DetailSeries = Vec<DetailPoint>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Live,
    History,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    ModelData,
}

fn rgb_alpha(color: COLORREF, alpha: u8) -> u32 {
    (u32::from(alpha) << 24) | ((color & 0xff) << 16) | (color & 0xff00) | ((color >> 16) & 0xff)
}

fn tangent(previous: f32, next: f32) -> f32 {
    if previous * next > 0.0 {
        2.0 * previous * next / (previous + next)
    } else {
        0.0
    }
}

unsafe fn smooth_series(
    graphics: *mut GpGraphics,
    s: &Surface,
    data: &[(f32, f32)],
    top_bound: i32,
    baseline: i32,
    color: COLORREF,
    mark_latest: bool,
) {
    if data.is_empty() {
        return;
    }
    let top_y = s.px(top_bound) as f32;
    let base = s.px(baseline) as f32;
    let points: Vec<_> = data
        .iter()
        .map(|&(x, y)| PointF {
            X: x,
            Y: y.clamp(top_y, base),
        })
        .collect();
    let mut curve: *mut GpPath = null_mut();
    if GdipCreatePath(FillModeAlternate, &mut curve) != 0 || curve.is_null() {
        return;
    }
    let first = points[0];
    let last = *points.last().unwrap();
    for i in 0..points.len().saturating_sub(1) {
        let (a, b) = (points[i], points[i + 1]);
        let delta = b.Y - a.Y;
        let left = if i == 0 {
            delta
        } else {
            tangent(a.Y - points[i - 1].Y, delta)
        };
        let right = if i + 2 == points.len() {
            delta
        } else {
            tangent(delta, points[i + 2].Y - b.Y)
        };
        let dx = (b.X - a.X) / 3.0;
        let cy1 = (a.Y + left / 3.0).clamp(top_y, base);
        let cy2 = (b.Y - right / 3.0).clamp(top_y, base);
        GdipAddPathBezier(curve, a.X, a.Y, a.X + dx, cy1, b.X - dx, cy2, b.X, b.Y);
    }
    let mut area_path = null_mut();
    if points.len() > 1 && GdipClonePath(curve, &mut area_path) == 0 {
        GdipAddPathLine(area_path, last.X, last.Y, last.X, base);
        GdipAddPathLine(area_path, last.X, base, first.X, base);
        GdipClosePathFigure(area_path);
        let mut area = null_mut();
        let top = points.iter().map(|p| p.Y).fold(base, f32::min);
        let gradient_rect = RectF {
            X: first.X,
            Y: top,
            Width: (last.X - first.X).max(1.0),
            Height: (base - top).max(1.0),
        };
        if GdipCreateLineBrushFromRect(
            &gradient_rect,
            rgb_alpha(color, 46),
            rgb_alpha(color, 2),
            LinearGradientModeVertical,
            WrapModeTileFlipXY,
            &mut area,
        ) == 0
        {
            GdipFillPath(graphics, area.cast(), area_path);
            GdipDeleteBrush(area.cast());
        }
        GdipDeletePath(area_path);
    }
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(
        rgb_alpha(color, 255),
        s.px(2).max(2) as f32,
        UnitPixel,
        &mut pen,
    ) == 0
    {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawPath(graphics, pen, curve);
        GdipDeletePen(pen);
    }
    if mark_latest || points.len() == 1 {
        let mut brush: *mut GpSolidFill = null_mut();
        let pt = points[points.len() - 1];
        if GdipCreateSolidFill(rgb_alpha(color, 255), &mut brush) == 0 {
            let r = s.px(3) as f32;
            GdipFillEllipse(
                graphics,
                brush.cast(),
                pt.X - r,
                pt.Y - r,
                r * 2.0,
                r * 2.0,
            );
            GdipDeleteBrush(brush.cast());
        }
    }
    GdipDeletePath(curve);
}

unsafe fn plot_xy_series(
    s: &Surface,
    chart: (i32, i32, i32, i32),
    values: &[(f32, Option<f64>, Option<f64>)],
    max: f64,
    mark_latest: bool,
) {
    let baseline = chart.1 + chart.3;
    let base_px = s.px(baseline) as f32;
    let height_px = (s.px(chart.1 + chart.3) - s.px(chart.1)) as f32;
    GdiFlush();
    let mut graphics = null_mut();
    if GdipCreateFromHDC(s.dc, &mut graphics) != 0 {
        return;
    }
    GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias8x8);
    GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
    let pad = s.px(4) as f32;
    GdipSetClipRect(
        graphics,
        s.px(chart.0) as f32 - pad,
        s.px(chart.1) as f32 - pad,
        (s.px(chart.0 + chart.2) - s.px(chart.0)) as f32 + pad * 2.0,
        height_px + pad * 2.0,
        CombineModeReplace,
    );
    for (j, color) in [s.pal.blue_line, s.pal.teal].into_iter().enumerate() {
        let mut segment = Vec::new();
        for &(xx, total, gpu) in values {
            if let Some(value) = if j == 0 { total } else { gpu } {
                let yy = base_px - (height_px * (value / max).clamp(0.0, 1.0) as f32);
                segment.push((xx, yy));
            } else {
                smooth_series(graphics, s, &segment, chart.1, baseline, color, false);
                segment.clear();
            }
        }
        smooth_series(graphics, s, &segment, chart.1, baseline, color, mark_latest);
    }
    GdipResetClip(graphics);
    GdipDeleteGraphics(graphics);
}

unsafe fn plot_overlay_line(
    s: &Surface,
    chart: (i32, i32, i32, i32),
    values: &[(f32, Option<f64>)],
    max_val: f64,
    color: COLORREF,
    dashed: bool,
) {
    let baseline = chart.1 + chart.3;
    let base_px = s.px(baseline) as f32;
    let top_px = s.px(chart.1) as f32;
    let height_px = base_px - top_px;
    GdiFlush();
    let mut graphics = null_mut();
    if GdipCreateFromHDC(s.dc, &mut graphics) != 0 {
        return;
    }
    GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias8x8);
    let pad = s.px(2) as f32;
    GdipSetClipRect(
        graphics,
        s.px(chart.0) as f32 - pad,
        top_px - pad,
        (s.px(chart.0 + chart.2) - s.px(chart.0)) as f32 + pad * 2.0,
        height_px + pad * 2.0,
        CombineModeReplace,
    );
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(
        rgb_alpha(color, 215),
        s.px(1).max(1) as f32 * 1.6,
        UnitPixel,
        &mut pen,
    ) == 0
    {
        if dashed {
            GdipSetPenDashStyle(pen, DashStyleDash);
        }
        let mut segment: Vec<(f32, f32)> = Vec::new();
        let draw_seg = |seg: &[(f32, f32)]| {
            if seg.len() < 2 {
                return;
            }
            for pair in seg.windows(2) {
                GdipDrawLine(graphics, pen, pair[0].0, pair[0].1, pair[1].0, pair[1].1);
            }
        };
        for &(xx, val) in values {
            if let Some(v) = val {
                let yy = (base_px - height_px * (v / max_val).clamp(0.0, 1.0) as f32)
                    .clamp(top_px, base_px);
                segment.push((xx, yy));
            } else {
                draw_seg(&segment);
                segment.clear();
            }
        }
        draw_seg(&segment);
        GdipDeletePen(pen);
    }
    GdipResetClip(graphics);
    GdipDeleteGraphics(graphics);
}

unsafe fn draw_dashed_hline(s: &Surface, x1: i32, x2: i32, y: i32, color: COLORREF, alpha: u8) {
    GdiFlush();
    let mut graphics = null_mut();
    if GdipCreateFromHDC(s.dc, &mut graphics) != 0 {
        return;
    }
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(rgb_alpha(color, alpha), 1.0, UnitPixel, &mut pen) == 0 {
        GdipSetPenDashStyle(pen, DashStyleDash);
        let yy = s.px(y) as f32 + 0.5;
        GdipDrawLine(graphics, pen, s.px(x1) as f32, yy, s.px(x2) as f32, yy);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(graphics);
}

unsafe fn draw_hover_marker(s: &Surface, x: i32, y: i32, color: COLORREF) {
    let radius = s.px(4).max(3);
    let brush = CreateSolidBrush(s.pal.card);
    let pen = CreatePen(PS_SOLID as i32, s.px(2).max(2), color);
    let old_b = SelectObject(s.dc, brush);
    let old_p = SelectObject(s.dc, pen);
    Ellipse(
        s.dc,
        s.px(x) - radius,
        s.px(y) - radius,
        s.px(x) + radius + 1,
        s.px(y) + radius + 1,
    );
    SelectObject(s.dc, old_b);
    SelectObject(s.dc, old_p);
    DeleteObject(brush);
    DeleteObject(pen);
}

unsafe fn draw_tooltip(
    s: &Surface,
    chart: (i32, i32, i32, i32),
    anchor_x: i32,
    anchor_y: i32,
    header: &str,
    rows: &[(COLORREF, String)],
) {
    let tip_w = rows
        .iter()
        .map(|(_, text)| 28 + text.chars().count() as i32 * 8)
        .fold(152, i32::max)
        .min((chart.2 - 12).max(120));
    let tip_h = 34 + (rows.len().max(1) as i32) * 20;
    let tx = if anchor_x + 14 + tip_w <= chart.0 + chart.2 {
        anchor_x + 14
    } else {
        anchor_x - tip_w - 14
    }
    .clamp(chart.0, (chart.0 + chart.2 - tip_w).max(chart.0));
    let above_y = anchor_y - tip_h - 10;
    let below_y = anchor_y + 12;
    let ty = if above_y >= chart.1 + 4 {
        above_y
    } else if below_y + tip_h <= chart.1 + chart.3 - 4 {
        below_y
    } else {
        chart.1 + 8
    };
    s.panel(tx + 2, ty + 3, tip_w, tip_h, s.pal.shadow, s.pal.shadow, 10);
    s.panel(tx, ty, tip_w, tip_h, s.pal.card, s.pal.tip_border, 10);
    s.text((tx + 11, ty + 6, tip_w - 22, 18), header, s.sm, s.pal.muted, DT_LEFT);
    for (i, (color, text)) in rows.iter().enumerate() {
        s.text(
            (tx + 11, ty + 26 + i as i32 * 20, tip_w - 22, 18),
            text,
            s.sm,
            *color,
            DT_LEFT,
        );
    }
}

unsafe fn rounded_path(x: f32, y: f32, width: f32, height: f32, radius: f32) -> *mut GpPath {
    let mut path = null_mut();
    if GdipCreatePath(FillModeAlternate, &mut path) != 0 || path.is_null() {
        return null_mut();
    }
    let diameter = radius * 2.0;
    let right = x + width - diameter;
    let bottom = y + height - diameter;
    GdipAddPathArc(path, x, y, diameter, diameter, 180.0, 90.0);
    GdipAddPathArc(path, right, y, diameter, diameter, 270.0, 90.0);
    GdipAddPathArc(path, right, bottom, diameter, diameter, 0.0, 90.0);
    GdipAddPathArc(path, x, bottom, diameter, diameter, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

unsafe fn fill_rounded(
    graphics: *mut GpGraphics,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    color: u32,
) {
    let path = rounded_path(x, y, width, height, radius);
    if path.is_null() {
        return;
    }
    let mut brush: *mut GpSolidFill = null_mut();
    if GdipCreateSolidFill(color, &mut brush) == 0 {
        GdipFillPath(graphics, brush.cast(), path);
        GdipDeleteBrush(brush.cast());
    }
    GdipDeletePath(path);
}

unsafe fn stroke_rounded(
    graphics: *mut GpGraphics,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    color: u32,
    thickness: f32,
) {
    let path = rounded_path(x, y, width, height, radius);
    if path.is_null() {
        return;
    }
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(color, thickness, UnitPixel, &mut pen) == 0 {
        GdipDrawPath(graphics, pen, path);
        GdipDeletePen(pen);
    }
    GdipDeletePath(path);
}

unsafe fn draw_switch(
    d: &DRAWITEMSTRUCT,
    on: bool,
    pressed: bool,
    dpi: i32,
    font: isize,
    pal: Palette,
) {
    let r = d.rcItem;
    let card_bg = CreateSolidBrush(pal.card);
    FillRect(d.hDC, &r, card_bg);
    DeleteObject(card_bg);
    let mut text = [0u16; 32];
    GetWindowTextW(d.hwndItem, text.as_mut_ptr(), text.len() as i32);
    let px = |value: i32| scale(value, dpi) as f32;
    let track_w = px(44);
    let track_h = px(24);
    let track_x = r.right as f32 - track_w - px(4);
    let track_y = (r.top + r.bottom) as f32 / 2.0 - track_h / 2.0;
    let old_font = SelectObject(d.hDC, font);
    SetBkMode(d.hDC, TRANSPARENT as i32);
    SetTextColor(d.hDC, if on { pal.blue } else { pal.muted });
    let mut label_rect = RECT {
        left: r.left + px(2) as i32,
        top: r.top,
        right: track_x as i32 - px(8) as i32,
        bottom: r.bottom,
    };
    DrawTextW(
        d.hDC,
        text.as_ptr(),
        -1,
        &mut label_rect,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(d.hDC, old_font);

    GdiFlush();
    let mut graphics = null_mut();
    if GdipCreateFromHDC(d.hDC, &mut graphics) == 0 {
        GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias8x8);
        let track_color = if on {
            if pressed {
                pal.blue
            } else {
                pal.blue_line
            }
        } else if pressed {
            pal.switch_border
        } else {
            pal.switch_off
        };
        fill_rounded(
            graphics,
            track_x,
            track_y,
            track_w,
            track_h,
            track_h / 2.0,
            rgb_alpha(track_color, 255),
        );
        if !on {
            stroke_rounded(
                graphics,
                track_x,
                track_y,
                track_w,
                track_h,
                track_h / 2.0,
                rgb_alpha(pal.switch_border, 190),
                (dpi as f32 / 96.0).max(1.0),
            );
        }
        let knob = px(18);
        let margin = px(3);
        let knob_x = if on {
            track_x + track_w - knob - margin
        } else {
            track_x + margin
        };
        let knob_y = track_y + (track_h - knob) / 2.0;
        let mut shadow: *mut GpSolidFill = null_mut();
        if GdipCreateSolidFill(rgb_alpha(rgb(10, 20, 40), 50), &mut shadow) == 0 {
            GdipFillEllipse(graphics, shadow.cast(), knob_x, knob_y + px(1), knob, knob);
            GdipDeleteBrush(shadow.cast());
        }
        let mut thumb: *mut GpSolidFill = null_mut();
        if GdipCreateSolidFill(rgb_alpha(rgb(255, 255, 255), 255), &mut thumb) == 0 {
            GdipFillEllipse(graphics, thumb.cast(), knob_x, knob_y, knob, knob);
            GdipDeleteBrush(thumb.cast());
        }
        if d.itemState & ODS_FOCUS != 0 {
            stroke_rounded(
                graphics,
                r.left as f32 + px(2),
                r.top as f32 + px(2),
                (r.right - r.left) as f32 - px(4),
                (r.bottom - r.top) as f32 - px(4),
                px(10),
                rgb_alpha(pal.blue_line, 165),
                (dpi as f32 / 72.0).max(1.0),
            );
        }
        GdipDeleteGraphics(graphics);
    }
}

unsafe fn draw_zoom_button(d: &DRAWITEMSTRUCT, dpi: i32, font: isize, pal: Palette) {
    let r = d.rcItem;
    let pressed = d.itemState & ODS_SELECTED != 0;
    let brush = CreateSolidBrush(if pressed { pal.tint } else { pal.card });
    let pen = CreatePen(PS_SOLID as i32, 1, pal.blue_line);
    let old_brush = SelectObject(d.hDC, brush);
    let old_pen = SelectObject(d.hDC, pen);
    RoundRect(
        d.hDC,
        r.left,
        r.top,
        r.right,
        r.bottom,
        scale(12, dpi),
        scale(12, dpi),
    );
    SelectObject(d.hDC, old_brush);
    SelectObject(d.hDC, old_pen);
    DeleteObject(brush);
    DeleteObject(pen);
    let mut text = [0u16; 64];
    GetWindowTextW(d.hwndItem, text.as_mut_ptr(), text.len() as i32);
    let old_font = SelectObject(d.hDC, font);
    SetBkMode(d.hDC, TRANSPARENT as i32);
    SetTextColor(d.hDC, pal.blue);
    let mut text_rect = RECT {
        left: r.left + scale(29, dpi),
        top: r.top,
        right: r.right - scale(6, dpi),
        bottom: r.bottom,
    };
    DrawTextW(
        d.hDC,
        text.as_ptr(),
        -1,
        &mut text_rect,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );
    let radius = scale(4, dpi).max(3);
    let cx = r.left + scale(17, dpi);
    let cy = (r.top + r.bottom) / 2 - scale(1, dpi);
    let icon_pen = CreatePen(PS_SOLID as i32, scale(2, dpi).max(1), pal.blue);
    let old_icon_pen = SelectObject(d.hDC, icon_pen);
    let old_icon_brush = SelectObject(d.hDC, GetStockObject(NULL_BRUSH as i32));
    Ellipse(
        d.hDC,
        cx - radius,
        cy - radius,
        cx + radius + 1,
        cy + radius + 1,
    );
    MoveToEx(d.hDC, cx + radius - 1, cy + radius - 1, null_mut());
    LineTo(d.hDC, cx + radius + 3, cy + radius + 3);
    SelectObject(d.hDC, old_icon_pen);
    SelectObject(d.hDC, old_icon_brush);
    DeleteObject(icon_pen);
    if d.itemState & ODS_FOCUS != 0 {
        let inset = scale(3, dpi);
        let focus = RECT {
            left: r.left + inset,
            top: r.top + inset,
            right: r.right - inset,
            bottom: r.bottom - inset,
        };
        DrawFocusRect(d.hDC, &focus);
    }
    SelectObject(d.hDC, old_font);
}

fn normalized_selection(from: usize, to: usize) -> (usize, usize) {
    let mut start = from.min(to).min(1440);
    let mut end = from.max(to).min(1440);
    if end.saturating_sub(start) < MIN_ZOOM_MINUTES {
        let center = (start + end) / 2;
        start = center.saturating_sub(MIN_ZOOM_MINUTES / 2);
        if start + MIN_ZOOM_MINUTES > 1440 {
            start = 1440 - MIN_ZOOM_MINUTES;
        }
        end = start + MIN_ZOOM_MINUTES;
    }
    (start, end)
}

fn nice_axis_max(raw: f64) -> f64 {
    let v = raw.max(1.0);
    const NICE: [f64; 22] = [
        8.0, 12.0, 16.0, 20.0, 24.0, 28.0, 32.0, 40.0, 48.0, 60.0, 80.0, 100.0, 120.0, 160.0,
        200.0, 240.0, 300.0, 400.0, 500.0, 600.0, 800.0, 1000.0,
    ];
    for step in NICE {
        if v <= step {
            return step;
        }
    }
    (v / 200.0).ceil() * 200.0
}

fn nice_bar_max(raw: f64) -> f64 {
    let v = raw.max(0.01);
    const NICE: [f64; 16] = [
        0.05, 0.1, 0.2, 0.4, 0.5, 0.8, 1.0, 1.2, 1.6, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0,
    ];
    for step in NICE {
        if v <= step {
            return step;
        }
    }
    (v / 2.0).ceil() * 2.0
}

fn compute_nice_x_ticks(start_min: usize, end_min: usize) -> Vec<usize> {
    let span = end_min.saturating_sub(start_min);
    if span == 0 {
        return vec![start_min];
    }
    const STEPS: [usize; 12] = [2, 5, 10, 15, 20, 30, 60, 120, 180, 240, 360, 480];
    let step = STEPS
        .iter()
        .copied()
        .find(|&st| span / st <= 6)
        .unwrap_or(480);
    let mut ticks = Vec::new();
    let first = start_min.div_ceil(step) * step;
    if first > start_min && (first - start_min) >= step / 2 {
        ticks.push(start_min);
    }
    let mut t = first;
    while t <= end_min {
        ticks.push(t);
        t += step;
    }
    if let Some(&last) = ticks.last() {
        if last < end_min && (end_min - last) >= step / 2 {
            ticks.push(end_min);
        }
    }
    if ticks.is_empty() {
        ticks.push(start_min);
        ticks.push(end_min);
    }
    ticks
}

#[derive(Clone, Copy, Debug)]
struct SeriesStats {
    avg_w: f64,
    min_w: f64,
    max_w: f64,
    gpu_avg_w: Option<f64>,
    kwh: f64,
}

fn compute_series_stats(
    series: &DetailSeries,
    step_sec: u32,
    start_sec: u32,
    end_sec: u32,
) -> Option<SeriesStats> {
    let mut count = 0usize;
    let mut sum_w = 0.0;
    let mut min_w = f64::INFINITY;
    let mut max_w = f64::NEG_INFINITY;
    let mut gpu_count = 0usize;
    let mut gpu_sum = 0.0;
    for p in series {
        if p.offset < start_sec || p.offset >= end_sec {
            continue;
        }
        if let Some(w) = p.total_w {
            count += 1;
            sum_w += w;
            min_w = min_w.min(w);
            max_w = max_w.max(w);
        }
        if let Some(g) = p.gpu_w {
            gpu_count += 1;
            gpu_sum += g;
        }
    }
    if count == 0 {
        return None;
    }
    let avg_w = sum_w / count as f64;
    let kwh = sum_w * step_sec as f64 / 3_600_000.0;
    Some(SeriesStats {
        avg_w,
        min_w,
        max_w,
        gpu_avg_w: (gpu_count > 0).then(|| gpu_sum / gpu_count as f64),
        kwh,
    })
}

fn live_gpu_height(gpu_count: usize) -> i32 {
    if gpu_count == 0 {
        66
    } else {
        56 + (gpu_count.min(2) as i32) * 28
    }
}

fn live_chart(w: i32, h: i32, gpu_count: usize) -> (i32, i32, i32, i32) {
    let y = 182 + live_gpu_height(gpu_count) + 12;
    (80, y + 58, (w - 128).max(1), (h - y - 118).max(1))
}

fn history_bar_chart(w: i32) -> (i32, i32, i32, i32) {
    (74, 229, (w - 118).max(1), 71)
}

fn detail_chart(w: i32, h: i32) -> (i32, i32, i32, i32) {
    (78, 250, (w - 126).max(1), (h - 318).max(1))
}

fn history_table_layout(h: i32) -> (i32, i32, usize) {
    let top = 338;
    let body_top = top + 30;
    let row_h = 28;
    let visible = ((h - body_top - 64) / row_h).max(1) as usize;
    (top, body_top, visible)
}

fn fmt_cost(kwh: f64, price: Option<f64>) -> Option<String> {
    price.map(|p| format!("¥{:.2}", kwh * p))
}

fn in_rect(mx: i32, my: i32, r: (i32, i32, i32, i32)) -> bool {
    mx >= r.0 && mx <= r.0 + r.2 && my >= r.1 && my <= r.1 + r.3
}

fn format_duration(secs: u64) -> String {
    if secs >= 3600 {
        let minutes = secs % 3600 / 60;
        if minutes == 0 {
            format!("{}小时", secs / 3600)
        } else {
            format!("{}小时{}分", secs / 3600, minutes)
        }
    } else if secs >= 60 {
        format!("{} 分", secs / 60)
    } else {
        format!("{secs} 秒")
    }
}

fn chart_x_to_minute(x: i32, chart: (i32, i32, i32, i32), view: (usize, usize)) -> usize {
    let fraction = ((x - chart.0) as f64 / chart.2 as f64).clamp(0.0, 1.0);
    let minute = view.0 as f64 + fraction * view.1.saturating_sub(view.0) as f64;
    (minute.round() as usize).clamp(view.0, view.1)
}

fn minute_to_chart_x(minute: usize, chart: (i32, i32, i32, i32), view: (usize, usize)) -> i32 {
    let span = view.1.saturating_sub(view.0).max(1) as f64;
    chart.0
        + ((minute.clamp(view.0, view.1) - view.0) as f64 / span * chart.2 as f64).round() as i32
}

fn format_clock(seconds: u32, with_seconds: bool) -> String {
    if seconds >= 86_400 {
        return "24:00".to_string();
    }
    let hour = seconds / 3600;
    let minute = seconds % 3600 / 60;
    if with_seconds {
        format!("{hour:02}:{minute:02}:{:02}", seconds % 60)
    } else {
        format!("{hour:02}:{minute:02}")
    }
}

fn mouse_logical(lp: LPARAM, dpi: i32) -> (i32, i32) {
    let x = (lp & 0xffff) as u16 as i16 as i32;
    let y = ((lp >> 16) & 0xffff) as u16 as i16 as i32;
    (x * 96 / dpi, y * 96 / dpi)
}

fn hovered_series_index(a: &App, mx: i32, chart: (i32, i32, i32, i32)) -> Option<usize> {
    if a.detail_data.is_empty() || a.detail_step == 0 || chart.2 <= 0 {
        return None;
    }
    let view = a.detail_view;
    let start_sec = view.0 as f64 * 60.0;
    let span_sec = view.1.saturating_sub(view.0).max(1) as f64 * 60.0;
    let fraction = ((mx - chart.0) as f64 / chart.2 as f64).clamp(0.0, 1.0);
    let target = start_sec + fraction * span_sec;
    let first = a.detail_data[0].offset as f64;
    let index = ((target - first) / a.detail_step as f64).round() as isize;
    Some(index.clamp(0, a.detail_data.len() as isize - 1) as usize)
}

struct FontCache {
    dpi: i32,
    sm: isize,
    md: isize,
    title: isize,
    value: isize,
    unit: isize,
    btn: isize,
}

impl FontCache {
    fn empty() -> Self {
        Self {
            dpi: 0,
            sm: 0,
            md: 0,
            title: 0,
            value: 0,
            unit: 0,
            btn: 0,
        }
    }
    unsafe fn ensure(&mut self, dpi: i32) {
        if self.dpi == dpi && self.sm != 0 {
            return;
        }
        self.clear();
        self.dpi = dpi;
        self.sm = font(12, dpi, FW_NORMAL);
        self.md = font(14, dpi, FW_SEMIBOLD);
        self.title = font(23, dpi, FW_BOLD);
        self.value = font(34, dpi, FW_BOLD);
        self.unit = font(16, dpi, FW_SEMIBOLD);
        self.btn = font(13, dpi, FW_SEMIBOLD);
    }
    unsafe fn clear(&mut self) {
        for f in [
            self.sm, self.md, self.title, self.value, self.unit, self.btn,
        ] {
            if f != 0 {
                DeleteObject(f);
            }
        }
        *self = Self::empty();
    }
}

struct App {
    sensor: SensorHub,
    snap: SensorSnapshot,
    energy: EnergyState,
    days: BTreeMap<NaiveDate, Day>,
    trend: Trend,
    history_day: Option<NaiveDate>,
    detail_data: DetailSeries,
    detail_step: u32,
    detail_view: (usize, usize),
    detail_selection: Option<(usize, usize)>,
    detail_drag_from: Option<usize>,
    detail_drag_origin_x: i32,
    detail_dragging: bool,
    detail_hover: Option<usize>,
    detail_show_cpu: bool,
    detail_show_temp: bool,
    live_hover: Option<usize>,
    history_bar_hover: Option<usize>,
    history_row_hover: Option<usize>,
    hover_btn: Option<usize>,
    today: NaiveDate,
    end: NaiveDate,
    range: i64,
    view: View,
    settings_tab: SettingsTab,
    page: usize,
    ticks: u64,
    last: (Instant, DateTime<Utc>),
    tray: bool,
    tray_icon: HICON,
    mini_hwnd: HWND,
    paused: bool,
    controls: [HWND; BUTTON_COUNT],
    edits: [HWND; EDIT_COUNT],
    fonts: FontCache,
    pal: Palette,
    edit_bg: isize,
    query_error: Option<String>,
    settings: Settings,
    auto_start: bool,
    settings_notice: Option<String>,
    settings_notice_ok: bool,
    db_size_bytes: Option<u64>,
}

impl App {
    fn new() -> Self {
        let mut sensor = SensorHub::new();
        let today = Local::now().date_naive();
        let mut energy = EnergyState::load();
        let mut settings_notice = None;
        let settings = match energy.load_settings() {
            Ok(settings) => settings,
            Err(error) => {
                settings_notice = Some(format!("读取界面设置失败：{error}"));
                Settings::default()
            }
        };
        if settings.retention_days > 0 {
            let _ = energy.prune_detail_older_than(settings.retention_days, today);
        }
        sensor.set_overrides(ModelOverrides {
            laptop: settings.model_laptop,
            base_w: settings.model_base_w,
            cpu_load_w: settings.model_cpu_load_w,
            gpu_load_w: settings.model_gpu_load_w,
        });
        let snap = sensor.sample();
        let auto_start = match std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| autostart::is_enabled(&exe))
        {
            Ok(enabled) => enabled,
            Err(error) => {
                settings_notice = Some(error);
                false
            }
        };
        let pal = Palette::resolve(settings.theme);
        let mut app = Self {
            sensor,
            snap,
            energy,
            days: BTreeMap::new(),
            trend: Vec::new(),
            history_day: None,
            detail_data: Vec::new(),
            detail_step: 60,
            detail_view: (0, 1440),
            detail_selection: None,
            detail_drag_from: None,
            detail_drag_origin_x: 0,
            detail_dragging: false,
            detail_hover: None,
            detail_show_cpu: false,
            detail_show_temp: false,
            live_hover: None,
            history_bar_hover: None,
            history_row_hover: None,
            hover_btn: None,
            today,
            end: today,
            range: 7,
            view: View::Live,
            settings_tab: SettingsTab::General,
            page: 0,
            ticks: 0,
            last: (Instant::now(), Utc::now()),
            tray: false,
            tray_icon: 0,
            mini_hwnd: 0,
            paused: false,
            controls: [0; BUTTON_COUNT],
            edits: [0; EDIT_COUNT],
            fonts: FontCache::empty(),
            pal,
            edit_bg: 0,
            query_error: None,
            settings,
            auto_start,
            settings_notice,
            settings_notice_ok: false,
            db_size_bytes: EnergyState::db_file_size(),
        };
        app.refresh();
        app
    }

    fn lang(&self) -> Lang {
        self.settings.lang
    }

    unsafe fn refresh_palette(&mut self, hwnd: HWND) {
        self.pal = Palette::resolve(self.settings.theme);
        if self.edit_bg != 0 {
            DeleteObject(self.edit_bg);
        }
        self.edit_bg = CreateSolidBrush(self.pal.edit_bg);
        apply_window_dark_frame(hwnd, self.pal.dark);
        self.sync_mini_bar(hwnd);
    }

    fn mini_state(&self, parent: HWND) -> MiniState {
        let gpu_temp_c = self.snap.gpus.iter().filter_map(|g| g.temp_c).reduce(f64::max);
        MiniState {
            parent,
            palette: self.pal,
            total_w: self.snap.total_w,
            cpu_pct: self.snap.cpu_pct,
            gpu_temp_c,
            battery_power: self.snap.battery_power,
            paused: self.paused,
        }
    }

    unsafe fn sync_mini_bar(&mut self, hwnd: HWND) {
        if self.settings.mini_bar {
            if self.mini_hwnd == 0 {
                let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
                self.mini_hwnd = mini_bar::create(hwnd, self.mini_state(hwnd), dpi);
            } else {
                mini_bar::update(self.mini_hwnd, self.mini_state(hwnd));
            }
        } else if self.mini_hwnd != 0 {
            mini_bar::destroy(self.mini_hwnd);
            self.mini_hwnd = 0;
        }
    }

    fn toggle_tray_numeric(&mut self) {
        let mut next = self.settings;
        next.tray_numeric_icon = !next.tray_numeric_icon;
        self.update_settings(next, None);
    }

    unsafe fn toggle_mini_bar(&mut self, hwnd: HWND) {
        let mut next = self.settings;
        next.mini_bar = !next.mini_bar;
        self.update_settings(next, None);
        self.sync_mini_bar(hwnd);
    }

    unsafe fn set_theme(&mut self, hwnd: HWND, theme: ThemeMode) {
        let mut next = self.settings;
        next.theme = theme;
        self.update_settings(next, None);
        self.refresh_palette(hwnd);
    }

    unsafe fn set_lang(&mut self, hwnd: HWND, lang: Lang) {
        let mut next = self.settings;
        next.lang = lang;
        self.update_settings(next, None);
        SetWindowTextW(
            hwnd,
            wide(tr(lang, "功率监控", "PowerMonitor")).as_ptr(),
        );
    }

    fn cycle_retention(&mut self) {
        let next_days = match self.settings.retention_days {
            0 => 30,
            30 => 90,
            90 => 180,
            180 => 365,
            _ => 0,
        };
        let mut next = self.settings;
        next.retention_days = next_days;
        let msg = if next_days == 0 {
            tr(self.lang(), "已设为永久保留历史明细。", "Detail retention set to forever.")
        } else {
            tr(self.lang(), "已更新历史明细保留周期，启动时自动清理。", "Detail retention updated; pruned on startup.")
        };
        self.update_settings(next, Some(msg));
    }

    fn prune_now(&mut self) {
        if self.settings.retention_days == 0 {
            self.settings_notice = Some(
                tr(
                    self.lang(),
                    "当前为永久保留；请先选择 30/90/180/365 天保留周期。",
                    "Retention is set to forever; pick 30/90/180/365 days first.",
                )
                .to_string(),
            );
            self.settings_notice_ok = false;
            return;
        }
        match self
            .energy
            .prune_detail_older_than(self.settings.retention_days, self.today)
        {
            Ok(removed) => {
                self.db_size_bytes = EnergyState::db_file_size();
                let msg = match self.lang() {
                    Lang::Zh => format!("已清理 {removed} 条过期 10 秒明细（日总量已保留）。"),
                    Lang::En => format!("Pruned {removed} expired 10s detail rows (daily totals kept)."),
                };
                self.settings_notice = Some(msg);
                self.settings_notice_ok = true;
            }
            Err(e) => {
                self.settings_notice = Some(format!(
                    "{}{e}",
                    tr(self.lang(), "清理失败：", "Prune failed: ")
                ));
                self.settings_notice_ok = false;
            }
        }
    }

    fn export_data(&mut self, json: bool) {
        let dir = match EnergyState::data_dir() {
            Ok(d) => d.join("exports"),
            Err(e) => {
                self.settings_notice = Some(e.to_string());
                self.settings_notice_ok = false;
                return;
            }
        };
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let ext = if json { "json" } else { "csv" };
        let path = dir.join(format!("power-export-{stamp}.{ext}"));
        let res = if json {
            self.energy.export_daily_json(&path, self.settings.effective_price())
        } else {
            self.energy.export_daily_csv(&path, self.settings.effective_price())
        };
        match res {
            Ok(days) => {
                let name = path.file_name().unwrap().to_string_lossy();
                let msg = match self.lang() {
                    Lang::Zh => format!("已导出 {days} 天汇总 → exports\\{name}"),
                    Lang::En => format!("Exported {days} days → exports\\{name}"),
                };
                self.settings_notice = Some(msg);
                self.settings_notice_ok = true;
            }
            Err(e) => {
                self.settings_notice = Some(format!(
                    "{}{e}",
                    tr(self.lang(), "导出失败：", "Export failed: ")
                ));
                self.settings_notice_ok = false;
            }
        }
    }

    fn history(&self) -> bool {
        self.view == View::History
    }

    fn apply_model_overrides(&mut self) {
        self.sensor.set_overrides(ModelOverrides {
            laptop: self.settings.model_laptop,
            base_w: self.settings.model_base_w,
            cpu_load_w: self.settings.model_cpu_load_w,
            gpu_load_w: self.settings.model_gpu_load_w,
        });
    }

    fn toggle_auto_start(&mut self) {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| {
                autostart::set_enabled(!self.auto_start, &exe)?;
                autostart::is_enabled(&exe)
            });
        match result {
            Ok(enabled) => {
                self.auto_start = enabled;
                self.settings_notice = None;
                self.settings_notice_ok = false;
            }
            Err(error) => {
                self.settings_notice = Some(error);
                self.settings_notice_ok = false;
            }
        }
    }

    fn update_settings(&mut self, next: Settings, ok_msg: Option<&str>) {
        match self.energy.save_settings(next) {
            Ok(()) => {
                self.settings = next;
                self.apply_model_overrides();
                self.settings_notice = ok_msg.map(str::to_string);
                self.settings_notice_ok = ok_msg.is_some();
            }
            Err(error) => {
                self.settings_notice = Some(format!("保存界面设置失败：{error}"));
                self.settings_notice_ok = false;
            }
        }
    }

    fn toggle_start_hidden(&mut self) {
        let mut next = self.settings;
        next.start_hidden = !next.start_hidden;
        self.update_settings(next, None);
    }

    fn toggle_close_to_tray(&mut self) {
        let mut next = self.settings;
        next.close_to_tray = !next.close_to_tray;
        self.update_settings(next, None);
    }

    fn set_form_factor(&mut self, laptop: Option<bool>) {
        let mut next = self.settings;
        next.model_laptop = laptop;
        self.update_settings(next, Some("已切换设备形态并立即生效。"));
        self.snap = self.sensor.sample();
    }

    unsafe fn sync_edits_from_settings(&self) {
        let set_text = |hwnd: HWND, val: Option<f64>| {
            let text = val.map_or_else(String::new, |v| {
                if (v - v.round()).abs() < 0.005 {
                    format!("{v:.0}")
                } else {
                    format!("{v:.2}")
                }
            });
            SetWindowTextW(hwnd, wide(&text).as_ptr());
        };
        set_text(
            self.edits[PRICE_EDIT - PRICE_EDIT],
            self.settings.electricity_price,
        );
        set_text(self.edits[BASE_EDIT - PRICE_EDIT], self.settings.model_base_w);
        set_text(
            self.edits[CPU_EDIT - PRICE_EDIT],
            self.settings.model_cpu_load_w,
        );
        set_text(
            self.edits[GPU_EDIT - PRICE_EDIT],
            self.settings.model_gpu_load_w,
        );
    }

    unsafe fn read_edit_opt(hwnd: HWND, label: &str, max_val: f64, allow_zero: bool) -> Result<Option<f64>, String> {
        let mut buf = [0u16; 64];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) as usize;
        let text = String::from_utf16_lossy(&buf[..len]).trim().to_string();
        if text.is_empty() {
            return Ok(None);
        }
        let val = text
            .parse::<f64>()
            .map_err(|_| format!("{label}请输入有效的数字"))?;
        if !val.is_finite() || val < 0.0 || val > max_val {
            return Err(format!("{label}超出合理范围（0–{max_val:.0}）"));
        }
        if !allow_zero && val == 0.0 {
            return Ok(None);
        }
        Ok(Some(val))
    }

    unsafe fn save_model_from_edits(&mut self) {
        let parsed = (|| -> Result<Settings, String> {
            let price = Self::read_edit_opt(self.edits[0], "电价", 1000.0, false)?;
            let base = Self::read_edit_opt(self.edits[1], "基础功耗", 10_000.0, true)?;
            let cpu = Self::read_edit_opt(self.edits[2], "CPU 满载功耗", 10_000.0, true)?;
            let gpu = Self::read_edit_opt(self.edits[3], "GPU 满载功耗", 10_000.0, true)?;
            let mut next = self.settings;
            next.electricity_price = price;
            next.model_base_w = base;
            next.model_cpu_load_w = cpu;
            next.model_gpu_load_w = gpu;
            Ok(next)
        })();
        match parsed {
            Ok(next) => {
                self.update_settings(next, Some("已保存电价与估算参数，立即生效。"));
                self.snap = self.sensor.sample();
            }
            Err(msg) => {
                self.settings_notice = Some(msg);
                self.settings_notice_ok = false;
            }
        }
    }

    unsafe fn reset_model_defaults(&mut self) {
        let mut next = self.settings;
        next.electricity_price = None;
        next.model_laptop = None;
        next.model_base_w = None;
        next.model_cpu_load_w = None;
        next.model_gpu_load_w = None;
        self.update_settings(next, Some("已恢复默认估算参数并清除电价设置。"));
        self.sync_edits_from_settings();
        self.snap = self.sensor.sample();
    }

    unsafe fn open_data_dir(&mut self, hwnd: HWND) {
        let opened = EnergyState::data_dir().and_then(|path| {
            std::fs::create_dir_all(&path)?;
            let result = ShellExecuteW(
                hwnd,
                wide("open").as_ptr(),
                wide(&path.to_string_lossy()).as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
            if result <= 32 {
                Err(std::io::Error::other("资源管理器未能打开该目录"))
            } else {
                Ok(())
            }
        });
        self.settings_notice = opened.err().map(|e| format!("打开数据目录失败：{e}"));
        self.settings_notice_ok = false;
    }

    fn first(&self) -> NaiveDate {
        self.end - Days::new((self.range - 1) as u64)
    }
    fn day(&self) -> Day {
        self.days.get(&self.today).copied().unwrap_or_default()
    }

    fn refresh(&mut self) {
        let recent = self.energy.trend(Utc::now().timestamp());
        let days = self.energy.days(self.first(), self.end);
        let today = if self.end != self.today {
            self.energy.days(self.today, self.today)
        } else {
            Ok(BTreeMap::new())
        };
        let span = self.detail_view.1.saturating_sub(self.detail_view.0);
        let detailed = span <= DETAIL_MINUTE_LIMIT;
        let detail = self.history_day.map_or(Ok(Vec::new()), |day| {
            self.energy
                .day_detail_series(day, self.detail_view.0, self.detail_view.1, detailed)
        });
        self.detail_step = if detailed { DETAIL_STEP } else { 60 };
        self.query_error = match (recent, days, today, detail) {
            (Ok(trend), Ok(mut days), Ok(today), Ok(detail)) => {
                days.extend(today);
                self.days = days;
                self.trend = trend;
                self.detail_data = detail;
                None
            }
            (Err(e), _, _, _) | (_, Err(e), _, _) | (_, _, Err(e), _) | (_, _, _, Err(e)) => {
                Some(e.to_string())
            }
        };
    }

    fn refresh_on_tick(&mut self) {
        match self.view {
            View::Live => {
                let recent = self.energy.trend(Utc::now().timestamp());
                let today = self.energy.days(self.today, self.today);
                self.query_error = match (recent, today) {
                    (Ok(trend), Ok(today)) => {
                        self.trend = trend;
                        if let Some(d) = today.get(&self.today).copied() {
                            self.days.insert(self.today, d);
                        }
                        None
                    }
                    (Err(e), _) | (_, Err(e)) => Some(e.to_string()),
                };
            }
            View::History => {
                if let Some(day) = self.history_day {
                    if day == self.today {
                        self.refresh();
                    } else if let Ok(today) = self.energy.days(self.today, self.today) {
                        if let Some(d) = today.get(&self.today).copied() {
                            self.days.insert(self.today, d);
                        }
                    }
                } else if self.end == self.today {
                    let days = self.energy.days(self.first(), self.end);
                    self.query_error = match days {
                        Ok(days) => {
                            self.days = days;
                            None
                        }
                        Err(e) => Some(e.to_string()),
                    };
                } else if let Ok(today) = self.energy.days(self.today, self.today) {
                    if let Some(d) = today.get(&self.today).copied() {
                        self.days.insert(self.today, d);
                    }
                }
            }
            View::Settings => {
                if let Ok(today) = self.energy.days(self.today, self.today) {
                    if let Some(d) = today.get(&self.today).copied() {
                        self.days.insert(self.today, d);
                    }
                }
            }
        }
    }

    fn open_day(&mut self, day: NaiveDate) {
        self.history_day = Some(day);
        self.detail_view = (0, 1440);
        self.detail_selection = None;
        self.detail_drag_from = None;
        self.detail_dragging = false;
        self.detail_hover = None;
        self.refresh();
    }

    fn close_day(&mut self) {
        self.history_day = None;
        self.detail_data.clear();
        self.detail_view = (0, 1440);
        self.detail_selection = None;
        self.detail_drag_from = None;
        self.detail_dragging = false;
        self.detail_hover = None;
    }

    fn zoom_selection(&mut self) {
        let Some((from, to)) = self.detail_selection else {
            return;
        };
        let (start, end) = normalized_selection(from, to);
        let span = self.detail_view.1.saturating_sub(self.detail_view.0);
        if end - start >= MIN_ZOOM_MINUTES && end - start < span {
            self.detail_view = (start, end);
            self.detail_selection = None;
            self.detail_drag_from = None;
            self.detail_dragging = false;
            self.detail_hover = None;
            self.refresh();
        }
    }

    fn reset_view(&mut self) {
        self.detail_view = (0, 1440);
        self.detail_selection = None;
        self.detail_drag_from = None;
        self.detail_dragging = false;
        self.detail_hover = None;
        self.refresh();
    }

    fn tick(&mut self, visible: bool) {
        let current = (Instant::now(), Utc::now());
        let local = current.1.with_timezone(&Local).date_naive();
        if self.today != local && self.end == self.today {
            self.end = local;
        }
        self.today = local;
        if !self.paused {
            let max_gpu_temp = self.snap.gpus.iter().filter_map(|g| g.temp_c).reduce(f64::max);
            self.energy.record_full(
                self.last.1,
                current.1,
                (current.0 - self.last.0).as_secs_f64(),
                self.snap.total_w,
                self.snap.gpu_w,
                self.snap.battery_power,
                self.snap.cpu_pct,
                max_gpu_temp,
            );
            self.snap = self.sensor.sample();
            self.ticks += 1;
            if self.ticks % 10 == 0 {
                self.energy.save();
                self.db_size_bytes = EnergyState::db_file_size();
            }
        }
        self.last = current;
        if visible {
            self.refresh_on_tick();
        }
    }
}

struct Surface {
    dc: isize,
    dpi: i32,
    sm: isize,
    md: isize,
    title: isize,
    value: isize,
    unit: isize,
    pal: Palette,
}

impl Surface {
    fn px(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }
    fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    unsafe fn fill_rect(&self, x: i32, y: i32, w: i32, h: i32, color: COLORREF) {
        let r = self.rect(x, y, w, h);
        let brush = CreateSolidBrush(color);
        FillRect(self.dc, &r, brush);
        DeleteObject(brush);
    }
    unsafe fn panel(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        bg: COLORREF,
        border: COLORREF,
        radius: i32,
    ) {
        let r = self.rect(x, y, w, h);
        let brush = CreateSolidBrush(bg);
        let pen = CreatePen(PS_SOLID as i32, 1, border);
        let old_brush = SelectObject(self.dc, brush);
        let old_pen = SelectObject(self.dc, pen);
        RoundRect(
            self.dc,
            r.left,
            r.top,
            r.right,
            r.bottom,
            self.px(radius),
            self.px(radius),
        );
        SelectObject(self.dc, old_brush);
        SelectObject(self.dc, old_pen);
        DeleteObject(brush);
        DeleteObject(pen);
    }
    unsafe fn card(&self, x: i32, y: i32, w: i32, h: i32, bg: COLORREF) {
        self.panel(x, y, w, h, bg, self.pal.border, 16);
    }
    unsafe fn text(
        &self,
        r: (i32, i32, i32, i32),
        text: &str,
        font: isize,
        color: COLORREF,
        align: u32,
    ) {
        let mut r = self.rect(r.0, r.1, r.2, r.3);
        let old = SelectObject(self.dc, font);
        SetTextColor(self.dc, color);
        let mut content = wide(text);
        DrawTextW(
            self.dc,
            content.as_mut_ptr(),
            -1,
            &mut r,
            align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(self.dc, old);
    }
    unsafe fn measure_width(&self, text: &str, font: isize) -> i32 {
        let old = SelectObject(self.dc, font);
        let mut r: RECT = zeroed();
        let mut content = wide(text);
        DrawTextW(
            self.dc,
            content.as_mut_ptr(),
            -1,
            &mut r,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(self.dc, old);
        (r.right - r.left) * 96 / self.dpi
    }
    unsafe fn line(&self, x: i32, y: i32, xx: i32, yy: i32, color: COLORREF) {
        let pen = CreatePen(PS_SOLID as i32, 1, color);
        let old = SelectObject(self.dc, pen);
        MoveToEx(self.dc, self.px(x), self.px(y), null_mut());
        LineTo(self.dc, self.px(xx), self.px(yy));
        SelectObject(self.dc, old);
        DeleteObject(pen);
    }
    unsafe fn progress_bar(&self, x: i32, y: i32, w: i32, h: i32, frac: f64, color: COLORREF) {
        self.panel(x, y, w, h, self.pal.bar_track, self.pal.bar_track, h);
        let fill_w = ((w as f64 * frac.clamp(0.0, 1.0)).round() as i32).max(0);
        if fill_w > 0 {
            self.panel(x, y, fill_w.max(h.min(w)), h, color, color, h);
        }
    }
}

fn scale(n: i32, dpi: i32) -> i32 {
    (n * dpi + 48) / 96
}
unsafe fn font(height: i32, dpi: i32, weight: u32) -> isize {
    CreateFontW(
        -scale(height, dpi),
        0,
        0,
        0,
        weight as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32,
        wide("Microsoft YaHei UI").as_ptr(),
    )
}

unsafe fn paint(hwnd: HWND, app: &mut App) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dest = BeginPaint(hwnd, &mut ps);
    let mut client = zeroed();
    GetClientRect(hwnd, &mut client);
    let width = client.right.max(1);
    let height = client.bottom.max(1);
    let dc = CreateCompatibleDC(dest);
    let bmp = CreateCompatibleBitmap(dest, width, height);
    if dc == 0 || bmp == 0 {
        if dc != 0 {
            DeleteDC(dc);
        }
        if bmp != 0 {
            DeleteObject(bmp);
        }
        EndPaint(hwnd, &ps);
        return;
    }
    let old = SelectObject(dc, bmp);
    let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
    app.fonts.ensure(dpi);
    let s = Surface {
        dc,
        dpi,
        sm: app.fonts.sm,
        md: app.fonts.md,
        title: app.fonts.title,
        value: app.fonts.value,
        unit: app.fonts.unit,
        pal: app.pal,
    };
    let p = s.pal;
    let l = app.lang();
    let (w, h) = (width * 96 / dpi, height * 96 / dpi);
    SetBkMode(dc, TRANSPARENT as i32);
    let bg = CreateSolidBrush(p.back);
    FillRect(dc, &client, bg);
    DeleteObject(bg);

    // Compact unified top header bar
    let title_text = tr(l, "功率监控", "PowerMon");
    let title_w = match l {
        Lang::Zh => 118,
        Lang::En => 136,
    };
    s.text((24, 14, title_w, 34), title_text, s.title, p.ink, DT_LEFT);
    let (status_text, status_color, status_bg) = if app.paused {
        (
            tr(l, "⏸ 采集已暂停", "⏸ Paused"),
            p.warn,
            p.warn_bg,
        )
    } else if app.snap.battery_power {
        (
            tr(l, "● 电池实测", "● Battery"),
            p.ok_green,
            p.ok_bg,
        )
    } else {
        match app.snap.on_battery {
            Some(true) => (tr(l, "● 电池估算", "● Batt est."), p.warn, p.warn_bg),
            Some(false) if app.snap.model_inputs.laptop => (
                tr(l, "● 交流估算 · 笔记本", "● AC · Laptop est."),
                p.blue,
                p.tint,
            ),
            Some(false) => (
                tr(l, "● 交流估算 · 台式机", "● AC · Desktop est."),
                p.blue,
                p.tint,
            ),
            None => (tr(l, "● 模型估算", "● Model est."), p.blue, p.tint),
        }
    };
    let badge_w = (s.measure_width(status_text, s.sm) + 20).clamp(96, 176);
    let badge_x = w - 24 - badge_w;
    s.panel(badge_x, 18, badge_w, 26, status_bg, status_bg, 13);
    s.text(
        (badge_x, 18, badge_w, 26),
        status_text,
        s.sm,
        status_color,
        DT_CENTER,
    );

    match app.view {
        View::Live => live(&s, app, w, h),
        View::History => history(&s, app, w, h),
        View::Settings => settings_page(&s, app, w, h),
    }
    let error = app.energy.error.as_ref().or(app.query_error.as_ref());
    let footer = error.map_or_else(
        || {
            tr(
                l,
                "本地 SQLite · 仅统计程序运行期间 · 非插座电量",
                "Local SQLite · Running time only · Not wall-outlet metering",
            )
            .to_string()
        },
        |e| format!("{} {e}", tr(l, "SQLite 读写异常 ·", "SQLite error ·")),
    );
    s.text(
        (24, h - 28, w - 48, 18),
        &footer,
        s.sm,
        if error.is_some() { p.warn } else { p.muted },
        DT_LEFT,
    );
    BitBlt(dest, 0, 0, width, height, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

unsafe fn live(s: &Surface, a: &App, w: i32, h: i32) {
    let p = s.pal;
    let l = a.lang();
    let x = 24;
    let content = w - 48;
    let card = (content - 24) / 3;
    let day = a.day();
    let price = a.settings.effective_price();
    let total_kwh = day.kwh + day.legacy_kwh;
    let has_today = day.seconds > 0.0 || day.legacy_kwh > 0.0;
    let source = if a.snap.battery_power {
        tr(l, "电池放电实测", "Battery discharge rate")
    } else {
        match a.snap.on_battery {
            Some(true) => tr(l, "电池读数不可用 · 模型估算", "Battery N/A · estimated"),
            Some(false) if a.snap.model_inputs.laptop => {
                tr(l, "交流供电 · 笔记本估算", "AC power · laptop est.")
            }
            Some(false) => tr(l, "交流供电 · 台式机估算", "AC power · desktop est."),
            None => tr(l, "模型估算 · 非墙插实测", "Estimated · not wall meter"),
        }
    };
    let energy_note = if let Some(cost) = has_today.then(|| fmt_cost(total_kwh, price)).flatten() {
        match l {
            Lang::Zh => format!("≈ {cost} · 含估算，详见历史"),
            Lang::En => format!("≈ {cost} · incl. estimates"),
        }
    } else {
        tr(l, "度 · 含估算，详见历史", "Incl. estimates · see history").to_string()
    };

    // Card 0: Power
    s.card(x, 66, card, 104, p.tint);
    s.text(
        (x + 14, 74, card - 28, 22),
        tr(l, "当前整机功率", "System Power"),
        s.md,
        p.muted,
        DT_LEFT,
    );
    let pw = format!("{:.1}", a.snap.total_w);
    let pw_w = s.measure_width(&pw, s.value);
    s.text((x + 14, 96, pw_w + 6, 40), &pw, s.value, p.blue, DT_LEFT);
    s.text((x + 18 + pw_w, 108, 36, 24), "W", s.unit, p.blue, DT_LEFT);
    s.text((x + 14, 140, card - 28, 20), source, s.sm, p.muted, DT_LEFT);

    // Card 1: Today energy (consistent inline kWh unit)
    let c1 = x + card + 12;
    s.card(c1, 66, card, 104, p.card);
    s.text(
        (c1 + 14, 74, card - 28, 22),
        tr(l, "今日记录用电", "Today Energy"),
        s.md,
        p.muted,
        DT_LEFT,
    );
    if has_today {
        let ev = format!("{total_kwh:.4}");
        let ev_w = s.measure_width(&ev, s.value);
        s.text((c1 + 14, 96, ev_w + 6, 40), &ev, s.value, p.ink, DT_LEFT);
        s.text((c1 + 18 + ev_w, 108, 48, 24), "kWh", s.unit, p.muted, DT_LEFT);
    } else {
        s.text((c1 + 14, 96, card - 28, 40), "—", s.value, p.ink, DT_LEFT);
    }
    s.text((c1 + 14, 140, card - 28, 20), &energy_note, s.sm, p.muted, DT_LEFT);

    // Card 2: CPU usage + subtle bar
    let c2 = x + 2 * (card + 12);
    s.card(c2, 66, card, 104, p.card);
    s.text(
        (c2 + 14, 74, card - 28, 22),
        tr(l, "CPU 使用率", "CPU Usage"),
        s.md,
        p.muted,
        DT_LEFT,
    );
    if let Some(cpu) = a.snap.cpu_pct {
        let cv = format!("{cpu:.1}");
        let cv_w = s.measure_width(&cv, s.value);
        s.text((c2 + 14, 96, cv_w + 6, 40), &cv, s.value, p.ink, DT_LEFT);
        s.text((c2 + 18 + cv_w, 108, 28, 24), "%", s.unit, p.muted, DT_LEFT);
        let bar_color = if cpu >= 85.0 {
            p.danger
        } else if cpu >= 65.0 {
            p.warn
        } else {
            p.blue_line
        };
        s.progress_bar(c2 + 14, 159, card - 28, 4, cpu / 100.0, bar_color);
    } else {
        s.text((c2 + 14, 96, card - 28, 40), "—", s.value, p.ink, DT_LEFT);
    }
    s.text(
        (c2 + 14, 138, card - 28, 20),
        tr(l, "Windows 系统计时", "Windows system times"),
        s.sm,
        p.muted,
        DT_LEFT,
    );

    // GPU card
    let top = 182;
    let gpu_h = live_gpu_height(a.snap.gpus.len());
    s.card(x, top, content, gpu_h, p.card);
    s.text(
        (x + 14, top + 8, 150, 24),
        tr(l, "图形适配器", "Graphics Adapters"),
        s.md,
        p.ink,
        DT_LEFT,
    );
    if a.snap.gpus.is_empty() {
        s.text(
            (x + 14, top + 34, content - 28, 24),
            tr(l, "未检测到硬件图形适配器", "No hardware graphics adapter detected"),
            s.sm,
            p.muted,
            DT_LEFT,
        );
    } else {
        let info = match l {
            Lang::Zh => format!("共 {} 块 · — 表示未提供读数", a.snap.gpus.len()),
            Lang::En => format!("{} detected · — unavailable", a.snap.gpus.len()),
        };
        s.text(
            (
                x + 166,
                top + 8,
                content - 180 - if a.snap.gpus.len() > 2 { 132 } else { 0 },
                24,
            ),
            &info,
            s.sm,
            p.muted,
            DT_LEFT,
        );
        let name_w = content - 265;
        let headers = match l {
            Lang::Zh => ["负载", "功率", "温度"],
            Lang::En => ["Load", "Power", "Temp"],
        };
        for (i, label) in headers.iter().enumerate() {
            s.text(
                (x + name_w + 18 + i as i32 * 78, top + 32, 74, 20),
                label,
                s.sm,
                p.muted,
                DT_RIGHT,
            );
        }
        let page = a.page.min((a.snap.gpus.len() - 1) / 2);
        for (i, gpu) in a.snap.gpus.iter().skip(page * 2).take(2).enumerate() {
            let yy = top + 53 + i as i32 * 28;
            s.line(x + 14, yy, x + content - 14, yy, p.border);
            s.text((x + 14, yy + 1, name_w, 26), &gpu.name, s.md, p.ink, DT_LEFT);
            for (j, (m, u)) in [(gpu.usage_pct, "%"), (gpu.power_w, "W"), (gpu.temp_c, "°C")]
                .into_iter()
                .enumerate()
            {
                let color = if j == 2 {
                    match m {
                        Some(t) if t >= 85.0 => p.danger,
                        Some(t) if t >= 75.0 => p.warn,
                        _ => p.ink,
                    }
                } else if m.is_none() {
                    p.muted
                } else {
                    p.ink
                };
                s.text(
                    (x + name_w + 18 + j as i32 * 78, yy + 1, 74, 26),
                    &fmt_metric(m, u),
                    s.sm,
                    color,
                    DT_RIGHT,
                );
            }
        }
    }

    // Live 10-minute trend chart
    let y = top + gpu_h + 12;
    s.card(x, y, content, h - y - 36, p.card);
    s.text(
        (x + 14, y + 8, 220, 24),
        tr(l, "近 10 分钟功率趋势", "Last 10 Minutes Trend"),
        s.md,
        p.ink,
        DT_LEFT,
    );
    s.text(
        (x + 14, y + 31, 280, 18),
        tr(l, "每 10 秒平均功率 · 悬停查看读数", "10s average · Hover to inspect"),
        s.sm,
        p.muted,
        DT_LEFT,
    );
    let has_gpu = a.trend.iter().any(|pt| pt.2.is_some());
    if has_gpu {
        s.text(
            (x + content - 228, y + 10, 92, 22),
            tr(l, "●  整机功率", "●  System"),
            s.sm,
            p.blue,
            DT_LEFT,
        );
        s.text(
            (x + content - 128, y + 10, 114, 22),
            tr(l, "●  显卡功率合计", "●  GPU Total"),
            s.sm,
            p.teal,
            DT_LEFT,
        );
    } else {
        s.text(
            (x + content - 108, y + 10, 94, 22),
            tr(l, "●  整机功率", "●  System"),
            s.sm,
            p.blue,
            DT_RIGHT,
        );
    }
    let chart = live_chart(w, h, a.snap.gpus.len());
    if chart.3 < 26 {
        return;
    }
    let raw_max = a
        .trend
        .iter()
        .flat_map(|(_, t, g)| t.iter().chain(g))
        .copied()
        .fold(10.0, f64::max);
    let max = nice_axis_max(raw_max);
    let baseline = chart.1 + chart.3;
    for i in 0..=4 {
        let yy = chart.1 + chart.3 * i / 4;
        if i == 4 {
            s.line(chart.0, yy, chart.0 + chart.2, yy, p.border);
        } else {
            draw_dashed_hline(s, chart.0, chart.0 + chart.2, yy, p.grid, 190);
        }
        s.text(
            (x + 4, yy - 9, 44, 18),
            &format!("{:.0} W", max * (4 - i) as f64 / 4.0),
            s.sm,
            p.muted,
            DT_RIGHT,
        );
    }
    let has_data = a.trend.iter().any(|pt| pt.1.is_some());
    let count = a.trend.len().max(1) as f32;
    let x_for = |index: usize| {
        s.px(chart.0) as f32
            + (2 * index as i32 + 1) as f32 * (s.px(chart.0 + chart.2) - s.px(chart.0)) as f32
                / (2.0 * count)
    };
    let values: Vec<_> = a
        .trend
        .iter()
        .enumerate()
        .map(|(index, (_, total, gpu))| (x_for(index), *total, *gpu))
        .collect();
    plot_xy_series(s, chart, &values, max, true);
    if !has_data {
        s.text(
            chart,
            tr(l, "等待首批采样", "Waiting for first samples"),
            s.sm,
            p.muted,
            DT_CENTER,
        );
    }
    let x_labels = match l {
        Lang::Zh => ["10 分钟前", "8 分钟前", "6 分钟前", "4 分钟前", "2 分钟前", "现在"],
        Lang::En => ["10m ago", "8m ago", "6m ago", "4m ago", "2m ago", "Now"],
    };
    for (i, label) in x_labels.into_iter().enumerate() {
        let tick_x = chart.0 + i as i32 * chart.2 / 5;
        let align = if i == 0 {
            DT_LEFT
        } else if i == 5 {
            DT_RIGHT
        } else {
            DT_CENTER
        };
        let left = if i == 0 {
            tick_x
        } else if i == 5 {
            tick_x - 80
        } else {
            tick_x - 40
        };
        s.text((left, baseline + 6, 80, 18), label, s.sm, p.muted, align);
    }

    if let Some(index) = a.live_hover {
        if let Some(&(slot_ts, total, gpu)) = a.trend.get(index) {
            let hx = chart.0 + ((2 * index as i32 + 1) * chart.2) / (2 * a.trend.len().max(1) as i32);
            s.line(hx, chart.1, hx, baseline, p.guide);
            let mut anchor_y = chart.1 + chart.3 / 2;
            if let Some(val) = total {
                let yy = baseline - (chart.3 as f64 * (val / max).clamp(0.0, 1.0)).round() as i32;
                draw_hover_marker(s, hx, yy, p.blue);
                anchor_y = yy;
            }
            if let Some(val) = gpu {
                let yy = baseline - (chart.3 as f64 * (val / max).clamp(0.0, 1.0)).round() as i32;
                draw_hover_marker(s, hx, yy, p.teal);
            }
            let header = DateTime::from_timestamp(slot_ts, 0)
                .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S").to_string())
                .unwrap_or_else(|| "—".to_string());
            let mut rows = Vec::new();
            if let Some(val) = total {
                rows.push((
                    p.blue,
                    format!("●  {}  {val:.1} W", tr(l, "整机", "System")),
                ));
            }
            if let Some(val) = gpu {
                rows.push((
                    p.teal,
                    format!("●  {}  {val:.1} W", tr(l, "显卡", "GPU")),
                ));
            }
            if rows.is_empty() {
                rows.push((p.muted, tr(l, "该时刻无采样", "No sample").to_string()));
            }
            draw_tooltip(s, chart, hx, anchor_y, &header, &rows);
        }
    }
}

unsafe fn history(s: &Surface, a: &App, w: i32, h: i32) {
    if a.history_day.is_some() {
        history_detail(s, a, w, h);
    } else {
        history_list(s, a, w, h);
    }
}

unsafe fn history_list(s: &Surface, a: &App, w: i32, h: i32) {
    let p = s.pal;
    let l = a.lang();
    let x = 24;
    let cw = w - 48;
    let first = a.first();
    let price = a.settings.effective_price();
    let rows = a.days.range(first..=a.end);
    let sum = rows.clone().map(|(_, d)| d.kwh + d.legacy_kwh).sum::<f64>();
    let recorded = rows.clone().count();
    let has_battery = rows.clone().any(|(_, d)| d.battery_kwh > 0.0);
    let period = format!(
        "{} — {}",
        first.format("%Y.%m.%d"),
        a.end.format("%Y.%m.%d")
    );

    // Top summary card
    s.card(x, 66, cw, 76, p.tint);
    s.text((x + 16, 73, cw - 32, 20), &period, s.md, p.muted, DT_LEFT);
    let total = if recorded != 0 {
        format!("{sum:.4}")
    } else {
        "—".to_string()
    };
    let tv_w = s.measure_width(&total, s.value);
    s.text((x + 16, 95, tv_w + 6, 38), &total, s.value, p.blue, DT_LEFT);
    if recorded != 0 {
        s.text((x + 20 + tv_w, 106, 48, 22), "kWh", s.unit, p.blue, DT_LEFT);
    }
    let right_note = if let Some(cost) = (recorded != 0).then(|| fmt_cost(sum, price)).flatten() {
        match l {
            Lang::Zh => format!("区间累计 · 有记录 {recorded} / {} 天 · 估算电费 {cost}", a.range),
            Lang::En => format!("{recorded} / {} days recorded · Est. cost {cost}", a.range),
        }
    } else {
        match l {
            Lang::Zh => format!("区间累计 · 有记录 {recorded} / {} 天", a.range),
            Lang::En => format!("Period total · {recorded} / {} days recorded", a.range),
        }
    };
    s.text(
        (x + 240, 106, cw - 256, 24),
        &right_note,
        s.sm,
        p.muted,
        DT_RIGHT,
    );

    // Daily kWh stacked bar chart card
    s.card(x, 192, cw, 136, p.card);
    s.text(
        (x + 14, 199, 180, 20),
        tr(l, "每日用电分布", "Daily Energy"),
        s.md,
        p.ink,
        DT_LEFT,
    );
    if has_battery {
        s.text(
            (x + cw - 196, 200, 82, 18),
            tr(l, "●  电池实测", "●  Battery"),
            s.sm,
            p.teal,
            DT_RIGHT,
        );
        s.text(
            (x + cw - 108, 200, 94, 18),
            tr(l, "●  估算/其他", "●  Est./Other"),
            s.sm,
            p.blue_line,
            DT_RIGHT,
        );
    } else {
        s.text(
            (x + cw - 120, 200, 106, 18),
            tr(l, "●  每日用电量", "●  Daily kWh"),
            s.sm,
            p.blue_line,
            DT_RIGHT,
        );
    }
    let bar_rect = history_bar_chart(w);
    let count = a.range.max(1) as usize;
    let raw_max = (0..count)
        .map(|i| {
            let day = first + Days::new(i as u64);
            a.days.get(&day).map_or(0.0, |d| d.kwh + d.legacy_kwh)
        })
        .fold(0.0_f64, f64::max);
    let bar_max = nice_bar_max(raw_max);
    let bar_base = bar_rect.1 + bar_rect.3;
    for i in 0..=2 {
        let yy = bar_rect.1 + bar_rect.3 * i / 2;
        if i == 2 {
            s.line(bar_rect.0, yy, bar_rect.0 + bar_rect.2, yy, p.border);
        } else {
            draw_dashed_hline(s, bar_rect.0, bar_rect.0 + bar_rect.2, yy, p.grid, 190);
        }
        let lbl = bar_max * (2 - i) as f64 / 2.0;
        let lbl_text = if bar_max < 0.2 {
            format!("{lbl:.2}")
        } else if bar_max < 2.0 {
            format!("{lbl:.1}")
        } else {
            format!("{lbl:.0}")
        };
        s.text((x + 6, yy - 8, 40, 16), &lbl_text, s.sm, p.muted, DT_RIGHT);
    }
    if recorded == 0 {
        s.text(
            bar_rect,
            tr(l, "此日期区间暂无用电记录", "No records in this date range"),
            s.sm,
            p.muted,
            DT_CENTER,
        );
    } else {
        let slot_w = bar_rect.2 as f64 / count as f64;
        let gap = if count <= 7 { 16.0 } else { 4.0 };
        let bw = (slot_w - gap).clamp(4.0, 44.0) as i32;
        let label_step = if count <= 7 { 1 } else { 5 };
        for i in 0..count {
            let day = first + Days::new(i as u64);
            let cx = bar_rect.0 + ((i as f64 + 0.5) * slot_w).round() as i32;
            let bx = cx - bw / 2;
            let hovered = a.history_bar_hover == Some(i);
            if hovered {
                s.fill_rect(
                    cx - (slot_w as i32 / 2).max(bw / 2 + 2),
                    bar_rect.1,
                    (slot_w as i32).max(bw + 4),
                    bar_rect.3,
                    p.row_hover,
                );
            }
            if let Some(d) = a.days.get(&day) {
                let total_d = d.kwh + d.legacy_kwh;
                let total_h =
                    ((bar_rect.3 as f64 * (total_d / bar_max).clamp(0.0, 1.0)).round() as i32)
                        .max(if total_d > 0.0 { 2 } else { 0 });
                let batt_kwh = d.battery_kwh.min(total_d);
                let batt_h = if total_d > 0.0 && batt_kwh > 0.0 {
                    ((bar_rect.3 as f64 * (batt_kwh / bar_max).clamp(0.0, 1.0)).round() as i32)
                        .min(total_h)
                        .max(2)
                } else {
                    0
                };
                let est_h = total_h.saturating_sub(batt_h);
                let r = if bw >= 10 { 4 } else { 2 };
                if est_h > 0 {
                    let est_color = if hovered { p.blue } else { p.blue_line };
                    s.panel(bx, bar_base - total_h, bw, total_h, est_color, est_color, r);
                }
                if batt_h > 0 {
                    let batt_color = p.teal;
                    s.panel(
                        bx,
                        bar_base - batt_h,
                        bw,
                        batt_h,
                        batt_color,
                        batt_color,
                        r.min(batt_h),
                    );
                }
            }
            if i % label_step == 0 || i == count - 1 {
                let lbl = day.format("%m-%d").to_string();
                s.text((cx - 24, bar_base + 4, 48, 16), &lbl, s.sm, p.muted, DT_CENTER);
            }
        }
        if let Some(i) = a.history_bar_hover {
            if i < count {
                let day = first + Days::new(i as u64);
                let cx = bar_rect.0 + ((i as f64 + 0.5) * slot_w).round() as i32;
                let header = day.format("%Y.%m.%d").to_string();
                let mut tip_rows = Vec::new();
                if let Some(d) = a.days.get(&day) {
                    let t = d.kwh + d.legacy_kwh;
                    tip_rows.push((
                        p.blue,
                        format!("●  {}  {t:.4} kWh", tr(l, "合计", "Total")),
                    ));
                    if let Some(cost) = fmt_cost(t, price) {
                        tip_rows.push((p.muted, format!("    {}  ≈ {cost}", tr(l, "电费", "Cost"))));
                    }
                    if d.battery_kwh > 0.0 {
                        tip_rows.push((
                            p.teal,
                            format!("●  {}  {:.4} kWh", tr(l, "电池", "Battery"), d.battery_kwh),
                        ));
                    }
                    if d.seconds > 0.0 {
                        tip_rows.push((
                            p.muted,
                            format!("    {}  {:.1} W", tr(l, "峰值", "Peak"), d.peak_w),
                        ));
                    }
                } else {
                    tip_rows.push((p.muted, tr(l, "当天无记录", "No record").to_string()));
                }
                draw_tooltip(s, bar_rect, cx, bar_base - 20, &header, &tip_rows);
            }
        }
    }

    // History table card
    let (table_top, body_top, visible) = history_table_layout(h);
    s.card(x, table_top, cw, h - table_top - 36, p.card);
    if recorded == 0 {
        s.text(
            (x + 12, table_top, cw - 24, h - table_top - 36),
            tr(l, "此日期区间暂无用电记录", "No records in this date range"),
            s.md,
            p.muted,
            DT_CENTER,
        );
        return;
    }
    let pages = (a.range as usize).div_ceil(visible);
    let page = a.page.min(pages - 1);
    let show_cost = price.is_some();
    let cols: Vec<(i32, i32, &str, u32)> = if show_cost {
        vec![
            (x + 14, cw * 17 / 100, tr(l, "日期", "Date"), DT_LEFT),
            (x + 14 + cw * 17 / 100, cw * 15 / 100, tr(l, "合计 kWh", "Total kWh"), DT_RIGHT),
            (x + 14 + cw * 32 / 100, cw * 15 / 100, tr(l, "电池实测 kWh", "Battery kWh"), DT_RIGHT),
            (x + 14 + cw * 47 / 100, cw * 12 / 100, tr(l, "峰值 W", "Peak W"), DT_RIGHT),
            (x + 14 + cw * 59 / 100, cw * 16 / 100, tr(l, "记录时长", "Recorded"), DT_RIGHT),
            (x + 14 + cw * 75 / 100, cw * 13 / 100, tr(l, "估算电费", "Est. Cost"), DT_RIGHT),
        ]
    } else {
        vec![
            (x + 14, cw * 22 / 100, tr(l, "日期", "Date"), DT_LEFT),
            (x + 14 + cw * 22 / 100, cw * 17 / 100, tr(l, "合计 kWh", "Total kWh"), DT_RIGHT),
            (x + 14 + cw * 39 / 100, cw * 17 / 100, tr(l, "电池实测 kWh", "Battery kWh"), DT_RIGHT),
            (x + 14 + cw * 56 / 100, cw * 14 / 100, tr(l, "峰值 W", "Peak W"), DT_RIGHT),
            (x + 14 + cw * 70 / 100, cw * 18 / 100, tr(l, "记录时长", "Recorded"), DT_RIGHT),
        ]
    };
    for &(cx, col_w, label, align) in &cols {
        s.text((cx, table_top + 6, col_w, 22), label, s.sm, p.muted, align);
    }
    let row_h = 28;
    for i in 0..visible.min(a.range as usize - page * visible) {
        let at = a.end - Days::new((page * visible + i) as u64);
        let d = a.days.get(&at);
        let yy = body_top + i as i32 * row_h;
        if d.is_some() && a.history_row_hover == Some(i) {
            s.fill_rect(x + 6, yy + 1, cw - 12, row_h - 1, p.row_hover);
        }
        s.line(x + 12, yy, x + cw - 12, yy, p.border);
        let secs = d.map_or(0, |d| d.seconds.round() as u64);
        let mut items = vec![
            format!(
                "{}{}",
                at.format("%m-%d"),
                if d.is_some_and(|d| d.legacy_kwh > 0.0) {
                    tr(l, " · 旧版", " · Legacy")
                } else {
                    ""
                }
            ),
            d.map_or_else(|| "—".into(), |d| format!("{:.4}", d.kwh + d.legacy_kwh)),
            d.filter(|d| d.seconds > 0.0)
                .map_or_else(|| "—".into(), |d| format!("{:.4}", d.battery_kwh)),
            d.filter(|d| d.seconds > 0.0)
                .map_or_else(|| "—".into(), |d| format!("{:.1}", d.peak_w)),
            d.filter(|d| d.seconds > 0.0)
                .map_or_else(|| "—".into(), |_| format_duration(secs)),
        ];
        if show_cost {
            items.push(
                d.and_then(|d| fmt_cost(d.kwh + d.legacy_kwh, price))
                    .unwrap_or_else(|| "—".into()),
            );
        }
        for (idx, &(cx, col_w, _, align)) in cols.iter().enumerate() {
            s.text(
                (cx, yy + 1, col_w, row_h - 2),
                &items[idx],
                if idx == 1 { s.md } else { s.sm },
                if d.is_some() { p.ink } else { p.muted },
                align,
            );
        }
        if d.is_some() {
            s.text(
                (x + cw - 60, yy + 1, 48, row_h - 2),
                tr(l, "查看 ›", "View ›"),
                s.sm,
                p.blue,
                DT_RIGHT,
            );
        }
    }
    let footer_txt = match l {
        Lang::Zh => format!(
            "第 {} / {} 页 · 峰值含估算 · 点击柱体或行查看当日详情",
            page + 1,
            pages
        ),
        Lang::En => format!(
            "Page {} / {} · Peaks incl. estimates · Click bar or row for details",
            page + 1,
            pages
        ),
    };
    s.text(
        (
            x + 14,
            h - 62,
            cw - 28 - if pages > 1 { 132 } else { 0 },
            22,
        ),
        &footer_txt,
        s.sm,
        p.muted,
        DT_LEFT,
    );
}

unsafe fn history_detail(s: &Surface, a: &App, w: i32, h: i32) {
    let p = s.pal;
    let l = a.lang();
    let x = 24;
    let cw = w - 48;
    let day = a.history_day.unwrap();
    let record = a.days.get(&day).copied().unwrap_or_default();
    let price = a.settings.effective_price();
    let total_day = record.kwh + record.legacy_kwh;
    let has_day = record.seconds > 0.0 || record.legacy_kwh > 0.0;
    let view = a.detail_view;
    let view_span = view.1.saturating_sub(view.0).max(1);
    let start_sec = view.0 as f64 * 60.0;
    let span_sec = view_span as f64 * 60.0;

    let stats_range = if let Some((from, to)) = a.detail_selection {
        let low = from.min(to).min(1440) as u32 * 60;
        let high = from.max(to).min(1440) as u32 * 60;
        (high > low).then_some((
            format!(
                "{} {}–{}",
                tr(l, "选区", "Sel"),
                format_clock(low, false),
                format_clock(high, false)
            ),
            low,
            high,
        ))
    } else if view != (0, 1440) {
        Some((
            format!(
                "{} {}–{}",
                tr(l, "窗口", "Win"),
                format_clock(view.0 as u32 * 60, false),
                format_clock(view.1 as u32 * 60, false)
            ),
            view.0 as u32 * 60,
            view.1 as u32 * 60,
        ))
    } else {
        None
    };
    let window_stats = stats_range
        .as_ref()
        .and_then(|(_, s0, s1)| compute_series_stats(&a.detail_data, a.detail_step, *s0, *s1));
    let visible_avg =
        compute_series_stats(&a.detail_data, a.detail_step, view.0 as u32 * 60, view.1 as u32 * 60)
            .map(|st| st.avg_w);

    // Top summary card
    s.card(x, 66, cw, 84, p.tint);
    s.text(
        (x + 16, 73, cw / 2, 20),
        &format!(
            "{} · {}",
            day.format("%Y.%m.%d"),
            tr(l, "历史功率趋势", "Power History")
        ),
        s.md,
        p.muted,
        DT_LEFT,
    );
    let secs = record.seconds.round() as u64;
    let duration = format_duration(secs);
    let day_meta = if record.seconds > 0.0 {
        let base = match l {
            Lang::Zh => format!("全天记录 {duration} · 峰值 {:.1} W", record.peak_w),
            Lang::En => format!("Recorded {duration} · Peak {:.1} W", record.peak_w),
        };
        if let Some(cost) = fmt_cost(total_day, price) {
            match l {
                Lang::Zh => format!("{base} · 估算电费 {cost}"),
                Lang::En => format!("{base} · Est. {cost}"),
            }
        } else {
            base
        }
    } else if record.legacy_kwh > 0.0 {
        tr(l, "旧版记录仅保留日总用电", "Legacy record stores daily total only").to_string()
    } else {
        tr(l, "当天暂无记录", "No records for this day").to_string()
    };
    s.text(
        (x + cw / 2, 73, cw / 2 - 16, 20),
        &day_meta,
        s.sm,
        p.muted,
        DT_RIGHT,
    );

    if has_day {
        let tv = format!("{total_day:.4}");
        let tv_w = s.measure_width(&tv, s.value);
        s.text((x + 16, 97, tv_w + 6, 40), &tv, s.value, p.blue, DT_LEFT);
        s.text((x + 20 + tv_w, 108, 48, 22), "kWh", s.unit, p.blue, DT_LEFT);
    } else {
        s.text((x + 16, 97, 120, 40), "—", s.value, p.blue, DT_LEFT);
    }

    if let (Some((label, _, _)), Some(st)) = (&stats_range, window_stats) {
        let summary = if let Some(gpu_avg) = st.gpu_avg_w {
            match l {
                Lang::Zh => format!(
                    "{label}：均值 {:.1} W · 最低 {:.1} · 峰值 {:.1} · 显卡 {:.1} W · 约 {:.4} kWh",
                    st.avg_w, st.min_w, st.max_w, gpu_avg, st.kwh
                ),
                Lang::En => format!(
                    "{label}: Avg {:.1}W · Min {:.1} · Peak {:.1} · GPU {:.1}W · ~{:.4} kWh",
                    st.avg_w, st.min_w, st.max_w, gpu_avg, st.kwh
                ),
            }
        } else {
            match l {
                Lang::Zh => format!(
                    "{label}：均值 {:.1} W · 最低 {:.1} · 峰值 {:.1} W · 约 {:.4} kWh",
                    st.avg_w, st.min_w, st.max_w, st.kwh
                ),
                Lang::En => format!(
                    "{label}: Avg {:.1}W · Min {:.1} · Peak {:.1}W · ~{:.4} kWh",
                    st.avg_w, st.min_w, st.max_w, st.kwh
                ),
            }
        };
        let pill_w = (s.measure_width(&summary, s.sm) + 18).min(cw - 210).max(160);
        let pill_x = x + cw - 16 - pill_w;
        s.panel(pill_x, 108, pill_w, 26, p.card, p.tip_border, 12);
        s.text(
            (pill_x + 9, 108, pill_w - 18, 26),
            &summary,
            s.sm,
            p.blue,
            DT_CENTER,
        );
    }

    // Action toolbar row (y = 160, h = 30)
    let has_fallback = a.detail_data.iter().any(|pt| pt.is_fallback && pt.total_w.is_some());
    let resolution = if a.detail_step == DETAIL_STEP {
        if has_fallback {
            tr(l, "10 秒明细（含分钟均值回退）", "10s detail (incl. 1m fallback)")
        } else {
            tr(l, "每 10 秒平均功率", "10s average power")
        }
    } else {
        tr(l, "每分钟平均功率", "1m average power")
    };
    let res_text = if let Some((from, to)) = a.detail_selection {
        let low = from.min(to).min(1440) as u32 * 60;
        let high = from.max(to).min(1440) as u32 * 60;
        format!(
            "{resolution} · {} {}–{}",
            tr(l, "已选", "Sel"),
            format_clock(low, false),
            format_clock(high, false)
        )
    } else {
        resolution.to_string()
    };
    s.text(
        (x + 2, 160, (cw - 480).max(140), 30),
        &res_text,
        s.sm,
        if a.detail_selection.is_some() {
            p.blue
        } else if has_fallback {
            p.warn
        } else {
            p.muted
        },
        DT_LEFT,
    );

    // Chart card (y = 200 .. h - 36)
    let has_data = a.detail_data.iter().any(|pt| pt.total_w.is_some());
    let has_gpu = a.detail_data.iter().any(|pt| pt.gpu_w.is_some());
    let has_cpu = a.detail_data.iter().any(|pt| pt.cpu_pct.is_some());
    let has_temp = a.detail_data.iter().any(|pt| pt.gpu_temp_c.is_some());
    let show_cpu = a.detail_show_cpu && has_cpu;
    let show_temp = a.detail_show_temp && has_temp;
    let show_sec_axis = show_cpu || show_temp;
    let raw_max = a
        .detail_data
        .iter()
        .flat_map(|pt| pt.total_w.into_iter().chain(pt.gpu_w))
        .fold(10.0, f64::max);
    let max = nice_axis_max(raw_max);

    let y = 200;
    s.card(x, y, cw, h - y - 36, p.card);
    s.text(
        (x + 14, y + 8, 88, 24),
        tr(l, "功率趋势", "Power Trend"),
        s.md,
        p.ink,
        DT_LEFT,
    );
    s.text(
        (x + 104, y + 9, (cw - 390).max(100), 22),
        tr(
            l,
            "拖动选区放大 · 滚轮缩放 · 双击重置 · Esc 返回",
            "Drag to zoom · Wheel zoom · Dbl-click reset · Esc back",
        ),
        s.sm,
        p.muted,
        DT_LEFT,
    );
    let mut lx = x + cw - 16;
    if show_temp {
        lx -= 76;
        s.text((lx, y + 9, 76, 22), "╌  GPU °C", s.sm, p.amber_line, DT_RIGHT);
        lx -= 8;
    }
    if show_cpu {
        lx -= 70;
        s.text((lx, y + 9, 70, 22), "╌  CPU %", s.sm, p.purple, DT_RIGHT);
        lx -= 8;
    }
    if has_gpu {
        lx -= 96;
        s.text(
            (lx, y + 9, 96, 22),
            tr(l, "●  显卡功率", "●  GPU W"),
            s.sm,
            p.teal,
            DT_RIGHT,
        );
        lx -= 8;
    }
    lx -= 88;
    s.text(
        (lx, y + 9, 88, 22),
        tr(l, "●  整机功率", "●  System W"),
        s.sm,
        p.blue,
        DT_RIGHT,
    );

    let chart = detail_chart(w, h);
    if chart.3 < 26 {
        return;
    }
    let baseline = chart.1 + chart.3;
    for i in 0..=4 {
        let yy = chart.1 + chart.3 * i / 4;
        if i == 4 {
            s.line(chart.0, yy, chart.0 + chart.2, yy, p.border);
        } else {
            draw_dashed_hline(s, chart.0, chart.0 + chart.2, yy, p.grid, 190);
        }
        s.text(
            (x + 4, yy - 9, 44, 18),
            &format!("{:.0} W", max * (4 - i) as f64 / 4.0),
            s.sm,
            p.muted,
            DT_RIGHT,
        );
        if show_sec_axis {
            let unit = if show_cpu && !show_temp { "%" } else { "" };
            s.text(
                (chart.0 + chart.2 + 4, yy - 9, 36, 18),
                &format!("{}{unit}", 25 * (4 - i)),
                s.sm,
                if show_cpu { p.purple } else { p.amber_line },
                DT_LEFT,
            );
        }
    }
    if let Some((from, to)) = a.detail_selection {
        let left = minute_to_chart_x(from.min(to), chart, view);
        let right = minute_to_chart_x(from.max(to), chart, view);
        if right > left {
            GdiFlush();
            let mut graphics = null_mut();
            if GdipCreateFromHDC(s.dc, &mut graphics) == 0 {
                let mut brush: *mut GpSolidFill = null_mut();
                if GdipCreateSolidFill(rgb_alpha(p.blue_line, 34), &mut brush) == 0 {
                    GdipFillRectangle(
                        graphics,
                        brush.cast(),
                        s.px(left) as f32,
                        s.px(chart.1) as f32,
                        s.px(right - left) as f32,
                        s.px(chart.3) as f32,
                    );
                    GdipDeleteBrush(brush.cast());
                }
                GdipDeleteGraphics(graphics);
            }
            s.line(left, chart.1, left, baseline, p.blue_line);
            s.line(right, chart.1, right, baseline, p.blue_line);
        }
    }
    let chart_x_px = s.px(chart.0) as f32;
    let chart_w_px = (s.px(chart.0 + chart.2) - s.px(chart.0)) as f32;
    let points: Vec<_> = a
        .detail_data
        .iter()
        .filter_map(|pt| {
            let seconds = pt.offset as f64;
            (seconds >= start_sec && seconds < start_sec + span_sec).then(|| {
                (
                    chart_x_px + ((seconds - start_sec) / span_sec) as f32 * chart_w_px,
                    pt.total_w,
                    pt.gpu_w,
                )
            })
        })
        .collect();
    plot_xy_series(s, chart, &points, max, false);

    // Optional P2 secondary overlays (CPU % and GPU °C)
    if show_cpu {
        let cpu_pts: Vec<_> = a
            .detail_data
            .iter()
            .filter_map(|pt| {
                let seconds = pt.offset as f64;
                (seconds >= start_sec && seconds < start_sec + span_sec).then(|| {
                    (
                        chart_x_px + ((seconds - start_sec) / span_sec) as f32 * chart_w_px,
                        pt.cpu_pct,
                    )
                })
            })
            .collect();
        plot_overlay_line(s, chart, &cpu_pts, 100.0, p.purple, true);
    }
    if show_temp {
        let temp_pts: Vec<_> = a
            .detail_data
            .iter()
            .filter_map(|pt| {
                let seconds = pt.offset as f64;
                (seconds >= start_sec && seconds < start_sec + span_sec).then(|| {
                    (
                        chart_x_px + ((seconds - start_sec) / span_sec) as f32 * chart_w_px,
                        pt.gpu_temp_c,
                    )
                })
            })
            .collect();
        plot_overlay_line(s, chart, &temp_pts, 100.0, p.amber_line, true);
    }

    // Subtle dashed horizontal average reference line
    if let Some(avg_w) = window_stats.map(|st| st.avg_w).or(visible_avg) {
        if avg_w > 0.0 && avg_w <= max {
            let avg_y = baseline - (chart.3 as f64 * avg_w / max).round() as i32;
            draw_dashed_hline(s, chart.0, chart.0 + chart.2, avg_y, p.blue, 140);
            let lbl = match l {
                Lang::Zh => format!("均值 {avg_w:.1} W"),
                Lang::En => format!("Avg {avg_w:.1} W"),
            };
            s.text(
                (chart.0 + chart.2 - 90, (avg_y - 16).max(chart.1), 88, 16),
                &lbl,
                s.sm,
                p.blue,
                DT_RIGHT,
            );
        }
    }

    if !has_data {
        let message = if record.legacy_kwh > 0.0 && view == (0, 1440) {
            tr(
                l,
                "这天只有旧版日总量，暂无细分功率样本",
                "Legacy record stores daily total only",
            )
        } else {
            tr(l, "当前时间范围暂无采样", "No samples in this time range")
        };
        s.text(chart, message, s.sm, p.muted, DT_CENTER);
    }

    let ticks = compute_nice_x_ticks(view.0, view.1);
    let tick_count = ticks.len();
    for (i, &minute) in ticks.iter().enumerate() {
        let tick_x = minute_to_chart_x(minute, chart, view);
        let align = if i == 0 && tick_x - chart.0 < 28 {
            DT_LEFT
        } else if i + 1 == tick_count && chart.0 + chart.2 - tick_x < 28 {
            DT_RIGHT
        } else {
            DT_CENTER
        };
        let left = if align == DT_LEFT {
            tick_x
        } else if align == DT_RIGHT {
            tick_x - 56
        } else {
            tick_x - 28
        };
        let label = format_clock(minute as u32 * 60, false);
        s.text((left, baseline + 6, 56, 18), &label, s.sm, p.muted, align);
    }

    if let Some(index) = a.detail_hover {
        if let Some(pt) = a.detail_data.get(index) {
            let seconds = pt.offset as f64;
            if seconds >= start_sec && seconds < start_sec + span_sec {
                let hx =
                    chart.0 + ((seconds - start_sec) / span_sec * chart.2 as f64).round() as i32;
                s.line(hx, chart.1, hx, baseline, p.guide);
                let mut anchor_y = chart.1 + chart.3 / 2;
                if let Some(val) = pt.total_w {
                    let yy =
                        baseline - (chart.3 as f64 * (val / max).clamp(0.0, 1.0)).round() as i32;
                    draw_hover_marker(s, hx, yy, p.blue);
                    anchor_y = yy;
                }
                if let Some(val) = pt.gpu_w {
                    let yy =
                        baseline - (chart.3 as f64 * (val / max).clamp(0.0, 1.0)).round() as i32;
                    draw_hover_marker(s, hx, yy, p.teal);
                }
                let header = format_clock(pt.offset, a.detail_step == DETAIL_STEP);
                let mut rows = Vec::new();
                if let Some(val) = pt.total_w {
                    rows.push((
                        p.blue,
                        format!("●  {}  {val:.1} W", tr(l, "整机", "System")),
                    ));
                }
                if let Some(val) = pt.gpu_w {
                    let suffix = pt
                        .total_w
                        .filter(|&t| t > 0.0)
                        .map(|t| format!(" ({:.0}%)", (val / t * 100.0).clamp(0.0, 100.0)))
                        .unwrap_or_default();
                    rows.push((
                        p.teal,
                        format!("●  {}  {val:.1} W{suffix}", tr(l, "显卡", "GPU")),
                    ));
                }
                if let Some(cpu) = pt.cpu_pct {
                    rows.push((p.purple, format!("●  CPU  {cpu:.1}%")));
                }
                if let Some(temp) = pt.gpu_temp_c {
                    rows.push((p.amber_line, format!("●  GPU  {temp:.1} °C")));
                }
                if let Some(bf) = pt.battery_frac {
                    let src = if bf >= 0.99 {
                        tr(l, "电池实测", "Battery")
                    } else if bf > 0.01 {
                        tr(l, "电池/估算混合", "Mixed")
                    } else {
                        tr(l, "交流估算", "AC Est.")
                    };
                    let tag = if pt.is_fallback {
                        format!(
                            "{src} · {}",
                            tr(l, "分钟均值", "1m avg")
                        )
                    } else {
                        src.to_string()
                    };
                    rows.push((p.muted, tag));
                }
                if rows.is_empty() {
                    rows.push((p.muted, tr(l, "该时刻无采样", "No sample").to_string()));
                }
                draw_tooltip(s, chart, hx, anchor_y, &header, &rows);
            }
        }
    }
}

unsafe fn settings_page(s: &Surface, a: &App, w: i32, h: i32) {
    let p = s.pal;
    let l = a.lang();
    let x = 24;
    let cw = w - 48;

    // Sub-tabs row lives at y = 66, h = 28 (cards start at y = 104)
    match a.settings_tab {
        SettingsTab::General => {
            // Card 1: Startup & Tray (y = 104, h = 186)
            s.card(x, 104, cw, 186, p.card);
            s.text(
                (x + 18, 112, cw - 210, 22),
                tr(l, "启动与托盘", "Startup & Tray"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.text(
                (x + cw - 200, 113, 182, 20),
                tr(l, "当前用户设置 · 立即生效", "Per-user · Applies immediately"),
                s.sm,
                p.muted,
                DT_RIGHT,
            );
            let rows = match l {
                Lang::Zh => [
                    ("开机自动启动", "登录 Windows 后自动在系统托盘运行，无需管理员权限。"),
                    ("启动时隐藏到托盘", "手动打开程序时不弹出主窗口，点击托盘图标即可显示。"),
                    ("关闭窗口时保留在托盘", "关闭按钮只隐藏窗口；完全退出请使用托盘菜单的「退出」。"),
                ],
                Lang::En => [
                    ("Launch at sign-in", "Start in the system tray when signing in (no admin needed)."),
                    ("Start hidden to tray", "Keep the main window hidden on launch; click tray icon to open."),
                    ("Close button minimizes to tray", "Closing hides the window; use tray menu 'Exit' to quit."),
                ],
            };
            for (i, (title, description)) in rows.iter().enumerate() {
                let top = 140 + i as i32 * 49;
                s.line(x + 14, top, x + cw - 14, top, p.border);
                s.text((x + 18, top + 5, cw - 170, 21), title, s.md, p.ink, DT_LEFT);
                s.text(
                    (x + 18, top + 26, cw - 170, 18),
                    description,
                    s.sm,
                    p.muted,
                    DT_LEFT,
                );
            }

            // Card 2: Tray icon & Floating Mini Bar (y = 302, h = 136)
            s.card(x, 302, cw, 136, p.card);
            s.text(
                (x + 18, 310, cw - 36, 22),
                tr(l, "托盘数字与悬浮条", "Live Tray & Mini Bar"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            let rows2 = match l {
                Lang::Zh => [
                    ("托盘显示实时功耗数字", "在任务栏托盘区域直接显示当前整机瓦数（关闭恢复闪电图标）。"),
                    ("桌面置顶迷你悬浮条", "显示轻量圆角悬浮条（瓦数 / CPU / GPU 温度），可拖动，双击打开主窗口。"),
                ],
                Lang::En => [
                    ("Numeric wattage tray icon", "Show live wattage directly in the tray (off restores app icon)."),
                    ("Always-on-top mini bar", "Compact draggable pill showing W / CPU / GPU temp; double-click to open."),
                ],
            };
            for (i, (title, description)) in rows2.iter().enumerate() {
                let top = 338 + i as i32 * 49;
                s.line(x + 14, top, x + cw - 14, top, p.border);
                s.text((x + 18, top + 5, cw - 170, 21), title, s.md, p.ink, DT_LEFT);
                s.text(
                    (x + 18, top + 26, cw - 170, 18),
                    description,
                    s.sm,
                    p.muted,
                    DT_LEFT,
                );
            }

            // Card 3: Appearance & Language (y = 450, h = max(124, h - 486))
            s.card(x, 450, cw, (h - 486).max(124), p.card);
            s.text(
                (x + 18, 458, cw - 36, 22),
                tr(l, "外观与语言", "Appearance & Language"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.line(x + 14, 486, x + cw - 14, 486, p.border);
            s.text(
                (x + 18, 492, 240, 20),
                tr(l, "界面主题", "Theme"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.text(
                (x + 18, 511, 280, 18),
                tr(l, "支持浅色、深色或跟随 Windows 系统。", "Light, dark, or follow Windows."),
                s.sm,
                p.muted,
                DT_LEFT,
            );
            s.line(x + 14, 535, x + cw - 14, 535, p.border);
            s.text(
                (x + 18, 541, 240, 20),
                tr(l, "界面语言", "Language"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.text(
                (x + 18, 560, 280, 18),
                tr(l, "即时切换简体中文与 English。", "Switch instantly between Chinese and English."),
                s.sm,
                p.muted,
                DT_LEFT,
            );
        }
        SettingsTab::ModelData => {
            // Card 1: Price & Estimation Model (y = 104, h = 212)
            s.card(x, 104, cw, 212, p.card);
            s.text(
                (x + 18, 112, 220, 22),
                tr(l, "电价与估算模型", "Pricing & Power Model"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.line(x + 14, 142, x + cw - 14, 142, p.border);
            s.text(
                (x + 18, 147, cw - 200, 20),
                tr(l, "电价（元 / kWh）", "Unit Price (per kWh)"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.text(
                (x + 18, 167, cw - 200, 18),
                tr(l, "留空或填 0 表示不显示费用估算；支持小数。", "Leave empty or 0 to hide cost estimates."),
                s.sm,
                p.muted,
                DT_LEFT,
            );
            s.line(x + 14, 190, x + cw - 14, 190, p.border);
            s.text(
                (x + 18, 195, 240, 20),
                tr(l, "设备形态", "Form Factor"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.text(
                (x + 18, 215, (cw - 246).max(260), 18),
                tr(l, "用于估算默认功耗（自动按是否带电池判断）。", "Sets default model wattage (auto checks battery)."),
                s.sm,
                p.muted,
                DT_LEFT,
            );
            s.line(x + 14, 240, x + cw - 14, 240, p.border);
            s.text(
                (x + 18, 249, 200, 20),
                tr(l, "交流估算参数（W）", "AC Model Watts (W)"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            let (def_base, def_cpu, def_gpu) =
                PowerModelInputs::defaults(a.snap.model_inputs.laptop);
            let model_note = match l {
                Lang::Zh => format!(
                    "当前生效：基础 {:.0} W · CPU 满载 {:.0} W · GPU 满载 {:.0} W（留空用默认 {:.0}/{:.0}/{:.0}）",
                    a.snap.model_inputs.base_w,
                    a.snap.model_inputs.cpu_load_w,
                    a.snap.model_inputs.gpu_load_w,
                    def_base,
                    def_cpu,
                    def_gpu
                ),
                Lang::En => format!(
                    "Active: Base {:.0}W · CPU {:.0}W · GPU {:.0}W (empty = defaults {:.0}/{:.0}/{:.0})",
                    a.snap.model_inputs.base_w,
                    a.snap.model_inputs.cpu_load_w,
                    a.snap.model_inputs.gpu_load_w,
                    def_base,
                    def_cpu,
                    def_gpu
                ),
            };
            s.text(
                (x + 18, 287, cw - 36, 18),
                &model_note,
                s.sm,
                p.muted,
                DT_LEFT,
            );
            let field_start = x + cw - 18 - 3 * 136 + 8;
            let labels = match l {
                Lang::Zh => ["基础功耗", "CPU 满载", "GPU 满载"],
                Lang::En => ["Base", "CPU Max", "GPU Max"],
            };
            for (i, label) in labels.iter().enumerate() {
                let fx = field_start + i as i32 * 136;
                s.text((fx - 60, 250, 56, 24), label, s.sm, p.muted, DT_RIGHT);
            }

            // Card 2: Data, Retention & Export (y = 330, h = max(220, h - 366))
            s.card(x, 330, cw, (h - 366).max(220), p.card);
            s.text(
                (x + 18, 338, 180, 24),
                tr(l, "数据与存储", "Data & Storage"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            let size_str = a
                .db_size_bytes
                .map(format_bytes)
                .unwrap_or_else(|| "—".to_string());
            let directory = EnergyState::data_dir()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|_| "—".to_string());
            s.text(
                (x + 18, 372, cw - 154, 20),
                &format!(
                    "{} · {directory} ({size_str})",
                    tr(l, "本机数据库", "Database")
                ),
                s.sm,
                p.muted,
                DT_LEFT,
            );
            s.line(x + 14, 404, x + cw - 14, 404, p.border);
            s.text(
                (x + 18, 412, cw - 240, 20),
                tr(l, "10 秒明细保留周期", "10s Detail Retention"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.text(
                (x + 18, 433, cw - 240, 18),
                tr(
                    l,
                    "自动清理仅删除过期 10 秒明细，每日总用电永久保留。",
                    "Pruning removes expired 10s rows only; daily totals stay forever.",
                ),
                s.sm,
                p.muted,
                DT_LEFT,
            );
            s.line(x + 14, 464, x + cw - 14, 464, p.border);
            s.text(
                (x + 18, 472, cw - 260, 20),
                tr(l, "导出每日汇总", "Export Daily Summary"),
                s.md,
                p.ink,
                DT_LEFT,
            );
            s.text(
                (x + 18, 493, cw - 260, 18),
                tr(
                    l,
                    "导出为 UTF-8 CSV（Excel 兼容）或 JSON 到数据目录 exports\\。",
                    "Saves UTF-8 CSV or JSON into exports\\ inside data folder.",
                ),
                s.sm,
                p.muted,
                DT_LEFT,
            );
            let (notice, color) = a.settings_notice.as_ref().map_or_else(
                || {
                    (
                        tr(
                            l,
                            "所有数据均保存在本机 SQLite，不会发起任何网络请求。",
                            "All data stays local in SQLite with zero network requests.",
                        )
                        .to_string(),
                        p.muted,
                    )
                },
                |notice| {
                    (
                        notice.clone(),
                        if a.settings_notice_ok {
                            p.ok_green
                        } else {
                            p.warn
                        },
                    )
                },
            );
            s.text((x + 18, 526, cw - 36, 20), &notice, s.sm, color, DT_LEFT);
        }
    }
}

unsafe fn layout(hwnd: HWND, a: &mut App) {
    let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
    let mut rect = zeroed();
    GetClientRect(hwnd, &mut rect);
    let w = rect.right * 96 / dpi;
    let h = rect.bottom * 96 / dpi;
    a.fonts.ensure(dpi);
    let btn_font = a.fonts.btn;
    let edit_font = a.fonts.sm;
    let l = a.lang();
    let n = a.snap.gpus.len();
    let history = a.history();
    let settings = a.view == View::Settings;
    let set_gen = settings && a.settings_tab == SettingsTab::General;
    let set_mod = settings && a.settings_tab == SettingsTab::ModelData;
    let detail = history && a.history_day.is_some();
    let (_, _, visible) = history_table_layout(h);
    let pages = if history {
        (a.range as usize).div_ceil(visible)
    } else if settings {
        1
    } else {
        n.div_ceil(2).max(1)
    };
    a.page = a.page.min(pages - 1);

    // Unified header nav tabs
    let tab_base = match l {
        Lang::Zh => 148,
        Lang::En => 168,
    };
    for (id, offset, width, title) in [
        (LIVE, 0, 82, tr(l, "实时总览", "Live")),
        (HISTORY, 90, 86, tr(l, "用电历史", "History")),
        (SETTINGS, 184, 78, tr(l, "设置", "Settings")),
    ] {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(title).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(tab_base + offset, dpi),
            scale(16, dpi),
            scale(width, dpi),
            scale(30, dpi),
            1,
        );
        ShowWindow(ctrl, SW_SHOW);
    }

    // History list filters (y = 152, h = 30)
    let filters = [
        (LAST_7, 24, 72, tr(l, "7 天", "7 Days")),
        (LAST_30, 104, 76, tr(l, "30 天", "30 Days")),
        (PREV, 188, 86, tr(l, "上一周期", "Prev")),
        (NEXT, 282, 86, tr(l, "下一周期", "Next")),
    ];
    for (id, x, width, label) in filters {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(ctrl, scale(x, dpi), scale(152, dpi), scale(width, dpi), scale(30, dpi), 1);
        ShowWindow(ctrl, if history && !detail { SW_SHOW } else { SW_HIDE });
    }

    // History detail action toolbar (y = 160, h = 30)
    let back_ctrl = a.controls[BACK_LIST - LIVE];
    SetWindowTextW(back_ctrl, wide(tr(l, "返回列表", "Back")).as_ptr());
    SendMessageW(back_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(back_ctrl, scale(w - 24 - 92, dpi), scale(160, dpi), scale(92, dpi), scale(30, dpi), 1);
    ShowWindow(back_ctrl, if detail { SW_SHOW } else { SW_HIDE });

    let mut right_cursor = w - 24 - 92 - 8;
    let reset_ctrl = a.controls[RESET_VIEW - LIVE];
    SetWindowTextW(reset_ctrl, wide(tr(l, "重置视图", "Reset")).as_ptr());
    SendMessageW(reset_ctrl, WM_SETFONT, btn_font as usize, 1);
    let show_reset = detail && a.detail_view != (0, 1440);
    EnableWindow(reset_ctrl, if show_reset { 1 } else { 0 });
    if show_reset {
        right_cursor -= 86;
        MoveWindow(reset_ctrl, scale(right_cursor, dpi), scale(160, dpi), scale(86, dpi), scale(30, dpi), 1);
        right_cursor -= 8;
    }
    ShowWindow(reset_ctrl, if show_reset { SW_SHOW } else { SW_HIDE });

    let zoom = a.controls[ZOOM_SEL - LIVE];
    SetWindowTextW(zoom, wide(tr(l, "放大到所选", "Zoom Selection")).as_ptr());
    SendMessageW(zoom, WM_SETFONT, btn_font as usize, 1);
    let mut show_zoom = false;
    if detail && !a.detail_dragging {
        if let Some((from, to)) = a.detail_selection {
            let (start, end) = normalized_selection(from, to);
            let current = a.detail_view.1.saturating_sub(a.detail_view.0);
            if end - start >= MIN_ZOOM_MINUTES && end - start < current {
                let zw = match l { Lang::Zh => 118, Lang::En => 138 };
                right_cursor -= zw;
                MoveWindow(zoom, scale(right_cursor, dpi), scale(160, dpi), scale(zw, dpi), scale(30, dpi), 1);
                right_cursor -= 8;
                show_zoom = true;
            }
        }
    }
    ShowWindow(zoom, if show_zoom { SW_SHOW } else { SW_HIDE });

    // P2 detail overlay toggles (CPU % / GPU °C)
    let has_cpu = a.detail_data.iter().any(|pt| pt.cpu_pct.is_some());
    let has_temp = a.detail_data.iter().any(|pt| pt.gpu_temp_c.is_some());
    let temp_ctrl = a.controls[TOGGLE_TEMP - LIVE];
    SetWindowTextW(temp_ctrl, wide("GPU °C").as_ptr());
    SendMessageW(temp_ctrl, WM_SETFONT, btn_font as usize, 1);
    let show_temp_btn = detail && has_temp;
    if show_temp_btn {
        right_cursor -= 68;
        MoveWindow(temp_ctrl, scale(right_cursor, dpi), scale(160, dpi), scale(68, dpi), scale(30, dpi), 1);
        right_cursor -= 6;
    }
    ShowWindow(temp_ctrl, if show_temp_btn { SW_SHOW } else { SW_HIDE });

    let cpu_ctrl = a.controls[TOGGLE_CPU - LIVE];
    SetWindowTextW(cpu_ctrl, wide("CPU %").as_ptr());
    SendMessageW(cpu_ctrl, WM_SETFONT, btn_font as usize, 1);
    let show_cpu_btn = detail && has_cpu;
    if show_cpu_btn {
        right_cursor -= 62;
        MoveWindow(cpu_ctrl, scale(right_cursor, dpi), scale(160, dpi), scale(62, dpi), scale(30, dpi), 1);
    }
    ShowWindow(cpu_ctrl, if show_cpu_btn { SW_SHOW } else { SW_HIDE });

    // Pagination buttons
    let pagination = [
        (PAGE_PREV, w - 154, tr(l, "上一页", "Prev")),
        (PAGE_NEXT, w - 90, tr(l, "下一页", "Next")),
    ];
    for (id, x, label) in pagination {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(x, dpi),
            scale(if history { h - 64 } else { 188 }, dpi),
            scale(60, dpi),
            scale(26, dpi),
            1,
        );
        ShowWindow(
            ctrl,
            if pages > 1 && !settings && !detail {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
    }

    // Settings sub-tabs (y = 66, h = 28)
    for (id, lx, lw, label) in [
        (SET_TAB_GENERAL, 24, 128, tr(l, "常规与外观", "General & Look")),
        (SET_TAB_MODEL, 160, 128, tr(l, "模型与数据", "Model & Data")),
    ] {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(ctrl, scale(lx, dpi), scale(66, dpi), scale(lw, dpi), scale(28, dpi), 1);
        ShowWindow(ctrl, if settings { SW_SHOW } else { SW_HIDE });
    }

    // Settings -> General switches
    let on_txt = tr(l, "已开启", "On");
    let off_txt = tr(l, "已关闭", "Off");
    for (i, (id, on)) in [
        (AUTO_START, a.auto_start),
        (START_HIDDEN, a.settings.start_hidden),
        (CLOSE_TRAY, a.settings.close_to_tray),
    ]
    .into_iter()
    .enumerate()
    {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(if on { on_txt } else { off_txt }).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(w - 24 - 18 - 122, dpi),
            scale(140 + i as i32 * 49 + 10, dpi),
            scale(122, dpi),
            scale(29, dpi),
            1,
        );
        ShowWindow(ctrl, if set_gen { SW_SHOW } else { SW_HIDE });
    }

    for (i, (id, on)) in [
        (TRAY_NUMERIC, a.settings.tray_numeric_icon),
        (MINI_BAR_BTN, a.settings.mini_bar),
    ]
    .into_iter()
    .enumerate()
    {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(if on { on_txt } else { off_txt }).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(w - 24 - 18 - 122, dpi),
            scale(338 + i as i32 * 49 + 10, dpi),
            scale(122, dpi),
            scale(29, dpi),
            1,
        );
        ShowWindow(ctrl, if set_gen { SW_SHOW } else { SW_HIDE });
    }

    // Theme pills (y = 497)
    for (i, (id, label)) in [
        (THEME_SYS, tr(l, "跟随系统", "System")),
        (THEME_LIGHT, tr(l, "浅色", "Light")),
        (THEME_DARK, tr(l, "深色", "Dark")),
    ]
    .into_iter()
    .enumerate()
    {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(w - 24 - 18 - 3 * 78 - 2 * 6 + i as i32 * 84, dpi),
            scale(497, dpi),
            scale(78, dpi),
            scale(27, dpi),
            1,
        );
        ShowWindow(ctrl, if set_gen { SW_SHOW } else { SW_HIDE });
    }

    // Language pills (y = 546)
    for (i, (id, label)) in [(LANG_ZH, "简体中文"), (LANG_EN, "English")]
        .into_iter()
        .enumerate()
    {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(w - 24 - 18 - 2 * 88 - 6 + i as i32 * 94, dpi),
            scale(546, dpi),
            scale(88, dpi),
            scale(27, dpi),
            1,
        );
        ShowWindow(ctrl, if set_gen { SW_SHOW } else { SW_HIDE });
    }

    // Settings -> Model & Data controls
    let save_ctrl = a.controls[MODEL_SAVE - LIVE];
    SetWindowTextW(save_ctrl, wide(tr(l, "应用参数", "Apply")).as_ptr());
    SendMessageW(save_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(save_ctrl, scale(w - 24 - 18 - 84, dpi), scale(110, dpi), scale(84, dpi), scale(25, dpi), 1);
    ShowWindow(save_ctrl, if set_mod { SW_SHOW } else { SW_HIDE });

    let reset_ctrl = a.controls[MODEL_RESET - LIVE];
    SetWindowTextW(reset_ctrl, wide(tr(l, "恢复默认", "Defaults")).as_ptr());
    SendMessageW(reset_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(reset_ctrl, scale(w - 24 - 18 - 84 - 8 - 84, dpi), scale(110, dpi), scale(84, dpi), scale(25, dpi), 1);
    ShowWindow(reset_ctrl, if set_mod { SW_SHOW } else { SW_HIDE });

    for (i, (id, label)) in [
        (FORM_AUTO, tr(l, "自动", "Auto")),
        (FORM_LAPTOP, tr(l, "笔记本", "Laptop")),
        (FORM_DESKTOP, tr(l, "台式机", "Desktop")),
    ]
    .into_iter()
    .enumerate()
    {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(w - 24 - 18 - 3 * 68 - 2 * 6 + i as i32 * 74, dpi),
            scale(202, dpi),
            scale(68, dpi),
            scale(27, dpi),
            1,
        );
        ShowWindow(ctrl, if set_mod { SW_SHOW } else { SW_HIDE });
    }

    // Native EDIT inputs (only visible on Model & Data sub-tab)
    let price_edit = a.edits[0];
    SendMessageW(price_edit, WM_SETFONT, edit_font as usize, 1);
    MoveWindow(price_edit, scale(w - 24 - 18 - 96, dpi), scale(154, dpi), scale(96, dpi), scale(25, dpi), 1);
    ShowWindow(price_edit, if set_mod { SW_SHOW } else { SW_HIDE });

    let field_start = 24 + (w - 48) - 18 - 3 * 136 + 8;
    for (i, edit) in a.edits[1..4].iter().enumerate() {
        SendMessageW(*edit, WM_SETFONT, edit_font as usize, 1);
        MoveWindow(
            *edit,
            scale(field_start + i as i32 * 136, dpi),
            scale(249, dpi),
            scale(68, dpi),
            scale(25, dpi),
            1,
        );
        ShowWindow(*edit, if set_mod { SW_SHOW } else { SW_HIDE });
    }

    // Data & Storage buttons (y = 337, 421, 480)
    let open_ctrl = a.controls[OPEN_DATA - LIVE];
    SetWindowTextW(open_ctrl, wide(tr(l, "打开数据目录", "Open Folder")).as_ptr());
    SendMessageW(open_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(open_ctrl, scale(w - 24 - 18 - 116, dpi), scale(337, dpi), scale(116, dpi), scale(27, dpi), 1);
    ShowWindow(open_ctrl, if set_mod { SW_SHOW } else { SW_HIDE });

    let ret_lbl = match (a.settings.retention_days, l) {
        (0, Lang::Zh) => "永久保留".to_string(),
        (0, Lang::En) => "Forever".to_string(),
        (d, Lang::Zh) => format!("{d} 天"),
        (d, Lang::En) => format!("{d} Days"),
    };
    let ret_ctrl = a.controls[RETENTION_CYCLE - LIVE];
    SetWindowTextW(ret_ctrl, wide(&ret_lbl).as_ptr());
    SendMessageW(ret_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(ret_ctrl, scale(w - 24 - 18 - 96 - 8 - 96, dpi), scale(421, dpi), scale(96, dpi), scale(27, dpi), 1);
    ShowWindow(ret_ctrl, if set_mod { SW_SHOW } else { SW_HIDE });

    let prune_ctrl = a.controls[PRUNE_NOW - LIVE];
    SetWindowTextW(prune_ctrl, wide(tr(l, "立即清理", "Prune Now")).as_ptr());
    SendMessageW(prune_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(prune_ctrl, scale(w - 24 - 18 - 96, dpi), scale(421, dpi), scale(96, dpi), scale(27, dpi), 1);
    ShowWindow(prune_ctrl, if set_mod { SW_SHOW } else { SW_HIDE });

    let csv_ctrl = a.controls[EXPORT_CSV - LIVE];
    SetWindowTextW(csv_ctrl, wide(tr(l, "导出 CSV", "Export CSV")).as_ptr());
    SendMessageW(csv_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(csv_ctrl, scale(w - 24 - 18 - 96 - 8 - 96, dpi), scale(480, dpi), scale(96, dpi), scale(27, dpi), 1);
    ShowWindow(csv_ctrl, if set_mod { SW_SHOW } else { SW_HIDE });

    let json_ctrl = a.controls[EXPORT_JSON - LIVE];
    SetWindowTextW(json_ctrl, wide(tr(l, "导出 JSON", "Export JSON")).as_ptr());
    SendMessageW(json_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(json_ctrl, scale(w - 24 - 18 - 96, dpi), scale(480, dpi), scale(96, dpi), scale(27, dpi), 1);
    ShowWindow(json_ctrl, if set_mod { SW_SHOW } else { SW_HIDE });
}

const APP_ICON: *const u16 = 1usize as *const u16;

unsafe fn app_icon(instance: isize, small: bool) -> HICON {
    let (x, y) = if small {
        (SM_CXSMICON, SM_CYSMICON)
    } else {
        (SM_CXICON, SM_CYICON)
    };
    let icon = LoadImageW(
        instance,
        APP_ICON,
        IMAGE_ICON,
        GetSystemMetrics(x),
        GetSystemMetrics(y),
        LR_SHARED,
    );
    if icon != 0 {
        icon
    } else {
        LoadIconW(0, IDI_APPLICATION)
    }
}

unsafe fn tray(hwnd: HWND, a: &mut App, action: u32) {
    let mut nid: NOTIFYICONDATAW = zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = TRAY;
    let prev_custom = a.tray_icon;
    let new_icon = if a.settings.tray_numeric_icon && action != NIM_DELETE {
        let icon = create_numeric_tray_icon(a.snap.total_w, a.snap.battery_power, a.paused);
        if icon != 0 {
            a.tray_icon = icon;
            icon
        } else {
            a.tray_icon = 0;
            app_icon(GetModuleHandleW(null()), true)
        }
    } else {
        a.tray_icon = 0;
        app_icon(GetModuleHandleW(null()), true)
    };
    nid.hIcon = new_icon;
    let l = a.lang();
    let mode_txt = if a.paused {
        tr(l, "已暂停", "Paused")
    } else if a.snap.battery_power {
        tr(l, "电池", "Battery")
    } else {
        tr(l, "估算", "Est.")
    };
    let tip = wide(&match l {
        Lang::Zh => format!(
            "功率监控 | {:.1} W ({mode_txt}) | 今日 {:.4} kWh",
            a.snap.total_w,
            a.day().kwh + a.day().legacy_kwh
        ),
        Lang::En => format!(
            "PowerMonitor | {:.1} W ({mode_txt}) | Today {:.4} kWh",
            a.snap.total_w,
            a.day().kwh + a.day().legacy_kwh
        ),
    });
    let len = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..len].copy_from_slice(&tip[..len]);
    let ok = Shell_NotifyIconW(action, &nid) != 0;
    if action == NIM_ADD {
        a.tray = ok;
    }
    if prev_custom != 0 {
        DestroyIcon(prev_custom);
    }
}

unsafe fn tray_menu(hwnd: HWND, a: &mut App) {
    let l = a.lang();
    let menu = CreatePopupMenu();
    let summary = format!(
        "{:.1} W · {} {:.4} kWh",
        a.snap.total_w,
        tr(l, "今日", "Today"),
        a.day().kwh + a.day().legacy_kwh
    );
    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(&summary).as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, OPEN_LIVE as usize, wide(tr(l, "实时总览", "Live Dashboard")).as_ptr());
    AppendMenuW(menu, MF_STRING, OPEN_HISTORY as usize, wide(tr(l, "用电历史", "Energy History")).as_ptr());
    AppendMenuW(menu, MF_STRING, OPEN_SETTINGS as usize, wide(tr(l, "设置", "Settings")).as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    let check = |on: bool| MF_STRING | if on { MF_CHECKED } else { 0 };
    AppendMenuW(
        menu,
        MF_STRING,
        TOGGLE_PAUSE as usize,
        wide(if a.paused {
            tr(l, "恢复采集", "Resume Sampling")
        } else {
            tr(l, "暂停采集", "Pause Sampling")
        })
        .as_ptr(),
    );
    AppendMenuW(menu, check(a.settings.mini_bar), TRAY_MINI_TOGGLE as usize, wide(tr(l, "桌面悬浮条", "Mini Floating Bar")).as_ptr());
    AppendMenuW(menu, check(a.settings.tray_numeric_icon), TRAY_NUMERIC_TOGGLE as usize, wide(tr(l, "托盘数字图标", "Numeric Tray Icon")).as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, check(a.auto_start), AUTO_START as usize, wide(tr(l, "开机自动启动", "Launch at Sign-in")).as_ptr());
    AppendMenuW(menu, check(a.settings.start_hidden), START_HIDDEN as usize, wide(tr(l, "启动时隐藏到托盘", "Start Hidden")).as_ptr());
    AppendMenuW(menu, check(a.settings.close_to_tray), CLOSE_TRAY as usize, wide(tr(l, "关闭窗口时保留在托盘", "Close to Tray")).as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, EXIT as usize, wide(tr(l, "退出", "Exit")).as_ptr());
    let mut p: POINT = zeroed();
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, p.x, p.y, 0, hwnd, null());
    DestroyMenu(menu);
    match command as usize {
        SHOW | OPEN_LIVE => {
            a.view = View::Live;
            a.close_day();
            a.refresh();
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
            layout(hwnd, a);
        }
        OPEN_HISTORY => {
            a.view = View::History;
            a.close_day();
            a.refresh();
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
            layout(hwnd, a);
        }
        OPEN_SETTINGS => {
            a.view = View::Settings;
            a.refresh();
            a.sync_edits_from_settings();
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
            layout(hwnd, a);
        }
        TOGGLE_PAUSE => {
            a.paused = !a.paused;
            if a.tray {
                tray(hwnd, a, NIM_MODIFY);
            }
            a.sync_mini_bar(hwnd);
        }
        TRAY_MINI_TOGGLE => {
            a.toggle_mini_bar(hwnd);
            layout(hwnd, a);
        }
        TRAY_NUMERIC_TOGGLE => {
            a.toggle_tray_numeric();
            if a.tray {
                tray(hwnd, a, NIM_MODIFY);
            }
            layout(hwnd, a);
        }
        AUTO_START => {
            a.toggle_auto_start();
            layout(hwnd, a);
        }
        START_HIDDEN => {
            a.toggle_start_hidden();
            layout(hwnd, a);
        }
        CLOSE_TRAY => {
            a.toggle_close_to_tray();
            layout(hwnd, a);
        }
        EXIT => {
            DestroyWindow(hwnd);
        }
        _ => {}
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    match msg {
        WM_CREATE => {
            let app = Box::into_raw(Box::new(App::new()));
            (*app).edit_bg = CreateSolidBrush((*app).pal.edit_bg);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
            apply_window_dark_frame(hwnd, (*app).pal.dark);
            SetWindowTextW(hwnd, wide(tr((*app).lang(), "功率监控", "PowerMonitor")).as_ptr());
            for i in 0..BUTTON_COUNT {
                let ctrl = CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    null(),
                    WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    (LIVE + i) as isize,
                    GetModuleHandleW(null()),
                    null(),
                );
                (*app).controls[i] = ctrl;
            }
            let edit_placeholders = ["0.60", "Auto", "Auto", "Auto"];
            for i in 0..EDIT_COUNT {
                let edit = CreateWindowExW(
                    0,
                    wide("EDIT").as_ptr(),
                    null(),
                    WS_CHILD
                        | WS_TABSTOP
                        | WS_BORDER
                        | ES_AUTOHSCROLL as u32
                        | ES_RIGHT as u32,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    (PRICE_EDIT + i) as isize,
                    GetModuleHandleW(null()),
                    null(),
                );
                SendMessageW(
                    edit,
                    EM_SETCUEBANNER,
                    1,
                    wide(edit_placeholders[i]).as_ptr() as isize,
                );
                (*app).edits[i] = edit;
            }
            (*app).sync_edits_from_settings();
            layout(hwnd, &mut *app);
            tray(hwnd, &mut *app, NIM_ADD);
            (*app).sync_mini_bar(hwnd);
            SetTimer(hwnd, SAMPLE, 1000, None);
            0
        }
        WM_MINI_OPEN if !ptr.is_null() => {
            (*ptr).refresh();
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
            layout(hwnd, &mut *ptr);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MINI_CLOSE if !ptr.is_null() => {
            let mut next = (*ptr).settings;
            next.mini_bar = false;
            (*ptr).update_settings(next, None);
            (*ptr).sync_mini_bar(hwnd);
            layout(hwnd, &mut *ptr);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_GETMINMAXINFO => {
            let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
            let m = &mut *(lp as *mut MINMAXINFO);
            m.ptMinTrackSize.x = scale(710, dpi);
            m.ptMinTrackSize.y = scale(650, dpi);
            0
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                0,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            0
        }
        WM_SHOWWINDOW if !ptr.is_null() && wp != 0 => {
            (*ptr).refresh();
            layout(hwnd, &mut *ptr);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_SIZE if !ptr.is_null() && wp != SIZE_MINIMIZED as usize => {
            layout(hwnd, &mut *ptr);
            0
        }
        WM_TIMER if !ptr.is_null() && wp == SAMPLE => {
            let a = &mut *ptr;
            let visible = IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0;
            let count = a.snap.gpus.len();
            a.tick(visible);
            if a.tray {
                tray(hwnd, a, NIM_MODIFY);
            }
            if a.mini_hwnd != 0 {
                a.sync_mini_bar(hwnd);
            }
            if visible {
                if count != a.snap.gpus.len() {
                    layout(hwnd, a);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CTLCOLOREDIT if !ptr.is_null() => {
            let dc = wp as isize;
            SetTextColor(dc, (*ptr).pal.ink);
            SetBkColor(dc, (*ptr).pal.edit_bg);
            (*ptr).edit_bg
        }
        WM_SETCURSOR if !ptr.is_null() => {
            let a = &*ptr;
            let target = wp as HWND;
            if target != hwnd {
                let id = GetDlgCtrlID(target) as usize;
                if (LIVE..LIVE + BUTTON_COUNT).contains(&id) {
                    SetCursor(LoadCursorW(0, IDC_HAND));
                    return 1;
                }
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            let hit = (lp & 0xffff) as u32;
            if hit == HTCLIENT {
                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                ScreenToClient(hwnd, &mut pt);
                let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
                let mx = pt.x * 96 / dpi;
                let my = pt.y * 96 / dpi;
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = rect.right * 96 / dpi;
                let h = rect.bottom * 96 / dpi;
                if a.view == View::History && a.history_day.is_some() {
                    let chart = detail_chart(w, h);
                    if in_rect(mx, my, chart) {
                        SetCursor(LoadCursorW(0, IDC_CROSS));
                        return 1;
                    }
                } else if a.view == View::History && a.history_day.is_none() {
                    if a.history_bar_hover.is_some() || a.history_row_hover.is_some() {
                        SetCursor(LoadCursorW(0, IDC_HAND));
                        return 1;
                    }
                } else if a.view == View::Live {
                    let chart = live_chart(w, h, a.snap.gpus.len());
                    if in_rect(mx, my, chart) {
                        SetCursor(LoadCursorW(0, IDC_CROSS));
                        return 1;
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_COMMAND if !ptr.is_null() => {
            let a = &mut *ptr;
            match wp & 0xffff {
                LIVE => {
                    a.view = View::Live;
                    a.page = 0;
                    a.live_hover = None;
                    a.close_day();
                }
                HISTORY => {
                    a.view = View::History;
                    a.page = 0;
                    a.history_bar_hover = None;
                    a.history_row_hover = None;
                    a.close_day();
                }
                SETTINGS => {
                    a.view = View::Settings;
                    a.page = 0;
                    a.sync_edits_from_settings();
                    a.close_day();
                }
                BACK_LIST => a.close_day(),
                ZOOM_SEL => a.zoom_selection(),
                RESET_VIEW => a.reset_view(),
                AUTO_START => a.toggle_auto_start(),
                START_HIDDEN => a.toggle_start_hidden(),
                CLOSE_TRAY => a.toggle_close_to_tray(),
                OPEN_DATA => a.open_data_dir(hwnd),
                FORM_AUTO => a.set_form_factor(None),
                FORM_LAPTOP => a.set_form_factor(Some(true)),
                FORM_DESKTOP => a.set_form_factor(Some(false)),
                MODEL_SAVE => a.save_model_from_edits(),
                MODEL_RESET => a.reset_model_defaults(),
                SET_TAB_GENERAL => {
                    a.settings_tab = SettingsTab::General;
                    a.settings_notice = None;
                }
                SET_TAB_MODEL => {
                    a.settings_tab = SettingsTab::ModelData;
                    a.db_size_bytes = EnergyState::db_file_size();
                    a.sync_edits_from_settings();
                }
                TRAY_NUMERIC => {
                    a.toggle_tray_numeric();
                    if a.tray {
                        tray(hwnd, a, NIM_MODIFY);
                    }
                }
                MINI_BAR_BTN => a.toggle_mini_bar(hwnd),
                THEME_SYS => a.set_theme(hwnd, ThemeMode::System),
                THEME_LIGHT => a.set_theme(hwnd, ThemeMode::Light),
                THEME_DARK => a.set_theme(hwnd, ThemeMode::Dark),
                LANG_ZH => a.set_lang(hwnd, Lang::Zh),
                LANG_EN => a.set_lang(hwnd, Lang::En),
                RETENTION_CYCLE => a.cycle_retention(),
                PRUNE_NOW => a.prune_now(),
                EXPORT_CSV => a.export_data(false),
                EXPORT_JSON => a.export_data(true),
                TOGGLE_CPU => a.detail_show_cpu = !a.detail_show_cpu,
                TOGGLE_TEMP => a.detail_show_temp = !a.detail_show_temp,
                LAST_7 | LAST_30 => {
                    a.range = if wp & 0xffff == LAST_7 { 7 } else { 30 };
                    a.end = a.today;
                    a.page = 0;
                    a.history_bar_hover = None;
                    a.history_row_hover = None;
                }
                PREV => {
                    a.end = a.end - Days::new(a.range as u64);
                    a.page = 0;
                    a.history_bar_hover = None;
                    a.history_row_hover = None;
                }
                NEXT => {
                    a.end = (a.end + Days::new(a.range as u64)).min(a.today);
                    a.page = 0;
                    a.history_bar_hover = None;
                    a.history_row_hover = None;
                }
                PAGE_PREV => {
                    a.page = a.page.saturating_sub(1);
                    a.history_row_hover = None;
                }
                PAGE_NEXT => {
                    a.page += 1;
                    a.history_row_hover = None;
                }
                _ => return DefWindowProcW(hwnd, msg, wp, lp),
            }
            a.refresh();
            layout(hwnd, a);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_DRAWITEM if !ptr.is_null() => {
            let d = &*(lp as *const DRAWITEMSTRUCT);
            let a = &*ptr;
            let p = a.pal;
            let id = d.CtlID as usize;
            let selected = match id {
                LIVE => a.view == View::Live,
                HISTORY => a.view == View::History,
                SETTINGS => a.view == View::Settings,
                LAST_7 => a.history() && a.range == 7,
                LAST_30 => a.history() && a.range == 30,
                FORM_AUTO => a.settings.model_laptop.is_none(),
                FORM_LAPTOP => a.settings.model_laptop == Some(true),
                FORM_DESKTOP => a.settings.model_laptop == Some(false),
                MODEL_SAVE => true,
                SET_TAB_GENERAL => a.settings_tab == SettingsTab::General,
                SET_TAB_MODEL => a.settings_tab == SettingsTab::ModelData,
                THEME_SYS => a.settings.theme == ThemeMode::System,
                THEME_LIGHT => a.settings.theme == ThemeMode::Light,
                THEME_DARK => a.settings.theme == ThemeMode::Dark,
                LANG_ZH => a.settings.lang == Lang::Zh,
                LANG_EN => a.settings.lang == Lang::En,
                TOGGLE_CPU => a.detail_show_cpu,
                TOGGLE_TEMP => a.detail_show_temp,
                _ => false,
            };
            let pressed = d.itemState & ODS_SELECTED != 0;
            let hovered = a.hover_btn == Some(id);
            let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
            let r = d.rcItem;
            let toggle = match id {
                AUTO_START => Some(a.auto_start),
                START_HIDDEN => Some(a.settings.start_hidden),
                CLOSE_TRAY => Some(a.settings.close_to_tray),
                TRAY_NUMERIC => Some(a.settings.tray_numeric_icon),
                MINI_BAR_BTN => Some(a.settings.mini_bar),
                _ => None,
            };
            if let Some(on) = toggle {
                draw_switch(d, on, pressed, dpi, a.fonts.btn, p);
                return 1;
            }
            let outside_card = matches!(
                id,
                LIVE | HISTORY
                    | SETTINGS
                    | LAST_7
                    | LAST_30
                    | PREV
                    | NEXT
                    | SET_TAB_GENERAL
                    | SET_TAB_MODEL
                    | TOGGLE_CPU
                    | TOGGLE_TEMP
                    | ZOOM_SEL
                    | RESET_VIEW
                    | BACK_LIST
            );
            let outer_brush = CreateSolidBrush(if outside_card { p.back } else { p.card });
            FillRect(d.hDC, &r, outer_brush);
            DeleteObject(outer_brush);
            if id == ZOOM_SEL {
                draw_zoom_button(d, dpi, a.fonts.btn, p);
                return 1;
            }
            let solid_active = matches!(
                id,
                LIVE | HISTORY | SETTINGS | LAST_7 | LAST_30 | MODEL_SAVE | SET_TAB_GENERAL | SET_TAB_MODEL
            ) && selected;
            let active_border = if id == TOGGLE_CPU && selected {
                p.purple
            } else if id == TOGGLE_TEMP && selected {
                p.amber_line
            } else if solid_active || selected {
                p.blue
            } else if hovered {
                p.tip_border
            } else {
                p.border
            };
            let bg_color = if solid_active {
                if pressed {
                    p.blue_line
                } else {
                    p.blue
                }
            } else if selected || pressed {
                p.tint
            } else if hovered {
                p.blue_soft
            } else {
                p.card
            };
            let bg = CreateSolidBrush(bg_color);
            let pen = CreatePen(PS_SOLID as i32, 1, active_border);
            let old_b = SelectObject(d.hDC, bg);
            let old_p = SelectObject(d.hDC, pen);
            RoundRect(
                d.hDC,
                r.left,
                r.top,
                r.right,
                r.bottom,
                scale(10, dpi),
                scale(10, dpi),
            );
            SelectObject(d.hDC, old_b);
            SelectObject(d.hDC, old_p);
            DeleteObject(bg);
            DeleteObject(pen);
            let mut text = [0u16; 64];
            GetWindowTextW(d.hwndItem, text.as_mut_ptr(), text.len() as i32);
            let old_f = SelectObject(d.hDC, a.fonts.btn);
            SetBkMode(d.hDC, TRANSPARENT as i32);
            SetTextColor(
                d.hDC,
                if d.itemState & ODS_DISABLED != 0 {
                    p.muted
                } else if solid_active {
                    if p.dark { rgb(12, 18, 28) } else { rgb(255, 255, 255) }
                } else if id == TOGGLE_CPU && selected {
                    p.purple
                } else if id == TOGGLE_TEMP && selected {
                    p.amber_line
                } else if selected {
                    p.blue
                } else {
                    p.ink
                },
            );
            let mut inside = r;
            DrawTextW(
                d.hDC,
                text.as_ptr(),
                -1,
                &mut inside,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            if d.itemState & ODS_FOCUS != 0 {
                let inset = scale(3, dpi);
                let focus = RECT {
                    left: r.left + inset,
                    top: r.top + inset,
                    right: r.right - inset,
                    bottom: r.bottom - inset,
                };
                DrawFocusRect(d.hDC, &focus);
            }
            SelectObject(d.hDC, old_f);
            1
        }
        WM_LBUTTONDBLCLK if !ptr.is_null() => {
            let a = &mut *ptr;
            if a.view == View::History && a.history_day.is_some() {
                let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
                let (mx, my) = mouse_logical(lp, dpi);
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = rect.right * 96 / dpi;
                let h = rect.bottom * 96 / dpi;
                if in_rect(mx, my, detail_chart(w, h)) && a.detail_view != (0, 1440) {
                    a.reset_view();
                    layout(hwnd, a);
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_MOUSEWHEEL if !ptr.is_null() => {
            let a = &mut *ptr;
            if a.view == View::History && a.history_day.is_some() {
                let mut pt = POINT {
                    x: (lp & 0xffff) as u16 as i16 as i32,
                    y: ((lp >> 16) & 0xffff) as u16 as i16 as i32,
                };
                ScreenToClient(hwnd, &mut pt);
                let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
                let mx = pt.x * 96 / dpi;
                let my = pt.y * 96 / dpi;
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = rect.right * 96 / dpi;
                let h = rect.bottom * 96 / dpi;
                let chart = detail_chart(w, h);
                if in_rect(mx, my, chart) {
                    let delta = ((wp >> 16) & 0xffff) as u16 as i16;
                    let (v0, v1) = a.detail_view;
                    let span = v1.saturating_sub(v0);
                    let frac = ((mx - chart.0) as f64 / chart.2.max(1) as f64).clamp(0.0, 1.0);
                    let anchor = v0 as f64 + frac * span as f64;
                    let new_span = if delta > 0 {
                        (span as f64 * 0.65).round() as usize
                    } else {
                        (span as f64 * 1.5).round() as usize
                    }
                    .clamp(MIN_ZOOM_MINUTES, 1440);
                    if new_span != span {
                        let mut ns = (anchor - frac * new_span as f64).round() as isize;
                        ns = ns.clamp(0, (1440 - new_span) as isize);
                        a.detail_view = (ns as usize, ns as usize + new_span);
                        a.detail_selection = None;
                        a.detail_hover = None;
                        a.refresh();
                        layout(hwnd, a);
                        InvalidateRect(hwnd, null(), 0);
                        return 0;
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_LBUTTONDOWN if !ptr.is_null() => {
            let a = &mut *ptr;
            if a.view == View::History && a.history_day.is_some() {
                let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
                let (mx, my) = mouse_logical(lp, dpi);
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = rect.right * 96 / dpi;
                let h = rect.bottom * 96 / dpi;
                let chart = detail_chart(w, h);
                let span = a.detail_view.1.saturating_sub(a.detail_view.0);
                if span > MIN_ZOOM_MINUTES && in_rect(mx, my, chart) {
                    let minute = chart_x_to_minute(mx, chart, a.detail_view);
                    a.detail_drag_from = Some(minute);
                    a.detail_drag_origin_x = mx;
                    a.detail_dragging = false;
                    a.detail_selection = Some((minute, minute));
                    a.detail_hover = None;
                    SetCapture(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_MOUSEMOVE if !ptr.is_null() => {
            let a = &mut *ptr;
            let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
            let (mx, my) = mouse_logical(lp, dpi);
            let mut rect = zeroed();
            GetClientRect(hwnd, &mut rect);
            let w = rect.right * 96 / dpi;
            let h = rect.bottom * 96 / dpi;
            let mut tracking = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut tracking);

            if a.view == View::History && a.history_day.is_some() {
                let chart = detail_chart(w, h);
                if let Some(origin) = a.detail_drag_from {
                    if (mx - a.detail_drag_origin_x).abs() >= 3 {
                        a.detail_dragging = true;
                    }
                    if a.detail_dragging {
                        let current = chart_x_to_minute(mx, chart, a.detail_view);
                        a.detail_selection = Some((origin.min(current), origin.max(current)));
                        a.detail_hover = None;
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0;
                }
                if in_rect(mx, my, chart) {
                    let hover = hovered_series_index(a, mx, chart);
                    if a.detail_hover != hover {
                        a.detail_hover = hover;
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0;
                }
                if a.detail_hover.take().is_some() {
                    InvalidateRect(hwnd, null(), 0);
                }
            } else if a.view == View::Live {
                let chart = live_chart(w, h, a.snap.gpus.len());
                if in_rect(mx, my, chart) && !a.trend.is_empty() {
                    let idx = ((mx - chart.0) as f64 / chart.2.max(1) as f64
                        * a.trend.len() as f64)
                        .floor() as isize;
                    let hover = Some(idx.clamp(0, a.trend.len() as isize - 1) as usize);
                    if a.live_hover != hover {
                        a.live_hover = hover;
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0;
                }
                if a.live_hover.take().is_some() {
                    InvalidateRect(hwnd, null(), 0);
                }
            } else if a.view == View::History && a.history_day.is_none() {
                let bar_rect = history_bar_chart(w);
                let new_bar = if in_rect(mx, my, bar_rect) && a.range > 0 {
                    let idx = ((mx - bar_rect.0) as f64 / bar_rect.2.max(1) as f64
                        * a.range as f64)
                        .floor() as isize;
                    Some(idx.clamp(0, a.range as isize - 1) as usize)
                } else {
                    None
                };
                let (_, body_top, visible) = history_table_layout(h);
                let pages = (a.range as usize).div_ceil(visible);
                let page = a.page.min(pages - 1);
                let new_row = if mx >= 24 && mx <= w - 24 && my >= body_top {
                    let row = ((my - body_top) / 28) as usize;
                    let remaining = a.range as usize - page * visible;
                    (row < visible && row < remaining).then(|| {
                        let day = a.end - Days::new((page * visible + row) as u64);
                        a.days.get(&day).is_some().then_some(row)
                    }).flatten()
                } else {
                    None
                };
                if a.history_bar_hover != new_bar || a.history_row_hover != new_row {
                    a.history_bar_hover = new_bar;
                    a.history_row_hover = new_row;
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_MOUSELEAVE if !ptr.is_null() => {
            let a = &mut *ptr;
            let dirty = a.detail_hover.take().is_some()
                | a.live_hover.take().is_some()
                | a.history_bar_hover.take().is_some()
                | a.history_row_hover.take().is_some()
                | a.hover_btn.take().is_some();
            if dirty {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CAPTURECHANGED if !ptr.is_null() => {
            let a = &mut *ptr;
            if a.detail_drag_from.take().is_some() {
                a.detail_dragging = false;
                a.detail_selection = None;
                a.detail_hover = None;
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONUP if !ptr.is_null() => {
            let a = &mut *ptr;
            if let Some(origin) = a.detail_drag_from.take() {
                let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
                let (mx, _) = mouse_logical(lp, dpi);
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = rect.right * 96 / dpi;
                let h = rect.bottom * 96 / dpi;
                let chart = detail_chart(w, h);
                let moved = std::mem::take(&mut a.detail_dragging);
                if moved {
                    let end = chart_x_to_minute(mx, chart, a.detail_view);
                    a.detail_selection = Some(normalized_selection(origin, end));
                } else {
                    a.detail_selection = None;
                }
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                a.detail_hover = None;
                layout(hwnd, a);
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            if a.view == View::History && a.history_day.is_none() {
                let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
                let (mx, my) = mouse_logical(lp, dpi);
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = rect.right * 96 / dpi;
                let h = rect.bottom * 96 / dpi;
                // Click on daily bar chart
                let bar_rect = history_bar_chart(w);
                if in_rect(mx, my, bar_rect) && a.range > 0 {
                    let idx = ((mx - bar_rect.0) as f64 / bar_rect.2.max(1) as f64
                        * a.range as f64)
                        .floor() as isize;
                    if idx >= 0 && idx < a.range as isize {
                        let day = a.first() + Days::new(idx as u64);
                        if a.days.get(&day).is_some() {
                            a.history_bar_hover = None;
                            a.history_row_hover = None;
                            a.open_day(day);
                            layout(hwnd, a);
                            InvalidateRect(hwnd, null(), 0);
                            return 0;
                        }
                    }
                }
                // Click on table row
                let (_, body_top, visible) = history_table_layout(h);
                let pages = (a.range as usize).div_ceil(visible);
                let page = a.page.min(pages - 1);
                let row = ((my - body_top) / 28) as usize;
                if mx >= 24 && mx <= w - 24 && my >= body_top && row < visible {
                    let remaining = a.range as usize - page * visible;
                    if row < remaining {
                        let day = a.end - Days::new((page * visible + row) as u64);
                        if a.days.get(&day).is_some() {
                            a.history_bar_hover = None;
                            a.history_row_hover = None;
                            a.open_day(day);
                            layout(hwnd, a);
                            InvalidateRect(hwnd, null(), 0);
                            return 0;
                        }
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_ERASEBKGND => 1,
        WM_PAINT if !ptr.is_null() => {
            paint(hwnd, &mut *ptr);
            0
        }
        TRAY => {
            match lp as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    if !ptr.is_null() {
                        (*ptr).refresh();
                    }
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                    if !ptr.is_null() {
                        layout(hwnd, &mut *ptr);
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                WM_RBUTTONUP if !ptr.is_null() => tray_menu(hwnd, &mut *ptr),
                _ => {}
            }
            0
        }
        WM_QUERYENDSESSION => {
            if !ptr.is_null() {
                (*ptr).energy.save();
            }
            1
        }
        WM_CLOSE if !ptr.is_null() => {
            let a = &mut *ptr;
            if a.tray && a.settings.close_to_tray {
                a.energy.save();
                ShowWindow(hwnd, SW_HIDE);
            } else {
                a.energy.save();
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, SAMPLE);
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let mut a = Box::from_raw(ptr);
                a.energy.save();
                if a.mini_hwnd != 0 {
                    mini_bar::destroy(a.mini_hwnd);
                    a.mini_hwnd = 0;
                }
                if a.tray {
                    tray(hwnd, &mut a, NIM_DELETE);
                }
                if a.tray_icon != 0 {
                    DestroyIcon(a.tray_icon);
                }
                a.fonts.clear();
                if a.edit_bg != 0 {
                    DeleteObject(a.edit_bg);
                }
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = wide(CLASS);
        let mutex = CreateMutexW(
            null(),
            0,
            wide("Local\\RustPowerMonitorDashboardV3").as_ptr(),
        );
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let existing = FindWindowW(class.as_ptr(), null());
            if existing != 0 {
                ShowWindow(existing, SW_RESTORE);
                SetForegroundWindow(existing);
            }
            if mutex != 0 {
                CloseHandle(mutex);
            }
            return;
        }
        let instance = GetModuleHandleW(null());
        let mut gdiplus = 0;
        let gdiplus_input = GdiplusStartupInput {
            GdiplusVersion: 1,
            SuppressExternalCodecs: 1,
            ..zeroed()
        };
        let gdiplus_started = GdiplusStartup(&mut gdiplus, &gdiplus_input, null_mut()) == 0;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: app_icon(instance, false),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: app_icon(instance, true),
        };
        if RegisterClassExW(&wc) != 0 {
            let dpi = (windows_sys::Win32::UI::HiDpi::GetDpiForSystem() as i32).max(96);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                wide("功率监控").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                scale(920, dpi),
                scale(680, dpi),
                0,
                0,
                instance,
                null(),
            );
            if hwnd != 0 {
                let app = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const App);
                let hidden = std::env::args().any(|a| a == "--hidden") || app.settings.start_hidden;
                if !hidden || !app.tray {
                    ShowWindow(hwnd, SW_SHOW);
                }
                let mut m: MSG = zeroed();
                while GetMessageW(&mut m, 0, 0, 0) > 0 {
                    if m.message == WM_KEYDOWN
                        && m.wParam == VK_ESCAPE as usize
                        && (m.hwnd == hwnd || IsChild(hwnd, m.hwnd) != 0)
                    {
                        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
                        if !ptr.is_null() {
                            let a = &mut *ptr;
                            if a.view == View::History && a.history_day.is_some() {
                                if a.detail_selection.take().is_some() {
                                    layout(hwnd, a);
                                    InvalidateRect(hwnd, null(), 0);
                                } else if a.detail_view != (0, 1440) {
                                    a.reset_view();
                                    layout(hwnd, a);
                                    InvalidateRect(hwnd, null(), 0);
                                } else {
                                    a.close_day();
                                    a.refresh();
                                    layout(hwnd, a);
                                    InvalidateRect(hwnd, null(), 0);
                                }
                                continue;
                            }
                        }
                    }
                    if m.message == WM_KEYDOWN
                        && m.wParam == VK_TAB as usize
                        && (m.hwnd == hwnd || IsChild(hwnd, m.hwnd) != 0)
                    {
                        let focus = GetFocus();
                        let next = GetNextDlgTabItem(
                            hwnd,
                            if focus == hwnd { 0 } else { focus },
                            (GetKeyState(VK_SHIFT as i32) < 0) as i32,
                        );
                        if next != 0 {
                            SetFocus(next);
                        }
                    } else {
                        TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
                }
            }
        }
        if gdiplus_started {
            GdiplusShutdown(gdiplus);
        }
        if mutex != 0 {
            CloseHandle(mutex);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_axis_scales_smoothly() {
        assert_eq!(nice_axis_max(5.0), 8.0);
        assert_eq!(nice_axis_max(21.2), 24.0);
        assert_eq!(nice_axis_max(39.4), 40.0);
        assert_eq!(nice_axis_max(55.6), 60.0);
        assert_eq!(nice_axis_max(125.0), 160.0);
        assert_eq!(nice_bar_max(0.048), 0.05);
        assert_eq!(nice_bar_max(0.45), 0.5);
        assert_eq!(nice_bar_max(1.3), 1.6);
    }

    #[test]
    fn nice_x_ticks_are_evenly_spaced() {
        assert_eq!(
            compute_nice_x_ticks(840, 850),
            vec![840, 842, 844, 846, 848, 850]
        );
        assert_eq!(
            compute_nice_x_ticks(0, 1440),
            vec![0, 240, 480, 720, 960, 1200, 1440]
        );
        assert_eq!(
            compute_nice_x_ticks(780, 840),
            vec![780, 790, 800, 810, 820, 830, 840]
        );
    }

    #[test]
    fn series_stats_computes_avg_min_max_and_kwh() {
        let data = vec![
            DetailPoint {
                offset: 0,
                total_w: Some(10.0),
                gpu_w: Some(2.0),
                ..Default::default()
            },
            DetailPoint {
                offset: 10,
                total_w: Some(20.0),
                gpu_w: Some(4.0),
                ..Default::default()
            },
            DetailPoint {
                offset: 20,
                ..Default::default()
            },
            DetailPoint {
                offset: 30,
                total_w: Some(30.0),
                ..Default::default()
            },
        ];
        let stats = compute_series_stats(&data, 10, 0, 40).unwrap();
        assert!((stats.avg_w - 20.0).abs() < 1e-6);
        assert_eq!(stats.min_w, 10.0);
        assert_eq!(stats.max_w, 30.0);
        assert_eq!(stats.gpu_avg_w, Some(3.0));
        assert!((stats.kwh - (60.0 * 10.0 / 3_600_000.0)).abs() < 1e-9);
        assert!(compute_series_stats(&data, 10, 20, 30).is_none());
    }
}
