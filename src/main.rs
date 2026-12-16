#![windows_subsystem = "windows"]

mod autostart;
mod sensors;
mod storage;

use chrono::{DateTime, Days, Local, NaiveDate, Utc};
use sensors::{SensorHub, SensorSnapshot};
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
    FillModeAlternate, GdipAddPathArc, GdipAddPathBezier, GdipAddPathLine, GdipClonePath,
    GdipClosePathFigure, GdipCreateFromHDC, GdipCreateLineBrushFromRect, GdipCreatePath,
    GdipCreatePen1, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath,
    GdipDeletePen, GdipDrawPath, GdipFillEllipse, GdipFillPath, GdipFillRectangle,
    GdipSetPenEndCap, GdipSetPenStartCap, GdipSetSmoothingMode, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, GpGraphics, GpPath, GpPen, GpSolidFill, LineCapRound,
    LinearGradientModeVertical, PointF, RectF, SmoothingModeAntiAlias8x8, UnitPixel, WrapModeTile,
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
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_SHIFT, VK_TAB,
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
const CONTROL_COUNT: usize = 16;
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
const TINT: COLORREF = rgb(229, 239, 255);
const INK: COLORREF = rgb(20, 40, 72);
const MUTED: COLORREF = rgb(78, 99, 130);
const TEAL: COLORREF = rgb(12, 118, 111);
const WARN: COLORREF = rgb(157, 73, 22);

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
    data: &[(i32, i32)],
    baseline: i32,
    color: COLORREF,
    mark_latest: bool,
) {
    if data.is_empty() {
        return;
    }
    let transform = |(x, y): (i32, i32)| PointF {
        X: s.px(x) as f32,
        Y: s.px(y) as f32,
    };
    let mut curve: *mut GpPath = null_mut();
    if GdipCreatePath(FillModeAlternate, &mut curve) != 0 || curve.is_null() {
        return;
    }
    let first = transform(data[0]);
    let last = transform(*data.last().unwrap());
    let points: Vec<_> = data.iter().copied().map(transform).collect();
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
        GdipAddPathBezier(
            curve,
            a.X,
            a.Y,
            a.X + dx,
            a.Y + left / 3.0,
            b.X - dx,
            b.Y - right / 3.0,
            b.X,
            b.Y,
        );
    }
    let mut area_path = null_mut();
    if data.len() > 1 && GdipClonePath(curve, &mut area_path) == 0 {
        let base = s.px(baseline) as f32;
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
            rgb_alpha(color, 49),
            rgb_alpha(color, 2),
            LinearGradientModeVertical,
            WrapModeTile,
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
    if mark_latest || data.len() == 1 {
        let mut brush: *mut GpSolidFill = null_mut();
        let (x, y) = data[data.len() - 1];
        if GdipCreateSolidFill(rgb_alpha(color, 255), &mut brush) == 0 {
            let r = s.px(3) as f32;
            GdipFillEllipse(
                graphics,
                brush.cast(),
                s.px(x) as f32 - r,
                s.px(y) as f32 - r,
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
    values: &[(i32, Option<f64>, Option<f64>)],
    max: f64,
) {
    let baseline = chart.1 + chart.3;
    GdiFlush();
    let mut graphics = null_mut();
    if GdipCreateFromHDC(s.dc, &mut graphics) != 0 {
        return;
    }
    GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias8x8);
    for (j, color) in [rgb(39, 105, 225), TEAL].into_iter().enumerate() {
        let mut segment = Vec::new();
        for (xx, total, gpu) in values {
            if let Some(value) = if j == 0 { *total } else { *gpu } {
                let yy = baseline - (chart.3 as f64 * value / max).round() as i32;
                segment.push((*xx, yy));
            } else {
                smooth_series(graphics, s, &segment, baseline, color, false);
                segment.clear();
            }
        }
        smooth_series(graphics, s, &segment, baseline, color, true);
    }
    GdipDeleteGraphics(graphics);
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

fn detail_chart(w: i32, h: i32) -> (i32, i32, i32, i32) {
    (82, 334, (w - 130).max(1), (h - 406).max(1))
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
    today: NaiveDate,
    end: NaiveDate,
    range: i64,
    view: View,
    page: usize,
    ticks: u64,
    last: (Instant, DateTime<Utc>),
    tray: bool,
    controls: [HWND; CONTROL_COUNT],
    font: isize,
    query_error: Option<String>,
    settings: Settings,
    auto_start: bool,
    settings_notice: Option<String>,
}

impl App {
    fn new() -> Self {
        let mut sensor = SensorHub::new();
        let snap = sensor.sample();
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
            today,
            end: today,
            range: 7,
            view: View::Live,
            page: 0,
            ticks: 0,
            last: (Instant::now(), Utc::now()),
            tray: false,
            controls: [0; CONTROL_COUNT],
            font: 0,
            query_error: None,
            settings,
            auto_start,
            settings_notice,
        };
        app.refresh();
        app
    }

    fn history(&self) -> bool {
        self.view == View::History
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
            }
            Err(error) => self.settings_notice = Some(error),
        }
    }

    fn update_settings(&mut self, next: Settings) {
        match self.energy.save_settings(next) {
            Ok(()) => {
                self.settings = next;
                self.settings_notice = None;
            }
            Err(error) => self.settings_notice = Some(format!("保存界面设置失败：{error}")),
        }
    }

    fn toggle_start_hidden(&mut self) {
        let mut next = self.settings;
        next.start_hidden = !next.start_hidden;
        self.update_settings(next);
    }

    fn toggle_close_to_tray(&mut self) {
        let mut next = self.settings;
        next.close_to_tray = !next.close_to_tray;
        self.update_settings(next);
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

    fn tick(&mut self) {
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
        self.refresh();
    }
}

struct Surface {
    dc: isize,
    dpi: i32,
    sm: isize,
    md: isize,
    title: isize,
    value: isize,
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
        self.panel(x, y, w, h, bg, BORDER, 18);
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
    unsafe fn line(&self, x: i32, y: i32, xx: i32, yy: i32, color: COLORREF) {
        let pen = CreatePen(PS_SOLID as i32, 1, color);
        let old = SelectObject(self.dc, pen);
        MoveToEx(self.dc, self.px(x), self.px(y), null_mut());
        LineTo(self.dc, self.px(xx), self.px(yy));
        SelectObject(self.dc, old);
        DeleteObject(pen);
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

unsafe fn paint(hwnd: HWND, app: &App) {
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
    let s = Surface {
        dc,
        dpi,
        sm: font(13, dpi, FW_NORMAL),
        md: font(15, dpi, FW_SEMIBOLD),
        title: font(27, dpi, FW_BOLD),
        value: font(38, dpi, FW_BOLD),
    };
    let (w, h) = (width * 96 / dpi, height * 96 / dpi);
    SetBkMode(dc, TRANSPARENT as i32);
    let bg = CreateSolidBrush(BACK);
    FillRect(dc, &client, bg);
    DeleteObject(bg);
    s.text((24, 15, w - 48, 34), "功率监控", s.title, INK, DT_LEFT);
    s.text(
        (24, 49, w - 48, 22),
        "POWER MONITOR   /   本机能源仪表盘",
        s.sm,
        MUTED,
        DT_LEFT,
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
        (24, h - 30, w - 48, 25),
        &footer,
        s.sm,
        if error.is_some() { WARN } else { MUTED },
        DT_LEFT,
    );
    BitBlt(dest, 0, 0, width, height, dc, 0, 0, SRCCOPY);
    for f in [s.sm, s.md, s.title, s.value] {
        DeleteObject(f);
    }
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
    let metrics = [
        (
            "当前整机功率",
            format!("{:.1} W", a.snap.total_w),
            source.to_string(),
        ),
        (
            "今日记录用电",
            if day.seconds > 0.0 || day.legacy_kwh > 0.0 {
                format!("{:.4}", day.kwh + day.legacy_kwh)
            } else {
                "—".into()
            },
            "kWh（度）· 含估算，详见历史".into(),
        ),
        (
            "CPU 使用率",
            fmt_metric(a.snap.cpu_pct, "%"),
            "Windows 系统计时".into(),
        ),
    ];
    for (i, (label, value, note)) in metrics.iter().enumerate() {
        let left = x + i as i32 * (card + 12);
        s.card(left, 122, card, 113, if i == 0 { TINT } else { WHITE });
        s.text((left + 14, 131, card - 28, 23), label, s.md, MUTED, DT_LEFT);
        s.text(
            (left + 14, 154, card - 28, 44),
            value,
            s.value,
            if i == 0 { BLUE } else { INK },
            DT_LEFT,
        );
        s.text((left + 14, 202, card - 28, 22), note, s.sm, MUTED, DT_LEFT);
    }
    let top = 247;
    let gpu_h = if a.snap.gpus.is_empty() {
        70
    } else {
        60 + (a.snap.gpus.len().min(2) as i32) * 28
    };
    s.card(x, top, content, gpu_h, WHITE);
    s.text(
        (x + 14, top + 8, content - 28, 25),
        "图形适配器",
        s.md,
        INK,
        DT_LEFT,
    );
    if a.snap.gpus.is_empty() {
        s.text(
            (x + 14, top + 35, content - 28, 25),
            "未检测到硬件图形适配器",
            s.sm,
            MUTED,
            DT_LEFT,
        );
    } else {
        let info = format!("共 {} 块 · — 表示未提供读数", a.snap.gpus.len());
        s.text(
            (
                x + 140,
                top + 8,
                content - 154 - if a.snap.gpus.len() > 2 { 126 } else { 0 },
                25,
            ),
            &info,
            s.sm,
            MUTED,
            DT_LEFT,
        );
        let name_w = content - 255;
        for (i, label) in ["负载", "功率", "温度"].iter().enumerate() {
            s.text(
                (x + name_w + 14 + i as i32 * 76, top + 34, 72, 22),
                label,
                s.sm,
                MUTED,
                DT_RIGHT,
            );
        }
        let page = a.page.min((a.snap.gpus.len() - 1) / 2);
        for (i, gpu) in a.snap.gpus.iter().skip(page * 2).take(2).enumerate() {
            let y = top + 55 + i as i32 * 28;
            s.line(x + 14, y, x + content - 14, y, BORDER);
            s.text((x + 14, y + 1, name_w, 26), &gpu.name, s.md, INK, DT_LEFT);
            for (j, (m, u)) in [(gpu.usage_pct, "%"), (gpu.power_w, "W"), (gpu.temp_c, "°C")]
                .into_iter()
                .enumerate()
            {
                s.text(
                    (x + name_w + 14 + j as i32 * 76, y + 1, 72, 26),
                    &fmt_metric(m, u),
                    s.sm,
                    INK,
                    DT_RIGHT,
                );
            }
        }
    }
    let y = top + gpu_h + 12;
    s.card(x, y, content, h - y - 36, WHITE);
    s.text(
        (x + 14, y + 7, content - 28, 25),
        "近 10 分钟功率趋势",
        s.md,
        INK,
        DT_LEFT,
    );
    s.text(
        (x + 14, y + 32, 170, 20),
        "每 10 秒平均功率",
        s.sm,
        MUTED,
        DT_LEFT,
    );
    s.text(
        (x + content - 238, y + 12, 92, 22),
        "●  整机功率",
        s.sm,
        BLUE,
        DT_LEFT,
    );
    s.text(
        (x + content - 132, y + 12, 117, 22),
        "●  显卡功率合计",
        s.sm,
        TEAL,
        DT_LEFT,
    );
    let chart = (x + 58, y + 65, content - 82, h - y - 126);
    if chart.3 < 26 {
        return;
    }
    let max = a
        .trend
        .iter()
        .flat_map(|(_, t, g)| t.iter().chain(g))
        .copied()
        .fold(20.0, f64::max);
    let max = (max / 20.0).ceil() * 20.0;
    for i in 0..=2 {
        let yy = chart.1 + chart.3 * i / 2;
        s.line(chart.0, yy, chart.0 + chart.2, yy, BORDER);
        s.text(
            (x + 3, yy - 10, 43, 20),
            &format!("{:.0} W", max * (2 - i) as f64 / 2.0),
            s.sm,
            MUTED,
            DT_RIGHT,
        );
    }
    let has_data = a.trend.iter().any(|p| p.1.is_some());
    let count = a.trend.len().max(1) as i32;
    let values: Vec<_> = a
        .trend
        .iter()
        .enumerate()
        .map(|(index, (_, total, gpu))| {
            (
                chart.0 + (2 * index as i32 + 1) * chart.2 / (2 * count),
                *total,
                *gpu,
            )
        })
        .collect();
    plot_xy_series(s, chart, &values, max);
    let baseline = chart.1 + chart.3;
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
        s.text((left, baseline + 6, 80, 19), label, s.sm, MUTED, align);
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
    let rows = a.days.range(first..=a.end);
    let sum = rows.clone().map(|(_, d)| d.kwh + d.legacy_kwh).sum::<f64>();
    let recorded = rows.clone().count();
    let period = format!(
        "{} — {}",
        first.format("%Y.%m.%d"),
        a.end.format("%Y.%m.%d")
    );
    s.card(x, 122, cw, 94, TINT);
    s.text((x + 16, 131, cw - 32, 23), &period, s.md, MUTED, DT_LEFT);
    let total = if recorded != 0 {
        format!("{sum:.4} kWh")
    } else {
        "—".to_string()
    };
    s.text((x + 16, 154, cw - 32, 48), &total, s.value, BLUE, DT_LEFT);
    s.text(
        (x + 245, 169, cw - 261, 27),
        &format!("区间累计 · 有记录 {recorded} / {} 天", a.range),
        s.sm,
        MUTED,
        DT_RIGHT,
    );
    if recorded == 0 {
        s.card(x, 270, cw, h - 306, WHITE);
        s.text(
            (x + 12, 270, cw - 24, h - 306),
            "此日期区间暂无用电记录",
            s.md,
            MUTED,
            DT_CENTER,
        );
        return;
    }
    let visible = ((h - 380) / 29).max(1) as usize;
    let pages = (a.range as usize).div_ceil(visible);
    let page = a.page.min(pages - 1);
    let row_x = [
        x + 15,
        x + cw * 31 / 100,
        x + cw * 50 / 100,
        x + cw * 69 / 100,
        x + cw * 79 / 100,
    ];
    s.card(x, 270, cw, h - 306, WHITE);
    for (i, label) in ["日期", "合计 kWh", "电池实测 kWh", "峰值 W", "记录时长"]
        .iter()
        .enumerate()
    {
        s.text(
            (
                row_x[i],
                277,
                (if i < 4 { row_x[i + 1] } else { x + cw - 8 }) - row_x[i] - 4,
                25,
            ),
            label,
            s.sm,
            MUTED,
            DT_LEFT,
        );
    }
    for i in 0..visible.min(a.range as usize - page * visible) {
        let at = a.end - Days::new((page * visible + i) as u64);
        let d = a.days.get(&at);
        let yy = 305 + i as i32 * 29;
        s.line(x + 12, yy, x + cw - 12, yy, BORDER);
        let secs = d.map_or(0, |d| d.seconds.round() as u64);
        let items = [
            format!(
                "{}{}",
                at.format("%m-%d"),
                if d.is_some_and(|d| d.legacy_kwh > 0.0) {
                    " · 含旧版"
                } else {
                    ""
                }
            ),
            d.map_or_else(|| "—".into(), |d| format!("{:.4}", d.kwh + d.legacy_kwh)),
            d.filter(|d| d.seconds > 0.0)
                .map_or_else(|| "—".into(), |d| format!("{:.4}", d.battery_kwh)),
            d.filter(|d| d.seconds > 0.0)
                .map_or_else(|| "—".into(), |d| format!("{:.1}", d.peak_w)),
            d.filter(|d| d.seconds > 0.0).map_or_else(
                || "—".into(),
                |_| {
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
                        format!("{} 秒", secs)
                    }
                },
            ),
        ];
        for i in 0..5 {
            s.text(
                (
                    row_x[i],
                    yy + 1,
                    (if i < 4 { row_x[i + 1] } else { x + cw - 54 }) - row_x[i] - 4,
                    27,
                ),
                &items[i],
                if i == 1 { s.md } else { s.sm },
                if d.is_some() { INK } else { MUTED },
                DT_LEFT,
            );
        }
        if d.is_some() {
            s.text(
                (x + cw - 52, yy + 1, 40, 27),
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
            cw - 28 - if pages > 1 { 126 } else { 0 },
            22,
        ),
        &format!(
            "第 {} / {} 页 · 峰值含估算 · 旧版记录仅保留总用电",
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
    s.card(x, 122, cw, 94, TINT);
    s.text(
        (x + 16, 131, cw - 32, 23),
        &format!("{} · 历史功率趋势", day.format("%Y.%m.%d")),
        s.md,
        MUTED,
        DT_LEFT,
    );
    s.text(
        (x + 16, 154, 250, 48),
        &if record.seconds > 0.0 || record.legacy_kwh > 0.0 {
            format!("{:.4} kWh", record.kwh + record.legacy_kwh)
        } else {
            "—".to_string()
        },
        s.value,
        BLUE,
        DT_LEFT,
    );
    let secs = record.seconds.round() as u64;
    let duration = if secs >= 3600 {
        let minutes = secs % 3600 / 60;
        if minutes == 0 {
            format!("{} 小时", secs / 3600)
        } else {
            format!("{} 小时 {} 分", secs / 3600, minutes)
        }
    } else if secs >= 60 {
        format!("{} 分", secs / 60)
    } else {
        format!("{secs} 秒")
    };
    s.text(
        (x + cw - 345, 169, 329, 27),
        &if record.seconds > 0.0 {
            format!("当天有记录 {duration} · 峰值 {:.1} W", record.peak_w)
        } else if record.legacy_kwh > 0.0 {
            "旧版记录仅保留日总用电".to_string()
        } else {
            "当天暂无记录".to_string()
        },
        s.sm,
        MUTED,
        DT_RIGHT,
    );

    let view = a.detail_view;
    let view_span = view.1.saturating_sub(view.0).max(1);
    let start_sec = view.0 as f64 * 60.0;
    let span_sec = view_span as f64 * 60.0;
    let has_data = a.detail_data.iter().any(|point| point.1.is_some());
    let max = a
        .detail_data
        .iter()
        .flat_map(|(_, total, gpu)| total.iter().chain(gpu))
        .copied()
        .fold(20.0, f64::max);
    let max = (max / 20.0).ceil() * 20.0;

    let y = 270;
    s.card(x, y, cw, h - y - 36, WHITE);
    s.text((x + 14, y + 8, 88, 25), "功率趋势", s.md, INK, DT_LEFT);
    if let Some((from, to)) = a.detail_selection {
        let low = from.min(to).min(1440) as u32 * 60;
        let high = from.max(to).min(1440) as u32 * 60;
        let selected = format!(
            "已选 {} – {}",
            format_clock(low, false),
            format_clock(high, false)
        );
        s.text((x + 102, y + 8, 250, 25), &selected, s.sm, BLUE, DT_LEFT);
    }
    let resolution = if a.detail_step == DETAIL_STEP {
        "每 10 秒平均功率"
    } else {
        "每分钟平均功率"
    };
    s.text(
        (x + 14, y + 33, cw - 260, 20),
        &format!("{resolution} · 拖动选择区间放大（最小 10 分钟）"),
        s.sm,
        MUTED,
        DT_LEFT,
    );
    s.text(
        (x + cw - 238, y + 12, 92, 22),
        "●  整机功率",
        s.sm,
        BLUE,
        DT_LEFT,
    );
    s.text(
        (x + cw - 132, y + 12, 117, 22),
        "●  显卡功率合计",
        s.sm,
        TEAL,
        DT_LEFT,
    );
    let chart = detail_chart(w, h);
    if chart.3 < 26 {
        return;
    }
    for i in 0..=2 {
        let yy = chart.1 + chart.3 * i / 2;
        s.line(chart.0, yy, chart.0 + chart.2, yy, BORDER);
        s.text(
            (x + 3, yy - 10, 43, 20),
            &format!("{:.0} W", max * (2 - i) as f64 / 2.0),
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
                if GdipCreateSolidFill(rgb_alpha(rgb(64, 126, 232), 32), &mut brush) == 0 {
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
            s.line(left, chart.1, left, chart.1 + chart.3, rgb(121, 165, 237));
            s.line(right, chart.1, right, chart.1 + chart.3, rgb(121, 165, 237));
        }
    }
    let points: Vec<_> = a
        .detail_data
        .iter()
        .filter_map(|&(offset, total, gpu)| {
            let seconds = offset as f64;
            (seconds >= start_sec && seconds < start_sec + span_sec).then(|| {
                (
                    chart.0 + ((seconds - start_sec) / span_sec * chart.2 as f64).round() as i32,
                    total,
                    gpu,
                )
            })
        })
        .collect();
    plot_xy_series(s, chart, &points, max);
    if !has_data {
        let message = if record.legacy_kwh > 0.0 && view == (0, 1440) {
            "这天只有旧版日总量，暂无细分功率样本"
        } else {
            "当前时间范围暂无采样"
        };
        s.text(
            (chart.0, chart.1, chart.2, chart.3),
            message,
            s.sm,
            MUTED,
            DT_CENTER,
        );
    }
    let baseline = chart.1 + chart.3;
    for i in 0..=4 {
        let minute = view.0 + view_span * i / 4;
        let tick_x = minute_to_chart_x(minute, chart, view);
        let align = if i == 0 {
            DT_LEFT
        } else if i == 4 {
            DT_RIGHT
        } else {
            DT_CENTER
        };
        let left = if i == 0 {
            tick_x
        } else if i == 4 {
            tick_x - 56
        } else {
            tick_x - 28
        };
        let label = format_clock(minute as u32 * 60, false);
        s.text((left, baseline + 6, 56, 19), &label, s.sm, MUTED, align);
    }
    if let Some(index) = a.detail_hover {
        if let Some(&(offset, total, gpu)) = a.detail_data.get(index) {
            let seconds = offset as f64;
            if seconds >= start_sec && seconds < start_sec + span_sec {
                let hx =
                    chart.0 + ((seconds - start_sec) / span_sec * chart.2 as f64).round() as i32;
                s.line(hx, chart.1, hx, chart.1 + chart.3, rgb(143, 169, 208));
                for (value, color) in [(total, BLUE), (gpu, TEAL)] {
                    if let Some(value) = value {
                        let yy = baseline - (chart.3 as f64 * value / max).round() as i32;
                        let radius = s.px(4);
                        let brush = CreateSolidBrush(WHITE);
                        let pen = CreatePen(PS_SOLID as i32, s.px(2).max(2), color);
                        let old_b = SelectObject(s.dc, brush);
                        let old_p = SelectObject(s.dc, pen);
                        Ellipse(
                            s.dc,
                            s.px(hx) - radius,
                            s.px(yy) - radius,
                            s.px(hx) + radius + 1,
                            s.px(yy) + radius + 1,
                        );
                        SelectObject(s.dc, old_b);
                        SelectObject(s.dc, old_p);
                        DeleteObject(brush);
                        DeleteObject(pen);
                    }
                }
                let row_count = (total.is_some() as i32 + gpu.is_some() as i32).max(1);
                let tip_w = 146;
                let tip_h = 53 + (row_count - 1) * 20;
                let tx = if hx + 14 + tip_w <= chart.0 + chart.2 {
                    hx + 14
                } else {
                    hx - tip_w - 14
                };
                let tx = tx.max(chart.0);
                let ty = chart.1 + 10;
                s.panel(
                    tx + 2,
                    ty + 3,
                    tip_w,
                    tip_h,
                    rgb(229, 236, 248),
                    rgb(229, 236, 248),
                    10,
                );
                s.panel(tx, ty, tip_w, tip_h, WHITE, rgb(166, 190, 228), 10);
                s.text(
                    (tx + 12, ty + 5, tip_w - 24, 20),
                    &format_clock(offset, a.detail_step == DETAIL_STEP),
                    s.sm,
                    MUTED,
                    DT_LEFT,
                );
                if let Some(value) = total {
                    s.text(
                        (tx + 12, ty + 27, tip_w - 24, 19),
                        &format!("●  整机  {value:.1} W"),
                        s.sm,
                        BLUE,
                        DT_LEFT,
                    );
                }
                if let Some(value) = gpu {
                    s.text(
                        (
                            tx + 12,
                            ty + 27 + if total.is_some() { 20 } else { 0 },
                            tip_w - 24,
                            19,
                        ),
                        &format!("●  显卡  {value:.1} W"),
                        s.sm,
                        TEAL,
                        DT_LEFT,
                    );
                }
                if total.is_none() && gpu.is_none() {
                    s.text(
                        (tx + 12, ty + 27, tip_w - 24, 19),
                        "该时刻无采样",
                        s.sm,
                        MUTED,
                        DT_LEFT,
                    );
                }
            }
        }
    }
}

unsafe fn settings_page(s: &Surface, a: &App, w: i32, h: i32) {
    let x = 24;
    let cw = w - 48;
    s.card(x, 122, cw, 330, WHITE);
    s.text((x + 18, 134, cw - 36, 25), "启动与托盘", s.md, INK, DT_LEFT);
    s.text(
        (x + cw - 188, 136, 170, 22),
        "当前用户设置 · 立即生效",
        s.sm,
        MUTED,
        DT_RIGHT,
    );
    let rows = [
        (
            "开机自动启动",
            "登录 Windows 后自动在系统托盘运行，不需要管理员权限。",
        ),
        (
            "启动时隐藏到托盘",
            "手动打开程序时不弹出主窗口，点击托盘图标即可显示。",
        ),
        (
            "关闭窗口时保留在托盘",
            "关闭按钮只隐藏窗口；需要完全退出时，请使用托盘菜单的「退出」。",
        ),
    ];
    for (i, (title, description)) in rows.iter().enumerate() {
        let top = 168 + i as i32 * 94;
        s.line(x + 14, top, x + cw - 14, top, BORDER);
        s.text((x + 18, top + 15, cw - 190, 24), title, s.md, INK, DT_LEFT);
        s.text(
            (x + 18, top + 43, cw - 190, 22),
            description,
            s.sm,
            MUTED,
            DT_LEFT,
        );
    }
    s.card(x, 466, cw, (h - 516).max(112), WHITE);
    s.text((x + 18, 478, 160, 23), "数据与存储", s.md, INK, DT_LEFT);
    let directory = EnergyState::data_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "无法取得本机数据目录".to_string());
    s.text(
        (x + 18, 507, cw - 154, 21),
        &format!("本机数据库 · {directory}"),
        s.sm,
        MUTED,
        DT_LEFT,
    );
    s.text(
        (x + 18, 534, cw - 154, 21),
        "用电记录、10 分钟曲线和界面设置均保存在本机，不会上传。",
        s.sm,
        MUTED,
        DT_LEFT,
    );
    let (notice, color) = a.settings_notice.as_ref().map_or_else(
        || ("开机自启也可以从托盘菜单快速切换。".to_string(), MUTED),
        |notice| (notice.clone(), WARN),
    );
    s.text((x + 18, 556, cw - 36, 21), &notice, s.sm, color, DT_LEFT);
}

unsafe fn layout(hwnd: HWND, a: &mut App) {
    let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
    let mut rect = zeroed();
    GetClientRect(hwnd, &mut rect);
    let w = rect.right * 96 / dpi;
    let h = rect.bottom * 96 / dpi;
    let new = font(13, dpi, FW_SEMIBOLD);
    let prev_font = std::mem::replace(&mut a.font, new);
    let n = a.snap.gpus.len();
    let history = a.history();
    let settings = a.view == View::Settings;
    let detail = history && a.history_day.is_some();
    let visible = ((h - 380) / 29).max(1) as usize;
    let pages = if history {
        (a.range as usize).div_ceil(visible)
    } else if settings {
        1
    } else {
        n.div_ceil(2).max(1)
    };
    a.page = a.page.min(pages - 1);
    for (id, left) in [(LIVE, 24), (HISTORY, 138), (SETTINGS, 252)] {
        let (title, view) = match id {
            LIVE => ("实时总览", View::Live),
            HISTORY => ("用电历史", View::History),
            _ => ("设置", View::Settings),
        };
        let ctrl = a.controls[id - LIVE];
        let label = if a.view == view {
            format!("{title} ·")
        } else {
            title.to_string()
        };
        SetWindowTextW(ctrl, wide(&label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, new as usize, 1);
        MoveWindow(
            ctrl,
            scale(left, dpi),
            scale(79, dpi),
            scale(106, dpi),
            scale(32, dpi),
            1,
        );
        ShowWindow(ctrl, SW_SHOW);
    }
    let filters = [
        (LAST_7, 24, if a.range == 7 { "7 天 ·" } else { "7 天" }),
        (
            LAST_30,
            119,
            if a.range == 30 { "30 天 ·" } else { "30 天" },
        ),
        (PREV, 214, "上一周期"),
        (NEXT, 309, "下一周期"),
    ];
    for (id, x, label) in filters {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, new as usize, 1);
        MoveWindow(
            ctrl,
            scale(x, dpi),
            scale(227, dpi),
            scale(88, dpi),
            scale(32, dpi),
            1,
        );
        ShowWindow(ctrl, if history && !detail { SW_SHOW } else { SW_HIDE });
    }
    let ctrl = a.controls[RESET_VIEW - LIVE];
    SetWindowTextW(ctrl, wide("重置视图").as_ptr());
    SendMessageW(ctrl, WM_SETFONT, new as usize, 1);
    let show_reset = detail && a.detail_view != (0, 1440);
    EnableWindow(ctrl, if show_reset { 1 } else { 0 });
    MoveWindow(
        ctrl,
        scale(w - 24 - 96 - 8 - 92, dpi),
        scale(227, dpi),
        scale(92, dpi),
        scale(32, dpi),
        1,
    );
    ShowWindow(ctrl, if show_reset { SW_SHOW } else { SW_HIDE });
    let zoom = a.controls[ZOOM_SEL - LIVE];
    SetWindowTextW(zoom, wide("放大到所选").as_ptr());
    SendMessageW(zoom, WM_SETFONT, new as usize, 1);
    let mut show_zoom = false;
    if detail && !a.detail_dragging {
        if let Some((from, to)) = a.detail_selection {
            let (start, end) = normalized_selection(from, to);
            let current = a.detail_view.1.saturating_sub(a.detail_view.0);
            if end - start >= MIN_ZOOM_MINUTES && end - start < current {
                let chart = detail_chart(w, h);
                let left = minute_to_chart_x(start, chart, a.detail_view);
                let right = minute_to_chart_x(end, chart, a.detail_view);
                let width = 124;
                let max_left = (chart.0 + chart.2 - width - 8).max(chart.0 + 8);
                let bx = ((left + right - width) / 2).clamp(chart.0 + 8, max_left);
                MoveWindow(
                    zoom,
                    scale(bx, dpi),
                    scale(chart.1 + 8, dpi),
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
    SendMessageW(ctrl, WM_SETFONT, new as usize, 1);
    MoveWindow(
        ctrl,
        scale(w - 24 - 96, dpi),
        scale(227, dpi),
        scale(96, dpi),
        scale(32, dpi),
        1,
    );
    ShowWindow(ctrl, if detail { SW_SHOW } else { SW_HIDE });
    let pagination = [
        (PAGE_PREV, w - 150, "上一页"),
        (PAGE_NEXT, w - 86, "下一页"),
    ];
    for (id, x, label) in pagination {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(label).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, new as usize, 1);
        MoveWindow(
            ctrl,
            scale(x, dpi),
            scale(if history { h - 66 } else { 253 }, dpi),
            scale(62, dpi),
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
    let toggles = [
        (AUTO_START, a.auto_start, "已开启", "已关闭"),
        (START_HIDDEN, a.settings.start_hidden, "已开启", "已关闭"),
        (CLOSE_TRAY, a.settings.close_to_tray, "已开启", "已关闭"),
    ];
    for (i, (id, on, enabled, disabled)) in toggles.into_iter().enumerate() {
        let ctrl = a.controls[id - LIVE];
        SetWindowTextW(ctrl, wide(if on { enabled } else { disabled }).as_ptr());
        SendMessageW(ctrl, WM_SETFONT, new as usize, 1);
        MoveWindow(
            ctrl,
            scale(w - 24 - 18 - 126, dpi),
            scale(168 + i as i32 * 94 + 27, dpi),
            scale(126, dpi),
            scale(34, dpi),
            1,
        );
        ShowWindow(ctrl, if settings { SW_SHOW } else { SW_HIDE });
    }
    let ctrl = a.controls[OPEN_DATA - LIVE];
    SetWindowTextW(ctrl, wide("打开数据目录").as_ptr());
    SendMessageW(ctrl, WM_SETFONT, new as usize, 1);
    MoveWindow(
        ctrl,
        scale(w - 24 - 18 - 118, dpi),
        scale(478, dpi),
        scale(118, dpi),
        scale(32, dpi),
        1,
    );
    ShowWindow(ctrl, if settings { SW_SHOW } else { SW_HIDE });
    if prev_font != 0 {
        DeleteObject(prev_font);
    }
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
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
        OPEN_SETTINGS => {
            a.view = View::Settings;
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
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
            for i in 0..CONTROL_COUNT {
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
        WM_SIZE if !ptr.is_null() && wp != SIZE_MINIMIZED as usize => {
            layout(hwnd, &mut *ptr);
            0
        }
        WM_TIMER if !ptr.is_null() && wp == SAMPLE => {
            let count = (*ptr).snap.gpus.len();
            (*ptr).tick();
            if count != (*ptr).snap.gpus.len() {
                layout(hwnd, &mut *ptr);
            }
            if (*ptr).tray {
                tray(hwnd, &mut *ptr, NIM_MODIFY);
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_COMMAND if !ptr.is_null() => {
            let a = &mut *ptr;
            match wp & 0xffff {
                LIVE => {
                    a.view = View::Live;
                    a.page = 0;
                    a.close_day();
                }
                HISTORY => {
                    a.view = View::History;
                    a.page = 0;
                    a.close_day();
                }
                SETTINGS => {
                    a.view = View::Settings;
                    a.page = 0;
                    a.close_day();
                }
                BACK_LIST => a.close_day(),
                ZOOM_SEL => a.zoom_selection(),
                RESET_VIEW => a.reset_view(),
                AUTO_START => a.toggle_auto_start(),
                START_HIDDEN => a.toggle_start_hidden(),
                CLOSE_TRAY => a.toggle_close_to_tray(),
                OPEN_DATA => a.open_data_dir(hwnd),
                LAST_7 | LAST_30 => {
                    a.range = if wp & 0xffff == LAST_7 { 7 } else { 30 };
                    a.end = a.today;
                    a.page = 0;
                }
                PREV => {
                    a.end = a.end - Days::new(a.range as u64);
                    a.page = 0;
                }
                NEXT => {
                    a.end = (a.end + Days::new(a.range as u64)).min(a.today);
                    a.page = 0;
                }
                PAGE_PREV => a.page = a.page.saturating_sub(1),
                PAGE_NEXT => a.page += 1,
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
            let selected = match d.CtlID as usize {
                LIVE => a.view == View::Live,
                HISTORY => a.view == View::History,
                SETTINGS => a.view == View::Settings,
                LAST_7 => a.history() && a.range == 7,
                LAST_30 => a.history() && a.range == 30,
                _ => false,
            };
            let pressed = d.itemState & ODS_SELECTED != 0;
            let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
            let r = d.rcItem;
            let toggle = match d.CtlID as usize {
                AUTO_START => Some(a.auto_start),
                START_HIDDEN => Some(a.settings.start_hidden),
                CLOSE_TRAY => Some(a.settings.close_to_tray),
                _ => None,
            };
            if let Some(on) = toggle {
                draw_switch(d, on, pressed, dpi, a.font);
                return 1;
            }
            if d.CtlID as usize == ZOOM_SEL {
                draw_zoom_button(d, dpi, a.font);
                return 1;
            }
            let bg = CreateSolidBrush(if selected || pressed { TINT } else { WHITE });
            let pen = CreatePen(PS_SOLID as i32, 1, if selected { BLUE } else { BORDER });
            let old_b = SelectObject(d.hDC, bg);
            let old_p = SelectObject(d.hDC, pen);
            RoundRect(
                d.hDC,
                r.left,
                r.top,
                r.right,
                r.bottom,
                scale(12, dpi),
                scale(12, dpi),
            );
            SelectObject(d.hDC, old_b);
            SelectObject(d.hDC, old_p);
            DeleteObject(bg);
            DeleteObject(pen);
            let mut text = [0u16; 64];
            GetWindowTextW(d.hwndItem, text.as_mut_ptr(), text.len() as i32);
            let old_f = SelectObject(d.hDC, a.font);
            SetBkMode(d.hDC, TRANSPARENT as i32);
            SetTextColor(
                d.hDC,
                if d.itemState & ODS_DISABLED != 0 {
                    MUTED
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
                if span > MIN_ZOOM_MINUTES
                    && mx >= chart.0
                    && mx <= chart.0 + chart.2
                    && my >= chart.1
                    && my <= chart.1 + chart.3
                {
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
            if a.view == View::History && a.history_day.is_some() {
                let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
                let (mx, my) = mouse_logical(lp, dpi);
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = rect.right * 96 / dpi;
                let h = rect.bottom * 96 / dpi;
                let chart = detail_chart(w, h);
                let inside = mx >= chart.0
                    && mx <= chart.0 + chart.2
                    && my >= chart.1
                    && my <= chart.1 + chart.3;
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
                if inside {
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tracking);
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
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_MOUSELEAVE if !ptr.is_null() => {
            if (*ptr).detail_hover.take().is_some() {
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
                let x = (lp & 0xffff) as u16 as i16 as i32 * 96 / dpi;
                let y = ((lp >> 16) & 0xffff) as u16 as i16 as i32 * 96 / dpi;
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = rect.right * 96 / dpi;
                let h = rect.bottom * 96 / dpi;
                let visible = ((h - 380) / 29).max(1) as usize;
                let pages = (a.range as usize).div_ceil(visible);
                let page = a.page.min(pages - 1);
                let row = ((y - 305) / 29) as usize;
                if x >= 24 && x <= w - 24 && y >= 305 && row < visible {
                    let remaining = a.range as usize - page * visible;
                    if row < remaining {
                        let day = a.end - Days::new((page * visible + row) as u64);
                        if a.days.get(&day).is_some() {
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
            paint(hwnd, &*ptr);
            0
        }
        TRAY => {
            match lp as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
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
                DeleteObject(a.font);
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
            style: CS_HREDRAW | CS_VREDRAW,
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
