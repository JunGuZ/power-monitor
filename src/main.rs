#![windows_subsystem = "windows"]

mod autostart;
mod sensors;
mod storage;

use chrono::{DateTime, Days, Local, NaiveDate, Utc};
use sensors::{ModelOverrides, PowerModelInputs, SensorHub, SensorSnapshot};
use std::{
    collections::BTreeMap,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    time::Instant,
};
use storage::{Day, EnergyState, Settings, DETAIL_STEP};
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
const BUTTON_COUNT: usize = 21;
const PRICE_EDIT: usize = 121;
const BASE_EDIT: usize = 122;
const CPU_EDIT: usize = 123;
const GPU_EDIT: usize = 124;
const EDIT_COUNT: usize = 4;
const EM_SETCUEBANNER: u32 = 0x1501;
const MIN_ZOOM_MINUTES: usize = 10;
const DETAIL_MINUTE_LIMIT: usize = 120;
const SHOW: usize = 201;
const EXIT: usize = 202;
const OPEN_SETTINGS: usize = 203;
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}
const BACK: COLORREF = rgb(241, 247, 255);
const WHITE: COLORREF = rgb(255, 255, 255);
const BORDER: COLORREF = rgb(214, 226, 242);
const BLUE: COLORREF = rgb(29, 86, 190);
const BLUE_SOFT: COLORREF = rgb(235, 243, 255);
const TINT: COLORREF = rgb(229, 239, 255);
const INK: COLORREF = rgb(20, 40, 72);
const MUTED: COLORREF = rgb(78, 99, 130);
const TEAL: COLORREF = rgb(12, 118, 111);
const WARN: COLORREF = rgb(157, 73, 22);
const DANGER: COLORREF = rgb(185, 48, 48);
const OK_GREEN: COLORREF = rgb(22, 130, 86);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn fmt_metric(value: Option<f64>, unit: &str) -> String {
    value.map_or_else(|| "—".to_string(), |v| format!("{v:.1} {unit}"))
}

type Trend = Vec<(i64, Option<f64>, Option<f64>)>;
type DetailSeries = Vec<(u32, Option<f64>, Option<f64>)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Live,
    History,
    Settings,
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
    for (j, color) in [rgb(39, 105, 225), TEAL].into_iter().enumerate() {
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
    let brush = CreateSolidBrush(WHITE);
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
        .fold(148, i32::max)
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
    s.panel(
        tx + 2,
        ty + 3,
        tip_w,
        tip_h,
        rgb(224, 233, 247),
        rgb(224, 233, 247),
        10,
    );
    s.panel(tx, ty, tip_w, tip_h, WHITE, rgb(166, 190, 228), 10);
    s.text((tx + 11, ty + 6, tip_w - 22, 18), header, s.sm, MUTED, DT_LEFT);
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

unsafe fn draw_switch(d: &DRAWITEMSTRUCT, on: bool, pressed: bool, dpi: i32, font: isize) {
    let r = d.rcItem;
    let white = CreateSolidBrush(WHITE);
    FillRect(d.hDC, &r, white);
    DeleteObject(white);
    let mut text = [0u16; 32];
    GetWindowTextW(d.hwndItem, text.as_mut_ptr(), text.len() as i32);
    let px = |value: i32| scale(value, dpi) as f32;
    let track_w = px(44);
    let track_h = px(24);
    let track_x = r.right as f32 - track_w - px(4);
    let track_y = (r.top + r.bottom) as f32 / 2.0 - track_h / 2.0;
    let old_font = SelectObject(d.hDC, font);
    SetBkMode(d.hDC, TRANSPARENT as i32);
    SetTextColor(d.hDC, if on { BLUE } else { MUTED });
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
                rgb(25, 77, 174)
            } else {
                rgb(39, 100, 216)
            }
        } else if pressed {
            rgb(184, 199, 218)
        } else {
            rgb(204, 217, 233)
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
                rgb_alpha(rgb(177, 193, 214), 190),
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
        if GdipCreateSolidFill(rgb_alpha(rgb(18, 41, 82), 42), &mut shadow) == 0 {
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
                rgb_alpha(rgb(67, 126, 232), 165),
                (dpi as f32 / 72.0).max(1.0),
            );
        }
        GdipDeleteGraphics(graphics);
    }
}

unsafe fn draw_zoom_button(d: &DRAWITEMSTRUCT, dpi: i32, font: isize) {
    let r = d.rcItem;
    let pressed = d.itemState & ODS_SELECTED != 0;
    let brush = CreateSolidBrush(if pressed { rgb(220, 234, 255) } else { WHITE });
    let pen = CreatePen(PS_SOLID as i32, 1, rgb(102, 153, 235));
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
    SetTextColor(d.hDC, BLUE);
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
    let icon_pen = CreatePen(PS_SOLID as i32, scale(2, dpi).max(1), BLUE);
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
    for &(offset, total, gpu) in series {
        if offset < start_sec || offset >= end_sec {
            continue;
        }
        if let Some(w) = total {
            count += 1;
            sum_w += w;
            min_w = min_w.min(w);
            max_w = max_w.max(w);
        }
        if let Some(g) = gpu {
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
    let first = a.detail_data[0].0 as f64;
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
    live_hover: Option<usize>,
    history_bar_hover: Option<usize>,
    history_row_hover: Option<usize>,
    hover_btn: Option<usize>,
    today: NaiveDate,
    end: NaiveDate,
    range: i64,
    view: View,
    page: usize,
    ticks: u64,
    last: (Instant, DateTime<Utc>),
    tray: bool,
    controls: [HWND; BUTTON_COUNT],
    edits: [HWND; EDIT_COUNT],
    fonts: FontCache,
    edit_bg: isize,
    query_error: Option<String>,
    settings: Settings,
    auto_start: bool,
    settings_notice: Option<String>,
    settings_notice_ok: bool,
}

impl App {
    fn new() -> Self {
        let mut sensor = SensorHub::new();
        let today = Local::now().date_naive();
        let energy = EnergyState::load();
        let mut settings_notice = None;
        let settings = match energy.load_settings() {
            Ok(settings) => settings,
            Err(error) => {
                settings_notice = Some(format!("读取界面设置失败：{error}"));
                Settings::default()
            }
        };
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
            live_hover: None,
            history_bar_hover: None,
            history_row_hover: None,
            hover_btn: None,
            today,
            end: today,
            range: 7,
            view: View::Live,
            page: 0,
            ticks: 0,
            last: (Instant::now(), Utc::now()),
            tray: false,
            controls: [0; BUTTON_COUNT],
            edits: [0; EDIT_COUNT],
            fonts: FontCache::empty(),
            edit_bg: 0,
            query_error: None,
            settings,
            auto_start,
            settings_notice,
            settings_notice_ok: false,
        };
        app.refresh();
        app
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
                .day_series(day, self.detail_view.0, self.detail_view.1, detailed)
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
        self.energy.record(
            self.last.1,
            current.1,
            (current.0 - self.last.0).as_secs_f64(),
            self.snap.total_w,
            self.snap.gpu_w,
            self.snap.battery_power,
        );
        self.last = current;
        self.snap = self.sensor.sample();
        self.ticks += 1;
        if self.ticks % 10 == 0 {
            self.energy.save();
        }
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
        self.panel(x, y, w, h, bg, BORDER, 16);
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
        self.panel(x, y, w, h, rgb(228, 236, 247), rgb(228, 236, 247), h);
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
    };
    let (w, h) = (width * 96 / dpi, height * 96 / dpi);
    SetBkMode(dc, TRANSPARENT as i32);
    let bg = CreateSolidBrush(BACK);
    FillRect(dc, &client, bg);
    DeleteObject(bg);

    // Compact unified top header bar
    s.text((24, 14, 112, 34), "功率监控", s.title, INK, DT_LEFT);
    let (status_text, status_color, status_bg) = if app.snap.battery_power {
        ("● 电池实测", OK_GREEN, rgb(225, 245, 236))
    } else {
        match app.snap.on_battery {
            Some(true) => ("● 电池估算", WARN, rgb(252, 238, 224)),
            Some(false) if app.snap.model_inputs.laptop => ("● 交流估算 · 笔记本", BLUE, TINT),
            Some(false) => ("● 交流估算 · 台式机", BLUE, TINT),
            None => ("● 模型估算", BLUE, TINT),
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
        || "本地 SQLite · 仅统计程序运行期间 · 非插座电量".to_string(),
        |e| format!("SQLite 读写异常 · {e}"),
    );
    s.text(
        (24, h - 28, w - 48, 18),
        &footer,
        s.sm,
        if error.is_some() { WARN } else { MUTED },
        DT_LEFT,
    );
    BitBlt(dest, 0, 0, width, height, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

unsafe fn live(s: &Surface, a: &App, w: i32, h: i32) {
    let x = 24;
    let content = w - 48;
    let card = (content - 24) / 3;
    let day = a.day();
    let price = a.settings.effective_price();
    let total_kwh = day.kwh + day.legacy_kwh;
    let has_today = day.seconds > 0.0 || day.legacy_kwh > 0.0;
    let source = if a.snap.battery_power {
        "电池放电实测"
    } else {
        match a.snap.on_battery {
            Some(true) => "电池读数不可用 · 模型估算",
            Some(false) if a.snap.model_inputs.laptop => "交流供电 · 笔记本估算",
            Some(false) => "交流供电 · 台式机估算",
            None => "模型估算 · 非墙插实测",
        }
    };
    let energy_note = if let Some(cost) = has_today.then(|| fmt_cost(total_kwh, price)).flatten() {
        format!("≈ {cost} · 含估算，详见历史")
    } else {
        "度 · 含估算，详见历史".to_string()
    };

    // Card 0: Power
    s.card(x, 66, card, 104, TINT);
    s.text((x + 14, 74, card - 28, 22), "当前整机功率", s.md, MUTED, DT_LEFT);
    let pw = format!("{:.1}", a.snap.total_w);
    let pw_w = s.measure_width(&pw, s.value);
    s.text((x + 14, 96, pw_w + 6, 40), &pw, s.value, BLUE, DT_LEFT);
    s.text((x + 18 + pw_w, 108, 36, 24), "W", s.unit, BLUE, DT_LEFT);
    s.text((x + 14, 140, card - 28, 20), source, s.sm, MUTED, DT_LEFT);

    // Card 1: Today energy (consistent inline kWh unit)
    let c1 = x + card + 12;
    s.card(c1, 66, card, 104, WHITE);
    s.text((c1 + 14, 74, card - 28, 22), "今日记录用电", s.md, MUTED, DT_LEFT);
    if has_today {
        let ev = format!("{total_kwh:.4}");
        let ev_w = s.measure_width(&ev, s.value);
        s.text((c1 + 14, 96, ev_w + 6, 40), &ev, s.value, INK, DT_LEFT);
        s.text((c1 + 18 + ev_w, 108, 48, 24), "kWh", s.unit, MUTED, DT_LEFT);
    } else {
        s.text((c1 + 14, 96, card - 28, 40), "—", s.value, INK, DT_LEFT);
    }
    s.text((c1 + 14, 140, card - 28, 20), &energy_note, s.sm, MUTED, DT_LEFT);

    // Card 2: CPU usage + subtle bar
    let c2 = x + 2 * (card + 12);
    s.card(c2, 66, card, 104, WHITE);
    s.text((c2 + 14, 74, card - 28, 22), "CPU 使用率", s.md, MUTED, DT_LEFT);
    if let Some(cpu) = a.snap.cpu_pct {
        let cv = format!("{cpu:.1}");
        let cv_w = s.measure_width(&cv, s.value);
        s.text((c2 + 14, 96, cv_w + 6, 40), &cv, s.value, INK, DT_LEFT);
        s.text((c2 + 18 + cv_w, 108, 28, 24), "%", s.unit, MUTED, DT_LEFT);
        let bar_color = if cpu >= 85.0 {
            DANGER
        } else if cpu >= 65.0 {
            WARN
        } else {
            rgb(54, 118, 228)
        };
        s.progress_bar(c2 + 14, 159, card - 28, 4, cpu / 100.0, bar_color);
    } else {
        s.text((c2 + 14, 96, card - 28, 40), "—", s.value, INK, DT_LEFT);
    }
    s.text(
        (c2 + 14, 138, card - 28, 20),
        "Windows 系统计时",
        s.sm,
        MUTED,
        DT_LEFT,
    );

    // GPU card
    let top = 182;
    let gpu_h = live_gpu_height(a.snap.gpus.len());
    s.card(x, top, content, gpu_h, WHITE);
    s.text((x + 14, top + 8, 120, 24), "图形适配器", s.md, INK, DT_LEFT);
    if a.snap.gpus.is_empty() {
        s.text(
            (x + 14, top + 34, content - 28, 24),
            "未检测到硬件图形适配器",
            s.sm,
            MUTED,
            DT_LEFT,
        );
    } else {
        let info = format!("共 {} 块 · — 表示未提供读数", a.snap.gpus.len());
        s.text(
            (
                x + 116,
                top + 8,
                content - 130 - if a.snap.gpus.len() > 2 { 132 } else { 0 },
                24,
            ),
            &info,
            s.sm,
            MUTED,
            DT_LEFT,
        );
        let name_w = content - 265;
        for (i, label) in ["负载", "功率", "温度"].iter().enumerate() {
            s.text(
                (x + name_w + 18 + i as i32 * 78, top + 32, 74, 20),
                label,
                s.sm,
                MUTED,
                DT_RIGHT,
            );
        }
        let page = a.page.min((a.snap.gpus.len() - 1) / 2);
        for (i, gpu) in a.snap.gpus.iter().skip(page * 2).take(2).enumerate() {
            let yy = top + 53 + i as i32 * 28;
            s.line(x + 14, yy, x + content - 14, yy, BORDER);
            s.text((x + 14, yy + 1, name_w, 26), &gpu.name, s.md, INK, DT_LEFT);
            for (j, (m, u)) in [(gpu.usage_pct, "%"), (gpu.power_w, "W"), (gpu.temp_c, "°C")]
                .into_iter()
                .enumerate()
            {
                let color = if j == 2 {
                    match m {
                        Some(t) if t >= 85.0 => DANGER,
                        Some(t) if t >= 75.0 => WARN,
                        _ => INK,
                    }
                } else if m.is_none() {
                    MUTED
                } else {
                    INK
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
    s.card(x, y, content, h - y - 36, WHITE);
    s.text(
        (x + 14, y + 8, 170, 24),
        "近 10 分钟功率趋势",
        s.md,
        INK,
        DT_LEFT,
    );
    s.text(
        (x + 14, y + 31, 240, 18),
        "每 10 秒平均功率 · 悬停查看读数",
        s.sm,
        MUTED,
        DT_LEFT,
    );
    let has_gpu = a.trend.iter().any(|p| p.2.is_some());
    if has_gpu {
        s.text(
            (x + content - 228, y + 10, 92, 22),
            "●  整机功率",
            s.sm,
            BLUE,
            DT_LEFT,
        );
        s.text(
            (x + content - 128, y + 10, 114, 22),
            "●  显卡功率合计",
            s.sm,
            TEAL,
            DT_LEFT,
        );
    } else {
        s.text(
            (x + content - 108, y + 10, 94, 22),
            "●  整机功率",
            s.sm,
            BLUE,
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
            s.line(chart.0, yy, chart.0 + chart.2, yy, BORDER);
        } else {
            draw_dashed_hline(s, chart.0, chart.0 + chart.2, yy, rgb(186, 202, 224), 190);
        }
        s.text(
            (x + 4, yy - 9, 44, 18),
            &format!("{:.0} W", max * (4 - i) as f64 / 4.0),
            s.sm,
            MUTED,
            DT_RIGHT,
        );
    }
    let has_data = a.trend.iter().any(|p| p.1.is_some());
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
            (chart.0, chart.1, chart.2, chart.3),
            "等待首批采样",
            s.sm,
            MUTED,
            DT_CENTER,
        );
    }
    for (i, label) in [
        "10 分钟前",
        "8 分钟前",
        "6 分钟前",
        "4 分钟前",
        "2 分钟前",
        "现在",
    ]
    .into_iter()
    .enumerate()
    {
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
        s.text((left, baseline + 6, 80, 18), label, s.sm, MUTED, align);
    }

    if let Some(index) = a.live_hover {
        if let Some(&(slot_ts, total, gpu)) = a.trend.get(index) {
            let hx = chart.0 + ((2 * index as i32 + 1) * chart.2) / (2 * a.trend.len().max(1) as i32);
            s.line(hx, chart.1, hx, baseline, rgb(143, 169, 208));
            let mut anchor_y = chart.1 + chart.3 / 2;
            if let Some(val) = total {
                let yy = baseline - (chart.3 as f64 * (val / max).clamp(0.0, 1.0)).round() as i32;
                draw_hover_marker(s, hx, yy, BLUE);
                anchor_y = yy;
            }
            if let Some(val) = gpu {
                let yy = baseline - (chart.3 as f64 * (val / max).clamp(0.0, 1.0)).round() as i32;
                draw_hover_marker(s, hx, yy, TEAL);
            }
            let header = DateTime::from_timestamp(slot_ts, 0)
                .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S").to_string())
                .unwrap_or_else(|| "—".to_string());
            let mut rows = Vec::new();
            if let Some(val) = total {
                rows.push((BLUE, format!("●  整机  {val:.1} W")));
            }
            if let Some(val) = gpu {
                rows.push((TEAL, format!("●  显卡  {val:.1} W")));
            }
            if rows.is_empty() {
                rows.push((MUTED, "该时刻无采样".to_string()));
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
    s.card(x, 66, cw, 76, TINT);
    s.text((x + 16, 73, cw - 32, 20), &period, s.md, MUTED, DT_LEFT);
    let total = if recorded != 0 {
        format!("{sum:.4}")
    } else {
        "—".to_string()
    };
    let tv_w = s.measure_width(&total, s.value);
    s.text((x + 16, 95, tv_w + 6, 38), &total, s.value, BLUE, DT_LEFT);
    if recorded != 0 {
        s.text((x + 20 + tv_w, 106, 48, 22), "kWh", s.unit, BLUE, DT_LEFT);
    }
    let right_note = if let Some(cost) = (recorded != 0).then(|| fmt_cost(sum, price)).flatten() {
        format!("区间累计 · 有记录 {recorded} / {} 天 · 估算电费 {cost}", a.range)
    } else {
        format!("区间累计 · 有记录 {recorded} / {} 天", a.range)
    };
    s.text(
        (x + 240, 106, cw - 256, 24),
        &right_note,
        s.sm,
        MUTED,
        DT_RIGHT,
    );

    // Daily kWh stacked bar chart card
    s.card(x, 192, cw, 136, WHITE);
    s.text((x + 14, 199, 140, 20), "每日用电分布", s.md, INK, DT_LEFT);
    if has_battery {
        s.text(
            (x + cw - 196, 200, 82, 18),
            "●  电池实测",
            s.sm,
            TEAL,
            DT_RIGHT,
        );
        s.text(
            (x + cw - 108, 200, 94, 18),
            "●  估算/其他",
            s.sm,
            rgb(47, 114, 224),
            DT_RIGHT,
        );
    } else {
        s.text(
            (x + cw - 120, 200, 106, 18),
            "●  每日用电量",
            s.sm,
            rgb(47, 114, 224),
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
            s.line(bar_rect.0, yy, bar_rect.0 + bar_rect.2, yy, BORDER);
        } else {
            draw_dashed_hline(
                s,
                bar_rect.0,
                bar_rect.0 + bar_rect.2,
                yy,
                rgb(186, 202, 224),
                190,
            );
        }
        let lbl = bar_max * (2 - i) as f64 / 2.0;
        let lbl_text = if bar_max < 0.2 {
            format!("{lbl:.2}")
        } else if bar_max < 2.0 {
            format!("{lbl:.1}")
        } else {
            format!("{lbl:.0}")
        };
        s.text(
            (x + 6, yy - 8, 40, 16),
            &lbl_text,
            s.sm,
            MUTED,
            DT_RIGHT,
        );
    }
    if recorded == 0 {
        s.text(
            bar_rect,
            "此日期区间暂无用电记录",
            s.sm,
            MUTED,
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
                    rgb(238, 244, 255),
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
                    let est_color = if hovered {
                        rgb(22, 74, 174)
                    } else {
                        rgb(47, 114, 224)
                    };
                    s.panel(bx, bar_base - total_h, bw, total_h, est_color, est_color, r);
                }
                if batt_h > 0 {
                    let batt_color = if hovered {
                        rgb(8, 96, 90)
                    } else {
                        TEAL
                    };
                    s.panel(bx, bar_base - batt_h, bw, batt_h, batt_color, batt_color, r.min(batt_h));
                }
            }
            if i % label_step == 0 || i == count - 1 {
                let lbl = day.format("%m-%d").to_string();
                s.text((cx - 24, bar_base + 4, 48, 16), &lbl, s.sm, MUTED, DT_CENTER);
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
                    tip_rows.push((BLUE, format!("●  合计  {t:.4} kWh")));
                    if let Some(cost) = fmt_cost(t, price) {
                        tip_rows.push((MUTED, format!("    电费  ≈ {cost}")));
                    }
                    if d.battery_kwh > 0.0 {
                        tip_rows.push((TEAL, format!("●  电池  {:.4} kWh", d.battery_kwh)));
                    }
                    if d.seconds > 0.0 {
                        tip_rows.push((MUTED, format!("    峰值  {:.1} W", d.peak_w)));
                    }
                } else {
                    tip_rows.push((MUTED, "当天无记录".to_string()));
                }
                draw_tooltip(s, bar_rect, cx, bar_base - 20, &header, &tip_rows);
            }
        }
    }

    // History table card
    let (table_top, body_top, visible) = history_table_layout(h);
    s.card(x, table_top, cw, h - table_top - 36, WHITE);
    if recorded == 0 {
        s.text(
            (x + 12, table_top, cw - 24, h - table_top - 36),
            "此日期区间暂无用电记录",
            s.md,
            MUTED,
            DT_CENTER,
        );
        return;
    }
    let pages = (a.range as usize).div_ceil(visible);
    let page = a.page.min(pages - 1);
    let show_cost = price.is_some();
    let cols: Vec<(i32, i32, &str, u32)> = if show_cost {
        vec![
            (x + 14, cw * 17 / 100, "日期", DT_LEFT),
            (x + 14 + cw * 17 / 100, cw * 15 / 100, "合计 kWh", DT_RIGHT),
            (x + 14 + cw * 32 / 100, cw * 15 / 100, "电池实测 kWh", DT_RIGHT),
            (x + 14 + cw * 47 / 100, cw * 12 / 100, "峰值 W", DT_RIGHT),
            (x + 14 + cw * 59 / 100, cw * 16 / 100, "记录时长", DT_RIGHT),
            (x + 14 + cw * 75 / 100, cw * 13 / 100, "估算电费", DT_RIGHT),
        ]
    } else {
        vec![
            (x + 14, cw * 22 / 100, "日期", DT_LEFT),
            (x + 14 + cw * 22 / 100, cw * 17 / 100, "合计 kWh", DT_RIGHT),
            (x + 14 + cw * 39 / 100, cw * 17 / 100, "电池实测 kWh", DT_RIGHT),
            (x + 14 + cw * 56 / 100, cw * 14 / 100, "峰值 W", DT_RIGHT),
            (x + 14 + cw * 70 / 100, cw * 18 / 100, "记录时长", DT_RIGHT),
        ]
    };
    for &(cx, col_w, label, align) in &cols {
        s.text((cx, table_top + 6, col_w, 22), label, s.sm, MUTED, align);
    }
    let row_h = 28;
    for i in 0..visible.min(a.range as usize - page * visible) {
        let at = a.end - Days::new((page * visible + i) as u64);
        let d = a.days.get(&at);
        let yy = body_top + i as i32 * row_h;
        if d.is_some() && a.history_row_hover == Some(i) {
            s.fill_rect(x + 6, yy + 1, cw - 12, row_h - 1, rgb(242, 247, 255));
        }
        s.line(x + 12, yy, x + cw - 12, yy, BORDER);
        let secs = d.map_or(0, |d| d.seconds.round() as u64);
        let mut items = vec![
            format!(
                "{}{}",
                at.format("%m-%d"),
                if d.is_some_and(|d| d.legacy_kwh > 0.0) {
                    " · 旧版"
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
                if d.is_some() { INK } else { MUTED },
                align,
            );
        }
        if d.is_some() {
            s.text(
                (x + cw - 56, yy + 1, 44, row_h - 2),
                "查看 ›",
                s.sm,
                BLUE,
                DT_RIGHT,
            );
        }
    }
    s.text(
        (
            x + 14,
            h - 62,
            cw - 28 - if pages > 1 { 132 } else { 0 },
            22,
        ),
        &format!(
            "第 {} / {} 页 · 峰值含估算 · 点击柱体或行查看当日详情",
            page + 1,
            pages
        ),
        s.sm,
        MUTED,
        DT_LEFT,
    );
}

unsafe fn history_detail(s: &Surface, a: &App, w: i32, h: i32) {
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

    // Determine stats range: active selection takes priority, else zoomed view
    let stats_range = if let Some((from, to)) = a.detail_selection {
        let low = from.min(to).min(1440) as u32 * 60;
        let high = from.max(to).min(1440) as u32 * 60;
        (high > low).then_some((
            format!("选区 {}–{}", format_clock(low, false), format_clock(high, false)),
            low,
            high,
        ))
    } else if view != (0, 1440) {
        Some((
            format!(
                "当前窗口 {}–{}",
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
    s.card(x, 66, cw, 84, TINT);
    s.text(
        (x + 16, 73, cw / 2, 20),
        &format!("{} · 历史功率趋势", day.format("%Y.%m.%d")),
        s.md,
        MUTED,
        DT_LEFT,
    );
    let secs = record.seconds.round() as u64;
    let duration = format_duration(secs);
    let day_meta = if record.seconds > 0.0 {
        let base = format!("全天记录 {duration} · 峰值 {:.1} W", record.peak_w);
        if let Some(cost) = fmt_cost(total_day, price) {
            format!("{base} · 估算电费 {cost}")
        } else {
            base
        }
    } else if record.legacy_kwh > 0.0 {
        "旧版记录仅保留日总用电".to_string()
    } else {
        "当天暂无记录".to_string()
    };
    s.text((x + cw / 2, 73, cw / 2 - 16, 20), &day_meta, s.sm, MUTED, DT_RIGHT);

    if has_day {
        let tv = format!("{total_day:.4}");
        let tv_w = s.measure_width(&tv, s.value);
        s.text((x + 16, 97, tv_w + 6, 40), &tv, s.value, BLUE, DT_LEFT);
        s.text((x + 20 + tv_w, 108, 48, 22), "kWh", s.unit, BLUE, DT_LEFT);
    } else {
        s.text((x + 16, 97, 120, 40), "—", s.value, BLUE, DT_LEFT);
    }

    if let (Some((label, _, _)), Some(st)) = (&stats_range, window_stats) {
        let summary = if let Some(gpu_avg) = st.gpu_avg_w {
            format!(
                "{label}：均值 {:.1} W · 最低 {:.1} · 峰值 {:.1} · 显卡均值 {:.1} W · 约 {:.4} kWh",
                st.avg_w, st.min_w, st.max_w, gpu_avg, st.kwh
            )
        } else {
            format!(
                "{label}：均值 {:.1} W · 最低 {:.1} · 峰值 {:.1} W · 约 {:.4} kWh",
                st.avg_w, st.min_w, st.max_w, st.kwh
            )
        };
        let pill_w = (s.measure_width(&summary, s.sm) + 18).min(cw - 210).max(160);
        let pill_x = x + cw - 16 - pill_w;
        s.panel(pill_x, 108, pill_w, 26, WHITE, rgb(186, 208, 240), 12);
        s.text(
            (pill_x + 9, 108, pill_w - 18, 26),
            &summary,
            s.sm,
            BLUE,
            DT_CENTER,
        );
    }

    // Action toolbar row (y = 160, h = 30) — ZOOM_SEL button sits cleanly here, never covering peaks!
    let resolution = if a.detail_step == DETAIL_STEP {
        "每 10 秒平均功率"
    } else {
        "每分钟平均功率"
    };
    let res_text = if let Some((from, to)) = a.detail_selection {
        let low = from.min(to).min(1440) as u32 * 60;
        let high = from.max(to).min(1440) as u32 * 60;
        format!(
            "{resolution} · 已选 {}–{}",
            format_clock(low, false),
            format_clock(high, false)
        )
    } else {
        resolution.to_string()
    };
    s.text(
        (x + 2, 160, (cw - 350).max(160), 30),
        &res_text,
        s.sm,
        if a.detail_selection.is_some() {
            BLUE
        } else {
            MUTED
        },
        DT_LEFT,
    );

    // Chart card (y = 200 .. h - 36)
    let has_data = a.detail_data.iter().any(|point| point.1.is_some());
    let has_gpu = a.detail_data.iter().any(|point| point.2.is_some());
    let raw_max = a
        .detail_data
        .iter()
        .flat_map(|(_, total, gpu)| total.iter().chain(gpu))
        .copied()
        .fold(10.0, f64::max);
    let max = nice_axis_max(raw_max);

    let y = 200;
    s.card(x, y, cw, h - y - 36, WHITE);
    s.text((x + 14, y + 8, 82, 24), "功率趋势", s.md, INK, DT_LEFT);
    s.text(
        (x + 90, y + 9, cw - 330, 22),
        "拖动选区放大 · 滚轮缩放 · 双击重置 · Esc 返回",
        s.sm,
        MUTED,
        DT_LEFT,
    );
    if has_gpu {
        s.text(
            (x + cw - 228, y + 9, 92, 22),
            "●  整机功率",
            s.sm,
            BLUE,
            DT_LEFT,
        );
        s.text(
            (x + cw - 128, y + 9, 114, 22),
            "●  显卡功率合计",
            s.sm,
            TEAL,
            DT_LEFT,
        );
    } else {
        s.text(
            (x + cw - 108, y + 9, 94, 22),
            "●  整机功率",
            s.sm,
            BLUE,
            DT_RIGHT,
        );
    }
    let chart = detail_chart(w, h);
    if chart.3 < 26 {
        return;
    }
    let baseline = chart.1 + chart.3;
    for i in 0..=4 {
        let yy = chart.1 + chart.3 * i / 4;
        if i == 4 {
            s.line(chart.0, yy, chart.0 + chart.2, yy, BORDER);
        } else {
            draw_dashed_hline(s, chart.0, chart.0 + chart.2, yy, rgb(186, 202, 224), 190);
        }
        s.text(
            (x + 4, yy - 9, 44, 18),
            &format!("{:.0} W", max * (4 - i) as f64 / 4.0),
            s.sm,
            MUTED,
            DT_RIGHT,
        );
    }
    if let Some((from, to)) = a.detail_selection {
        let left = minute_to_chart_x(from.min(to), chart, view);
        let right = minute_to_chart_x(from.max(to), chart, view);
        if right > left {
            GdiFlush();
            let mut graphics = null_mut();
            if GdipCreateFromHDC(s.dc, &mut graphics) == 0 {
                let mut brush: *mut GpSolidFill = null_mut();
                if GdipCreateSolidFill(rgb_alpha(rgb(64, 126, 232), 30), &mut brush) == 0 {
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
            s.line(left, chart.1, left, baseline, rgb(121, 165, 237));
            s.line(right, chart.1, right, baseline, rgb(121, 165, 237));
        }
    }
    let chart_x_px = s.px(chart.0) as f32;
    let chart_w_px = (s.px(chart.0 + chart.2) - s.px(chart.0)) as f32;
    let points: Vec<_> = a
        .detail_data
        .iter()
        .filter_map(|&(offset, total, gpu)| {
            let seconds = offset as f64;
            (seconds >= start_sec && seconds < start_sec + span_sec).then(|| {
                (
                    chart_x_px + ((seconds - start_sec) / span_sec) as f32 * chart_w_px,
                    total,
                    gpu,
                )
            })
        })
        .collect();
    plot_xy_series(s, chart, &points, max, false);

    // Subtle dashed horizontal average reference line
    if let Some(avg_w) = window_stats.map(|st| st.avg_w).or(visible_avg) {
        if avg_w > 0.0 && avg_w <= max {
            let avg_y = baseline - (chart.3 as f64 * avg_w / max).round() as i32;
            draw_dashed_hline(s, chart.0, chart.0 + chart.2, avg_y, BLUE, 130);
            let lbl = format!("均值 {avg_w:.1} W");
            s.text(
                (chart.0 + chart.2 - 90, (avg_y - 16).max(chart.1), 88, 16),
                &lbl,
                s.sm,
                BLUE,
                DT_RIGHT,
            );
        }
    }

    if !has_data {
        let message = if record.legacy_kwh > 0.0 && view == (0, 1440) {
            "这天只有旧版日总量，暂无细分功率样本"
        } else {
            "当前时间范围暂无采样"
        };
        s.text(chart, message, s.sm, MUTED, DT_CENTER);
    }

    // Even nice X-axis ticks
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
        s.text((left, baseline + 6, 56, 18), &label, s.sm, MUTED, align);
    }

    if let Some(index) = a.detail_hover {
        if let Some(&(offset, total, gpu)) = a.detail_data.get(index) {
            let seconds = offset as f64;
            if seconds >= start_sec && seconds < start_sec + span_sec {
                let hx =
                    chart.0 + ((seconds - start_sec) / span_sec * chart.2 as f64).round() as i32;
                s.line(hx, chart.1, hx, baseline, rgb(143, 169, 208));
                let mut anchor_y = chart.1 + chart.3 / 2;
                if let Some(val) = total {
                    let yy = baseline - (chart.3 as f64 * (val / max).clamp(0.0, 1.0)).round() as i32;
                    draw_hover_marker(s, hx, yy, BLUE);
                    anchor_y = yy;
                }
                if let Some(val) = gpu {
                    let yy = baseline - (chart.3 as f64 * (val / max).clamp(0.0, 1.0)).round() as i32;
                    draw_hover_marker(s, hx, yy, TEAL);
                }
                let header = format_clock(offset, a.detail_step == DETAIL_STEP);
                let mut rows = Vec::new();
                if let Some(val) = total {
                    rows.push((BLUE, format!("●  整机  {val:.1} W")));
                }
                if let Some(val) = gpu {
                    let suffix = total
                        .filter(|&t| t > 0.0)
                        .map(|t| format!(" ({:.0}%)", (val / t * 100.0).clamp(0.0, 100.0)))
                        .unwrap_or_default();
                    rows.push((TEAL, format!("●  显卡  {val:.1} W{suffix}")));
                }
                if rows.is_empty() {
                    rows.push((MUTED, "该时刻无采样".to_string()));
                }
                draw_tooltip(s, chart, hx, anchor_y, &header, &rows);
            }
        }
    }
}

unsafe fn settings_page(s: &Surface, a: &App, w: i32, h: i32) {
    let x = 24;
    let cw = w - 48;

    // Card 1: Startup & Tray (y = 64, h = 172 -> bottom 236)
    s.card(x, 64, cw, 172, WHITE);
    s.text((x + 18, 71, cw - 200, 21), "启动与托盘", s.md, INK, DT_LEFT);
    s.text(
        (x + cw - 190, 72, 172, 19),
        "当前用户设置 · 立即生效",
        s.sm,
        MUTED,
        DT_RIGHT,
    );
    let rows = [
        ("开机自动启动", "登录 Windows 后自动在系统托盘运行，无需管理员权限。"),
        ("启动时隐藏到托盘", "手动打开程序时不弹出主窗口，点击托盘图标即可显示。"),
        (
            "关闭窗口时保留在托盘",
            "关闭按钮只隐藏窗口；完全退出请使用托盘菜单的「退出」。",
        ),
    ];
    for (i, (title, description)) in rows.iter().enumerate() {
        let top = 96 + i as i32 * 46;
        s.line(x + 14, top, x + cw - 14, top, BORDER);
        s.text((x + 18, top + 4, cw - 170, 20), title, s.md, INK, DT_LEFT);
        s.text(
            (x + 18, top + 24, cw - 170, 18),
            description,
            s.sm,
            MUTED,
            DT_LEFT,
        );
    }

    // Card 2: Electricity Price & Estimation Model (y = 246, h = 200 -> bottom 446)
    s.card(x, 246, cw, 200, WHITE);
    s.text(
        (x + 18, 253, 180, 22),
        "电价与估算模型",
        s.md,
        INK,
        DT_LEFT,
    );
    // Row 1: Electricity price (y = 282..326)
    s.line(x + 14, 282, x + cw - 14, 282, BORDER);
    s.text(
        (x + 18, 286, cw - 200, 19),
        "电价（元 / kWh）",
        s.md,
        INK,
        DT_LEFT,
    );
    s.text(
        (x + 18, 305, cw - 200, 17),
        "留空或填 0 表示不显示费用估算；支持小数。",
        s.sm,
        MUTED,
        DT_LEFT,
    );

    // Row 2: Form factor (y = 326..372)
    s.line(x + 14, 326, x + cw - 14, 326, BORDER);
    s.text((x + 18, 331, 240, 19), "设备形态", s.md, INK, DT_LEFT);
    s.text(
        (x + 18, 350, 280, 17),
        "用于估算默认功耗（自动按是否带电池判断）。",
        s.sm,
        MUTED,
        DT_LEFT,
    );

    // Row 3: Watts parameters (y = 372..446)
    s.line(x + 14, 372, x + cw - 14, 372, BORDER);
    s.text(
        (x + 18, 381, 200, 20),
        "交流估算参数（W）",
        s.md,
        INK,
        DT_LEFT,
    );
    let (def_base, def_cpu, def_gpu) = PowerModelInputs::defaults(a.snap.model_inputs.laptop);
    let model_note = format!(
        "当前生效：基础 {:.0} W · CPU 满载 {:.0} W · GPU 满载 {:.0} W（留空使用默认值 {:.0}/{:.0}/{:.0}）",
        a.snap.model_inputs.base_w,
        a.snap.model_inputs.cpu_load_w,
        a.snap.model_inputs.gpu_load_w,
        def_base,
        def_cpu,
        def_gpu
    );
    s.text(
        (x + 18, 419, cw - 36, 18),
        &model_note,
        s.sm,
        MUTED,
        DT_LEFT,
    );
    let field_start = x + cw - 18 - 3 * 136 + 8;
    for (i, label) in ["基础功耗", "CPU 满载", "GPU 满载"].iter().enumerate() {
        let fx = field_start + i as i32 * 136;
        s.text((fx - 60, 382, 56, 24), label, s.sm, MUTED, DT_RIGHT);
    }

    // Card 3: Data & Storage (y = 456, fits cleanly even at minimum client height ~611!)
    let storage_h = (h - 492).max(112);
    s.card(x, 456, cw, storage_h, WHITE);
    s.text((x + 18, 463, 160, 24), "数据与存储", s.md, INK, DT_LEFT);
    let directory = EnergyState::data_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "无法取得本机数据目录".to_string());
    s.text(
        (x + 18, 495, cw - 154, 19),
        &format!("本机数据库 · {directory}"),
        s.sm,
        MUTED,
        DT_LEFT,
    );
    s.text(
        (x + 18, 516, cw - 36, 19),
        "用电记录、曲线明细和界面设置均保存在本机，不会上传。",
        s.sm,
        MUTED,
        DT_LEFT,
    );
    let (notice, color) = a.settings_notice.as_ref().map_or_else(
        || ("开机自启也可以从托盘菜单快速切换。".to_string(), MUTED),
        |notice| {
            (
                notice.clone(),
                if a.settings_notice_ok {
                    OK_GREEN
                } else {
                    WARN
                },
            )
        },
    );
    s.text((x + 18, 537, cw - 36, 19), &notice, s.sm, color, DT_LEFT);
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
    let n = a.snap.gpus.len();
    let history = a.history();
    let settings = a.view == View::Settings;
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

    // Unified header nav tabs (no trailing ·)
    for (id, left, width, title) in [
        (LIVE, 148, 86, "实时总览"),
        (HISTORY, 242, 86, "用电历史"),
        (SETTINGS, 336, 70, "设置"),
    ] {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(title).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(left, dpi),
            scale(16, dpi),
            scale(width, dpi),
            scale(30, dpi),
            1,
        );
        ShowWindow(ctrl, SW_SHOW);
    }

    // History list filters (y = 152, h = 30)
    let filters = [
        (LAST_7, 24, 72, "7 天"),
        (LAST_30, 104, 76, "30 天"),
        (PREV, 188, 86, "上一周期"),
        (NEXT, 282, 86, "下一周期"),
    ];
    for (id, x, width, label) in filters {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(x, dpi),
            scale(152, dpi),
            scale(width, dpi),
            scale(30, dpi),
            1,
        );
        ShowWindow(ctrl, if history && !detail { SW_SHOW } else { SW_HIDE });
    }

    // History detail action toolbar (y = 160, h = 30) — outside chart plot!
    let ctrl = a.controls[RESET_VIEW - LIVE];
    SetWindowTextW(ctrl, wide("重置视图").as_ptr());
    SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
    let show_reset = detail && a.detail_view != (0, 1440);
    EnableWindow(ctrl, if show_reset { 1 } else { 0 });
    MoveWindow(
        ctrl,
        scale(w - 24 - 92 - 8 - 88, dpi),
        scale(160, dpi),
        scale(88, dpi),
        scale(30, dpi),
        1,
    );
    ShowWindow(ctrl, if show_reset { SW_SHOW } else { SW_HIDE });

    let zoom = a.controls[ZOOM_SEL - LIVE];
    SetWindowTextW(zoom, wide("放大到所选").as_ptr());
    SendMessageW(zoom, WM_SETFONT, btn_font as usize, 1);
    let mut show_zoom = false;
    if detail && !a.detail_dragging {
        if let Some((from, to)) = a.detail_selection {
            let (start, end) = normalized_selection(from, to);
            let current = a.detail_view.1.saturating_sub(a.detail_view.0);
            if end - start >= MIN_ZOOM_MINUTES && end - start < current {
                let width = 118;
                let right_limit = if show_reset {
                    w - 24 - 92 - 8 - 88 - 8
                } else {
                    w - 24 - 92 - 8
                };
                let bx = (right_limit - width).max(240);
                MoveWindow(
                    zoom,
                    scale(bx, dpi),
                    scale(160, dpi),
                    scale(width, dpi),
                    scale(30, dpi),
                    1,
                );
                show_zoom = true;
            }
        }
    }
    ShowWindow(zoom, if show_zoom { SW_SHOW } else { SW_HIDE });

    let ctrl = a.controls[BACK_LIST - LIVE];
    SetWindowTextW(ctrl, wide("返回列表").as_ptr());
    SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(
        ctrl,
        scale(w - 24 - 92, dpi),
        scale(160, dpi),
        scale(92, dpi),
        scale(30, dpi),
        1,
    );
    ShowWindow(ctrl, if detail { SW_SHOW } else { SW_HIDE });

    // Pagination buttons (GPU card in Live, table card in History list)
    let pagination = [
        (PAGE_PREV, w - 154, "上一页"),
        (PAGE_NEXT, w - 90, "下一页"),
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

    // Settings card 1 switches (y = 96 + i*46)
    let toggles = [
        (AUTO_START, a.auto_start, "已开启", "已关闭"),
        (START_HIDDEN, a.settings.start_hidden, "已开启", "已关闭"),
        (CLOSE_TRAY, a.settings.close_to_tray, "已开启", "已关闭"),
    ];
    for (i, (id, on, enabled, disabled)) in toggles.into_iter().enumerate() {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(if on { enabled } else { disabled }).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
        MoveWindow(
            ctrl,
            scale(w - 24 - 18 - 122, dpi),
            scale(96 + i as i32 * 46 + 9, dpi),
            scale(122, dpi),
            scale(28, dpi),
            1,
        );
        ShowWindow(ctrl, if settings { SW_SHOW } else { SW_HIDE });
    }

    // Settings card 2 controls: model save/reset, form factor pills, edits
    let save_ctrl = a.controls[MODEL_SAVE - LIVE];
    SetWindowTextW(save_ctrl, wide("应用参数").as_ptr());
    SendMessageW(save_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(
        save_ctrl,
        scale(w - 24 - 18 - 84, dpi),
        scale(251, dpi),
        scale(84, dpi),
        scale(25, dpi),
        1,
    );
    ShowWindow(save_ctrl, if settings { SW_SHOW } else { SW_HIDE });

    let reset_ctrl = a.controls[MODEL_RESET - LIVE];
    SetWindowTextW(reset_ctrl, wide("恢复默认").as_ptr());
    SendMessageW(reset_ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(
        reset_ctrl,
        scale(w - 24 - 18 - 84 - 8 - 84, dpi),
        scale(251, dpi),
        scale(84, dpi),
        scale(25, dpi),
        1,
    );
    ShowWindow(reset_ctrl, if settings { SW_SHOW } else { SW_HIDE });

    for (i, (id, label)) in [
        (FORM_AUTO, "自动"),
        (FORM_LAPTOP, "笔记本"),
        (FORM_DESKTOP, "台式机"),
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
            scale(335, dpi),
            scale(68, dpi),
            scale(27, dpi),
            1,
        );
        ShowWindow(ctrl, if settings { SW_SHOW } else { SW_HIDE });
    }

    // Native EDIT inputs
    let price_edit = a.edits[0];
    SendMessageW(price_edit, WM_SETFONT, edit_font as usize, 1);
    MoveWindow(
        price_edit,
        scale(w - 24 - 18 - 96, dpi),
        scale(291, dpi),
        scale(96, dpi),
        scale(25, dpi),
        1,
    );
    ShowWindow(price_edit, if settings { SW_SHOW } else { SW_HIDE });

    let field_start = 24 + (w - 48) - 18 - 3 * 136 + 8;
    for (i, edit) in a.edits[1..4].iter().enumerate() {
        SendMessageW(*edit, WM_SETFONT, edit_font as usize, 1);
        MoveWindow(
            *edit,
            scale(field_start + i as i32 * 136, dpi),
            scale(381, dpi),
            scale(68, dpi),
            scale(25, dpi),
            1,
        );
        ShowWindow(*edit, if settings { SW_SHOW } else { SW_HIDE });
    }

    // Settings card 3 button (y = 462)
    let ctrl = a.controls[OPEN_DATA - LIVE];
    SetWindowTextW(ctrl, wide("打开数据目录").as_ptr());
    SendMessageW(ctrl, WM_SETFONT, btn_font as usize, 1);
    MoveWindow(
        ctrl,
        scale(w - 24 - 18 - 116, dpi),
        scale(462, dpi),
        scale(116, dpi),
        scale(27, dpi),
        1,
    );
    ShowWindow(ctrl, if settings { SW_SHOW } else { SW_HIDE });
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
    nid.hIcon = app_icon(GetModuleHandleW(null()), true);
    let tip = wide(&format!(
        "功率监控 | {:.1} W ({}) | 今日 {:.4} kWh",
        a.snap.total_w,
        if a.snap.battery_power {
            "电池"
        } else {
            "估算"
        },
        a.day().kwh + a.day().legacy_kwh
    ));
    let len = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..len].copy_from_slice(&tip[..len]);
    let ok = Shell_NotifyIconW(action, &nid) != 0;
    if action == NIM_ADD {
        a.tray = ok;
    }
}

unsafe fn tray_menu(hwnd: HWND, a: &mut App) {
    let menu = CreatePopupMenu();
    AppendMenuW(
        menu,
        MF_STRING,
        SHOW as usize,
        wide("打开功率监控").as_ptr(),
    );
    AppendMenuW(
        menu,
        MF_STRING,
        OPEN_SETTINGS as usize,
        wide("设置").as_ptr(),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    let check = |on: bool| MF_STRING | if on { MF_CHECKED } else { 0 };
    AppendMenuW(
        menu,
        check(a.auto_start),
        AUTO_START as usize,
        wide("开机自动启动").as_ptr(),
    );
    AppendMenuW(
        menu,
        check(a.settings.start_hidden),
        START_HIDDEN as usize,
        wide("启动时隐藏到托盘").as_ptr(),
    );
    AppendMenuW(
        menu,
        check(a.settings.close_to_tray),
        CLOSE_TRAY as usize,
        wide("关闭窗口时保留在托盘").as_ptr(),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, EXIT as usize, wide("退出").as_ptr());
    let mut p: POINT = zeroed();
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let command = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY,
        p.x,
        p.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
    match command as usize {
        SHOW => {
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
            (*app).edit_bg = CreateSolidBrush(rgb(248, 251, 255));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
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
            let edit_placeholders = ["如 0.60", "自动", "自动", "自动"];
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
            SetTimer(hwnd, SAMPLE, 1000, None);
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
            SetTextColor(dc, INK);
            SetBkColor(dc, rgb(248, 251, 255));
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
                _ => None,
            };
            if let Some(on) = toggle {
                draw_switch(d, on, pressed, dpi, a.fonts.btn);
                return 1;
            }
            if id == ZOOM_SEL {
                draw_zoom_button(d, dpi, a.fonts.btn);
                return 1;
            }
            let solid_active = matches!(id, LIVE | HISTORY | SETTINGS | LAST_7 | LAST_30 | MODEL_SAVE) && selected;
            let bg_color = if solid_active {
                if pressed {
                    rgb(21, 70, 162)
                } else {
                    BLUE
                }
            } else if selected || pressed {
                TINT
            } else if hovered {
                BLUE_SOFT
            } else {
                WHITE
            };
            let border_color = if solid_active || selected {
                BLUE
            } else if hovered {
                rgb(154, 184, 228)
            } else {
                BORDER
            };
            let bg = CreateSolidBrush(bg_color);
            let pen = CreatePen(PS_SOLID as i32, 1, border_color);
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
                    MUTED
                } else if solid_active {
                    WHITE
                } else if selected {
                    BLUE
                } else {
                    INK
                },
            );
            let mut inside = r;
            DrawTextW(
                d.hDC,
                text.as_ptr(),
                -1,
                &mut inside,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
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
                if a.tray {
                    tray(hwnd, &mut a, NIM_DELETE);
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
            (0, Some(10.0), Some(2.0)),
            (10, Some(20.0), Some(4.0)),
            (20, None, None),
            (30, Some(30.0), None),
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
