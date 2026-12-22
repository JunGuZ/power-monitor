use chrono::{DateTime, Local, NaiveDate, Timelike, Utc};
use rusqlite::{params, Connection};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const KWH: f64 = 3_600_000.0;
pub const TREND_STEP: i64 = 10;
pub const TREND_SLOTS: usize = 60;
pub const DETAIL_STEP: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

#[derive(Clone, Copy, Default)]
struct Bucket {
    seconds: f64,
    watt_seconds: f64,
    battery_ws: f64,
    gpu_seconds: f64,
    gpu_ws: f64,
    peak_w: f64,
    cpu_seconds: f64,
    cpu_pct_seconds: f64,
    gpu_temp_seconds: f64,
    gpu_temp_c_seconds: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DetailPoint {
    pub offset: u32,
    pub total_w: Option<f64>,
    pub gpu_w: Option<f64>,
    pub cpu_pct: Option<f64>,
    pub gpu_temp_c: Option<f64>,
    /// Fraction of energy measured on battery (0.0..=1.0). None when unrecorded.
    pub battery_frac: Option<f64>,
    /// True when minute-average fallback was used because no 10s detail row existed.
    pub is_fallback: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub start_hidden: bool,
    pub close_to_tray: bool,
    pub electricity_price: Option<f64>,
    pub model_laptop: Option<bool>,
    pub model_base_w: Option<f64>,
    pub model_cpu_load_w: Option<f64>,
    pub model_gpu_load_w: Option<f64>,
    pub theme: ThemeMode,
    pub lang: Lang,
    pub tray_numeric_icon: bool,
    pub mini_bar: bool,
    /// Detail retention in days. 0 means keep forever.
    pub retention_days: u32,
}

impl Settings {
    pub fn effective_price(&self) -> Option<f64> {
        self.electricity_price
            .filter(|v| v.is_finite() && *v > 0.0)
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            start_hidden: false,
            close_to_tray: true,
            electricity_price: None,
            model_laptop: None,
            model_base_w: None,
            model_cpu_load_w: None,
            model_gpu_load_w: None,
            theme: ThemeMode::System,
            lang: Lang::Zh,
            tray_numeric_icon: true,
            mini_bar: false,
            retention_days: 0,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Day {
    pub kwh: f64,
    pub battery_kwh: f64,
    pub legacy_kwh: f64,
    pub seconds: f64,
    pub peak_w: f64,
}

pub struct EnergyState {
    db: Option<Connection>,
    pending: BTreeMap<(i64, NaiveDate), Bucket>,
    pending_trend: BTreeMap<i64, Bucket>,
    pending_detail: BTreeMap<(NaiveDate, u32), Bucket>,
    pub error: Option<String>,
}

impl EnergyState {
    pub fn path() -> std::io::Result<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| std::io::Error::other("无法取得本地应用数据目录"))?;
        Ok(PathBuf::from(base)
            .join("PowerMonitor")
            .join("power.sqlite3"))
    }

    pub fn data_dir() -> std::io::Result<PathBuf> {
        Self::path().map(|path| path.parent().unwrap().to_path_buf())
    }

    pub fn load_settings(&self) -> rusqlite::Result<Settings> {
        let mut settings = Settings::default();
        if let Some(db) = &self.db {
            let mut stmt = db.prepare_cached("SELECT key, value FROM settings")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let key = row.get::<_, String>(0)?;
                let raw = row.get::<_, String>(1)?;
                match key.as_str() {
                    "start_hidden" => settings.start_hidden = raw == "1",
                    "close_to_tray" => settings.close_to_tray = raw == "1",
                    "electricity_price" => {
                        settings.electricity_price = raw
                            .parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1000.0);
                    }
                    "model_laptop" => {
                        settings.model_laptop = match raw.as_str() {
                            "laptop" => Some(true),
                            "desktop" => Some(false),
                            _ => None,
                        };
                    }
                    "model_base_w" => settings.model_base_w = parse_watts(&raw),
                    "model_cpu_load_w" => settings.model_cpu_load_w = parse_watts(&raw),
                    "model_gpu_load_w" => settings.model_gpu_load_w = parse_watts(&raw),
                    "theme" => {
                        settings.theme = match raw.as_str() {
                            "light" => ThemeMode::Light,
                            "dark" => ThemeMode::Dark,
                            _ => ThemeMode::System,
                        };
                    }
                    "lang" => {
                        settings.lang = match raw.as_str() {
                            "en" => Lang::En,
                            _ => Lang::Zh,
                        };
                    }
                    "tray_numeric_icon" => settings.tray_numeric_icon = raw == "1",
                    "mini_bar" => settings.mini_bar = raw == "1",
                    "retention_days" => {
                        settings.retention_days = raw
                            .parse::<u32>()
                            .ok()
                            .filter(|&d| d <= 3650)
                            .unwrap_or(0);
                    }
                    _ => {}
                }
            }
        }
        Ok(settings)
    }

    pub fn save_settings(&mut self, settings: Settings) -> rusqlite::Result<()> {
        if let Some(db) = &mut self.db {
            let tx = db.transaction()?;
            for (key, value) in [
                ("start_hidden", settings.start_hidden),
                ("close_to_tray", settings.close_to_tray),
                ("tray_numeric_icon", settings.tray_numeric_icon),
                ("mini_bar", settings.mini_bar),
            ] {
                tx.execute(
                    "INSERT INTO settings VALUES (?, ?)
                    ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    params![key, if value { "1" } else { "0" }],
                )?;
            }
            let theme_str = match settings.theme {
                ThemeMode::System => "system",
                ThemeMode::Light => "light",
                ThemeMode::Dark => "dark",
            };
            let lang_str = match settings.lang {
                Lang::Zh => "zh",
                Lang::En => "en",
            };
            for (key, text) in [
                ("theme", theme_str.to_string()),
                ("lang", lang_str.to_string()),
                ("retention_days", settings.retention_days.to_string()),
            ] {
                tx.execute(
                    "INSERT INTO settings VALUES (?, ?)
                    ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    params![key, text],
                )?;
            }
            let optionals = [
                (
                    "electricity_price",
                    settings
                        .electricity_price
                        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1000.0)
                        .map(|v| format!("{v:.4}")),
                ),
                (
                    "model_laptop",
                    settings
                        .model_laptop
                        .map(|laptop| if laptop { "laptop" } else { "desktop" }.to_string()),
                ),
                (
                    "model_base_w",
                    settings
                        .model_base_w
                        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 10_000.0)
                        .map(|v| format!("{v:.2}")),
                ),
                (
                    "model_cpu_load_w",
                    settings
                        .model_cpu_load_w
                        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 10_000.0)
                        .map(|v| format!("{v:.2}")),
                ),
                (
                    "model_gpu_load_w",
                    settings
                        .model_gpu_load_w
                        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 10_000.0)
                        .map(|v| format!("{v:.2}")),
                ),
            ];
            for (key, value) in optionals {
                if let Some(text) = value {
                    tx.execute(
                        "INSERT INTO settings VALUES (?, ?)
                        ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                        params![key, text],
                    )?;
                } else {
                    tx.execute("DELETE FROM settings WHERE key = ?", [key])?;
                }
            }
            tx.commit()?;
        }
        Ok(())
    }

    pub fn load() -> Self {
        let opened = Self::path().map_err(|e| e.to_string()).and_then(|path| {
            fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            Self::open(&path).map_err(|e| e.to_string())
        });
        let mut state = Self {
            db: None,
            pending: BTreeMap::new(),
            pending_trend: BTreeMap::new(),
            pending_detail: BTreeMap::new(),
            error: None,
        };
        match opened {
            Ok(db) => state.db = Some(db),
            Err(error) => state.error = Some(error),
        }
        state
    }

    fn open(path: &Path) -> rusqlite::Result<Connection> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_millis(150))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS minute_samples (
                minute INTEGER NOT NULL, day TEXT NOT NULL, seconds REAL NOT NULL,
                watt_seconds REAL NOT NULL, battery_ws REAL NOT NULL,
                gpu_seconds REAL NOT NULL, gpu_ws REAL NOT NULL, peak_w REAL NOT NULL,
                PRIMARY KEY (minute, day)
            ) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS minute_samples_day ON minute_samples(day);
            CREATE TABLE IF NOT EXISTS trend_samples (
                slot INTEGER PRIMARY KEY, seconds REAL NOT NULL, watt_seconds REAL NOT NULL,
                gpu_seconds REAL NOT NULL, gpu_ws REAL NOT NULL
            );
            CREATE TABLE IF NOT EXISTS detail_samples (
                day TEXT NOT NULL, offset INTEGER NOT NULL, seconds REAL NOT NULL,
                watt_seconds REAL NOT NULL, gpu_seconds REAL NOT NULL, gpu_ws REAL NOT NULL,
                battery_ws REAL NOT NULL DEFAULT 0, peak_w REAL NOT NULL DEFAULT 0,
                cpu_seconds REAL NOT NULL DEFAULT 0, cpu_pct_seconds REAL NOT NULL DEFAULT 0,
                gpu_temp_seconds REAL NOT NULL DEFAULT 0, gpu_temp_c_seconds REAL NOT NULL DEFAULT 0,
                PRIMARY KEY (day, offset)
            ) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS legacy_daily (day TEXT PRIMARY KEY, kwh REAL NOT NULL);
            CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        // Seamless forward migrations for pre-P2 databases
        for col in [
            "battery_ws REAL NOT NULL DEFAULT 0",
            "peak_w REAL NOT NULL DEFAULT 0",
            "cpu_seconds REAL NOT NULL DEFAULT 0",
            "cpu_pct_seconds REAL NOT NULL DEFAULT 0",
            "gpu_temp_seconds REAL NOT NULL DEFAULT 0",
            "gpu_temp_c_seconds REAL NOT NULL DEFAULT 0",
        ] {
            let name = col.split_whitespace().next().unwrap();
            let exists: i64 = db.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('detail_samples') WHERE name = ?",
                [name],
                |row| row.get(0),
            )?;
            if exists == 0 {
                db.execute_batch(&format!("ALTER TABLE detail_samples ADD COLUMN {col};"))?;
            }
        }
        let exe = std::env::current_exe()
            .ok()
            .map(|p| p.with_file_name("power_state.txt"));
        if let Some(content) = exe
            .iter()
            .chain(std::iter::once(&PathBuf::from("power_state.txt")))
            .find_map(|p| fs::read_to_string(p).ok())
        {
            let tx = db.transaction()?;
            let field = |key| {
                content
                    .lines()
                    .filter_map(|line| line.split_once('='))
                    .find_map(|(k, v)| (k.trim() == key).then(|| v.trim()))
            };
            if let (Some(date), Some(kwh)) = (
                field("date").and_then(|v| v.parse::<NaiveDate>().ok()),
                field("today_kwh")
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v > 0.0),
            ) {
                tx.execute(
                    "INSERT OR IGNORE INTO legacy_daily VALUES (?, ?)",
                    params![date.to_string(), kwh],
                )?;
            }
            tx.commit()?;
        }
        Ok(db)
    }

    #[cfg(test)]
    pub fn record(
        &mut self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        elapsed: f64,
        watts: f64,
        gpu: Option<f64>,
        battery: bool,
    ) {
        self.record_full(start, end, elapsed, watts, gpu, battery, None, None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_full(
        &mut self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        elapsed: f64,
        watts: f64,
        gpu: Option<f64>,
        battery: bool,
        cpu_pct: Option<f64>,
        gpu_temp_c: Option<f64>,
    ) {
        let wall = (end - start).num_nanoseconds().unwrap_or(0) as f64 / 1e9;
        if !(0.0..=5.0).contains(&elapsed)
            || elapsed == 0.0
            || wall <= 0.0
            || (wall - elapsed).abs() > 0.5
        {
            return;
        }
        let mut at = start;
        while at < end {
            let slot = at.timestamp().div_euclid(TREND_STEP) * TREND_STEP;
            let next_slot = DateTime::from_timestamp(slot + TREND_STEP, 0).unwrap();
            let trend_stop = end.min(next_slot);
            let minute = at.timestamp().div_euclid(60);
            let day = at.with_timezone(&Local).date_naive();
            let next_minute = DateTime::from_timestamp((minute + 1) * 60, 0).unwrap();
            let mut stop = trend_stop.min(next_minute);
            if (stop - chrono::TimeDelta::nanoseconds(1))
                .with_timezone(&Local)
                .date_naive()
                != day
            {
                let mut low = at.timestamp_millis();
                let mut high = stop.timestamp_millis();
                while high - low > 1 {
                    let mid = low + (high - low) / 2;
                    if DateTime::from_timestamp_millis(mid)
                        .unwrap()
                        .with_timezone(&Local)
                        .date_naive()
                        == day
                    {
                        low = mid;
                    } else {
                        high = mid;
                    }
                }
                stop = stop.min(DateTime::from_timestamp_millis(high).unwrap());
            }
            let dt = (stop - at).num_nanoseconds().unwrap() as f64 / (wall * 1e9) * elapsed;
            let detail_offset = at.with_timezone(&Local).num_seconds_from_midnight() as u32
                / DETAIL_STEP
                * DETAIL_STEP;
            for values in [
                self.pending.entry((minute, day)).or_default(),
                self.pending_trend.entry(slot).or_default(),
                self.pending_detail.entry((day, detail_offset)).or_default(),
            ] {
                values.seconds += dt;
                values.watt_seconds += watts * dt;
                values.battery_ws += if battery { watts * dt } else { 0.0 };
                if let Some(gpu) = gpu {
                    values.gpu_seconds += dt;
                    values.gpu_ws += gpu * dt;
                }
                if let Some(cpu) = cpu_pct {
                    values.cpu_seconds += dt;
                    values.cpu_pct_seconds += cpu * dt;
                }
                if let Some(temp) = gpu_temp_c {
                    values.gpu_temp_seconds += dt;
                    values.gpu_temp_c_seconds += temp * dt;
                }
                values.peak_w = values.peak_w.max(watts);
            }
            at = stop;
        }
    }

    pub fn save(&mut self) {
        if self.db.is_none() {
            return;
        }
        match self.flush() {
            Ok(()) => self.error = None,
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn flush(&mut self) -> rusqlite::Result<()> {
        let tx = self.db.as_mut().unwrap().transaction()?;
        {
            let mut stmt = tx.prepare("INSERT INTO minute_samples VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(minute, day) DO UPDATE SET
                    seconds=seconds+excluded.seconds, watt_seconds=watt_seconds+excluded.watt_seconds,
                    battery_ws=battery_ws+excluded.battery_ws, gpu_seconds=gpu_seconds+excluded.gpu_seconds,
                    gpu_ws=gpu_ws+excluded.gpu_ws, peak_w=max(peak_w,excluded.peak_w)")?;
            for (&(minute, day), b) in &self.pending {
                stmt.execute(params![
                    minute,
                    day.to_string(),
                    b.seconds,
                    b.watt_seconds,
                    b.battery_ws,
                    b.gpu_seconds,
                    b.gpu_ws,
                    b.peak_w
                ])?;
            }
        }
        if let Some((&last, _)) = self.pending_trend.last_key_value() {
            let first = last - (TREND_SLOTS as i64 - 1) * TREND_STEP;
            let mut stmt = tx.prepare(
                "INSERT INTO trend_samples VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(slot) DO UPDATE SET seconds=seconds+excluded.seconds,
                watt_seconds=watt_seconds+excluded.watt_seconds,
                gpu_seconds=gpu_seconds+excluded.gpu_seconds, gpu_ws=gpu_ws+excluded.gpu_ws",
            )?;
            for (&slot, b) in self.pending_trend.range(first..) {
                stmt.execute(params![
                    slot,
                    b.seconds,
                    b.watt_seconds,
                    b.gpu_seconds,
                    b.gpu_ws
                ])?;
            }
            tx.execute("DELETE FROM trend_samples WHERE slot < ?", [first])?;
        }
        if !self.pending_detail.is_empty() {
            let mut stmt = tx.prepare(
                "INSERT INTO detail_samples (
                    day, offset, seconds, watt_seconds, gpu_seconds, gpu_ws,
                    battery_ws, peak_w, cpu_seconds, cpu_pct_seconds,
                    gpu_temp_seconds, gpu_temp_c_seconds
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(day, offset) DO UPDATE SET
                    seconds=seconds+excluded.seconds,
                    watt_seconds=watt_seconds+excluded.watt_seconds,
                    gpu_seconds=gpu_seconds+excluded.gpu_seconds,
                    gpu_ws=gpu_ws+excluded.gpu_ws,
                    battery_ws=battery_ws+excluded.battery_ws,
                    peak_w=max(peak_w,excluded.peak_w),
                    cpu_seconds=cpu_seconds+excluded.cpu_seconds,
                    cpu_pct_seconds=cpu_pct_seconds+excluded.cpu_pct_seconds,
                    gpu_temp_seconds=gpu_temp_seconds+excluded.gpu_temp_seconds,
                    gpu_temp_c_seconds=gpu_temp_c_seconds+excluded.gpu_temp_c_seconds",
            )?;
            for (&(day, offset), b) in &self.pending_detail {
                stmt.execute(params![
                    day.to_string(),
                    offset,
                    b.seconds,
                    b.watt_seconds,
                    b.gpu_seconds,
                    b.gpu_ws,
                    b.battery_ws,
                    b.peak_w,
                    b.cpu_seconds,
                    b.cpu_pct_seconds,
                    b.gpu_temp_seconds,
                    b.gpu_temp_c_seconds
                ])?;
            }
        }
        tx.commit()?;
        self.pending.clear();
        self.pending_trend.clear();
        self.pending_detail.clear();
        Ok(())
    }

    pub fn days(
        &self,
        first: NaiveDate,
        last: NaiveDate,
    ) -> rusqlite::Result<BTreeMap<NaiveDate, Day>> {
        let mut days = BTreeMap::<NaiveDate, Day>::new();
        if let Some(db) = &self.db {
            {
                let mut stmt = db.prepare_cached(
                    "SELECT day, SUM(watt_seconds), SUM(battery_ws), SUM(seconds), MAX(peak_w)
                    FROM minute_samples WHERE day BETWEEN ? AND ? GROUP BY day",
                )?;
                let mut rows = stmt.query(params![first.to_string(), last.to_string()])?;
                while let Some(row) = rows.next()? {
                    if let Ok(date) = row.get::<_, String>(0)?.parse() {
                        days.insert(
                            date,
                            Day {
                                kwh: row.get::<_, f64>(1)? / KWH,
                                battery_kwh: row.get::<_, f64>(2)? / KWH,
                                seconds: row.get(3)?,
                                peak_w: row.get(4)?,
                                legacy_kwh: 0.0,
                            },
                        );
                    }
                }
            }
            let mut stmt =
                db.prepare_cached("SELECT day,kwh FROM legacy_daily WHERE day BETWEEN ? AND ?")?;
            let mut rows = stmt.query(params![first.to_string(), last.to_string()])?;
            while let Some(row) = rows.next()? {
                if let Ok(day) = row.get::<_, String>(0)?.parse() {
                    days.entry(day).or_default().legacy_kwh = row.get(1)?;
                }
            }
        }
        for (&(_, day), b) in &self.pending {
            if (first..=last).contains(&day) {
                let d = days.entry(day).or_default();
                d.kwh += b.watt_seconds / KWH;
                d.battery_kwh += b.battery_ws / KWH;
                d.seconds += b.seconds;
                d.peak_w = d.peak_w.max(b.peak_w);
            }
        }
        Ok(days)
    }

    pub fn trend(&self, now: i64) -> rusqlite::Result<Vec<(i64, Option<f64>, Option<f64>)>> {
        let last = now.div_euclid(TREND_STEP) * TREND_STEP;
        let first = last - (TREND_SLOTS as i64 - 1) * TREND_STEP;
        let mut slots = [Bucket::default(); TREND_SLOTS];
        if let Some(db) = &self.db {
            let mut stmt = db.prepare_cached(
                "SELECT slot, seconds, watt_seconds, gpu_seconds, gpu_ws
                FROM trend_samples WHERE slot BETWEEN ? AND ?",
            )?;
            let mut rows = stmt.query(params![first, last])?;
            while let Some(row) = rows.next()? {
                let b = &mut slots[((row.get::<_, i64>(0)? - first) / TREND_STEP) as usize];
                b.seconds = row.get(1)?;
                b.watt_seconds = row.get(2)?;
                b.gpu_seconds = row.get(3)?;
                b.gpu_ws = row.get(4)?;
            }
        }
        for (&slot, v) in self.pending_trend.range(first..=last) {
            let b = &mut slots[((slot - first) / TREND_STEP) as usize];
            b.seconds += v.seconds;
            b.watt_seconds += v.watt_seconds;
            b.gpu_seconds += v.gpu_seconds;
            b.gpu_ws += v.gpu_ws;
        }
        Ok(slots
            .iter()
            .enumerate()
            .map(|(i, b)| {
                (
                    first + i as i64 * TREND_STEP,
                    (b.seconds > 0.0).then(|| b.watt_seconds / b.seconds),
                    (b.gpu_seconds > 0.0).then(|| b.gpu_ws / b.gpu_seconds),
                )
            })
            .collect())
    }

    pub fn db_file_size() -> Option<u64> {
        let path = Self::path().ok()?;
        let mut total = fs::metadata(&path).ok()?.len();
        let wal = path.with_extension("sqlite3-wal");
        if let Ok(meta) = fs::metadata(&wal) {
            total += meta.len();
        }
        Some(total)
    }

    pub fn prune_detail_older_than(&mut self, retention_days: u32, today: NaiveDate) -> rusqlite::Result<usize> {
        if retention_days == 0 {
            return Ok(0);
        }
        let cutoff = today
            .checked_sub_days(chrono::Days::new(retention_days as u64))
            .unwrap_or(today);
        if let Some(db) = &mut self.db {
            let deleted = db.execute(
                "DELETE FROM detail_samples WHERE day < ?",
                [cutoff.to_string()],
            )?;
            if deleted > 0 {
                let _ = db.execute_batch("PRAGMA incremental_vacuum; VACUUM;");
            }
            Ok(deleted)
        } else {
            Ok(0)
        }
    }

    pub fn all_days(&self) -> rusqlite::Result<BTreeMap<NaiveDate, Day>> {
        let mut days = BTreeMap::<NaiveDate, Day>::new();
        if let Some(db) = &self.db {
            {
                let mut stmt = db.prepare_cached(
                    "SELECT day, SUM(watt_seconds), SUM(battery_ws), SUM(seconds), MAX(peak_w)
                    FROM minute_samples GROUP BY day",
                )?;
                let mut rows = stmt.query([])?;
                while let Some(row) = rows.next()? {
                    if let Ok(date) = row.get::<_, String>(0)?.parse() {
                        days.insert(
                            date,
                            Day {
                                kwh: row.get::<_, f64>(1)? / KWH,
                                battery_kwh: row.get::<_, f64>(2)? / KWH,
                                seconds: row.get(3)?,
                                peak_w: row.get(4)?,
                                legacy_kwh: 0.0,
                            },
                        );
                    }
                }
            }
            let mut stmt = db.prepare_cached("SELECT day, kwh FROM legacy_daily")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if let Ok(day) = row.get::<_, String>(0)?.parse() {
                    days.entry(day).or_default().legacy_kwh = row.get(1)?;
                }
            }
        }
        for (&(_, day), b) in &self.pending {
            let d = days.entry(day).or_default();
            d.kwh += b.watt_seconds / KWH;
            d.battery_kwh += b.battery_ws / KWH;
            d.seconds += b.seconds;
            d.peak_w = d.peak_w.max(b.peak_w);
        }
        Ok(days)
    }

    pub fn export_daily_csv(&self, path: &Path, price: Option<f64>) -> Result<usize, String> {
        let days = self.all_days().map_err(|e| e.to_string())?;
        let mut out = String::from("\u{feff}date,total_kwh,battery_kwh,legacy_kwh,peak_w,recorded_seconds,estimated_cost\n");
        for (&day, d) in &days {
            let total = d.kwh + d.legacy_kwh;
            let cost = price.map(|p| format!("{:.4}", total * p)).unwrap_or_default();
            out.push_str(&format!(
                "{},{:.6},{:.6},{:.6},{:.2},{:.1},{}\n",
                day, total, d.battery_kwh, d.legacy_kwh, d.peak_w, d.seconds, cost
            ));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(path, out).map_err(|e| e.to_string())?;
        Ok(days.len())
    }

    pub fn export_daily_json(&self, path: &Path, price: Option<f64>) -> Result<usize, String> {
        let days = self.all_days().map_err(|e| e.to_string())?;
        let mut out = String::from("[\n");
        for (idx, (&day, d)) in days.iter().enumerate() {
            let total = d.kwh + d.legacy_kwh;
            let cost_json = price
                .map(|p| format!("{:.4}", total * p))
                .unwrap_or_else(|| "null".to_string());
            let comma = if idx + 1 < days.len() { "," } else { "" };
            out.push_str(&format!(
                "  {{\"date\":\"{}\",\"total_kwh\":{:.6},\"battery_kwh\":{:.6},\"legacy_kwh\":{:.6},\"peak_w\":{:.2},\"recorded_seconds\":{:.1},\"estimated_cost\":{}}}{}\n",
                day, total, d.battery_kwh, d.legacy_kwh, d.peak_w, d.seconds, cost_json, comma
            ));
        }
        out.push_str("]\n");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(path, out).map_err(|e| e.to_string())?;
        Ok(days.len())
    }

    #[allow(dead_code)]
    pub fn day_series(
        &self,
        day: NaiveDate,
        start_min: usize,
        end_min: usize,
        detailed: bool,
    ) -> rusqlite::Result<Vec<(u32, Option<f64>, Option<f64>)>> {
        Ok(self
            .day_detail_series(day, start_min, end_min, detailed)?
            .into_iter()
            .map(|p| (p.offset, p.total_w, p.gpu_w))
            .collect())
    }

    pub fn day_detail_series(
        &self,
        day: NaiveDate,
        start_min: usize,
        end_min: usize,
        detailed: bool,
    ) -> rusqlite::Result<Vec<DetailPoint>> {
        let start_min = start_min.min(1440);
        let end_min = end_min.min(1440).max(start_min);
        if end_min == start_min {
            return Ok(Vec::new());
        }
        let start_sec = (start_min * 60) as u32;
        let end_sec = (end_min * 60) as u32;
        let minute_count = end_min - start_min;
        let (mut slots, step) = if detailed {
            (vec![Bucket::default(); minute_count * 6], DETAIL_STEP)
        } else {
            (vec![Bucket::default(); minute_count], 60)
        };
        let mut is_fallback = vec![false; slots.len()];
        let mut has_detail = vec![false; minute_count];
        if detailed {
            if let Some(db) = &self.db {
                let mut stmt = db.prepare_cached(
                    "SELECT offset, seconds, watt_seconds, gpu_seconds, gpu_ws,
                            battery_ws, peak_w, cpu_seconds, cpu_pct_seconds,
                            gpu_temp_seconds, gpu_temp_c_seconds
                    FROM detail_samples WHERE day = ? AND offset >= ? AND offset < ?",
                )?;
                let mut rows = stmt.query(params![day.to_string(), start_sec, end_sec])?;
                while let Some(row) = rows.next()? {
                    let offset = row.get::<_, i64>(0)?;
                    if offset < start_sec as i64 || offset >= end_sec as i64 {
                        continue;
                    }
                    let relative = (offset as u32 - start_sec) as usize;
                    let slot = relative / DETAIL_STEP as usize;
                    if slot < slots.len() {
                        let values = &mut slots[slot];
                        values.seconds += row.get::<_, f64>(1)?;
                        values.watt_seconds += row.get::<_, f64>(2)?;
                        values.gpu_seconds += row.get::<_, f64>(3)?;
                        values.gpu_ws += row.get::<_, f64>(4)?;
                        values.battery_ws += row.get::<_, f64>(5)?;
                        values.peak_w = values.peak_w.max(row.get::<_, f64>(6)?);
                        values.cpu_seconds += row.get::<_, f64>(7)?;
                        values.cpu_pct_seconds += row.get::<_, f64>(8)?;
                        values.gpu_temp_seconds += row.get::<_, f64>(9)?;
                        values.gpu_temp_c_seconds += row.get::<_, f64>(10)?;
                        has_detail[(relative / 60).min(minute_count - 1)] = true;
                    }
                }
            }
            for (&(pending_day, offset), bucket) in &self.pending_detail {
                if pending_day != day || offset < start_sec || offset >= end_sec {
                    continue;
                }
                let relative = (offset - start_sec) as usize;
                let slot = relative / DETAIL_STEP as usize;
                if slot < slots.len() {
                    let values = &mut slots[slot];
                    values.seconds += bucket.seconds;
                    values.watt_seconds += bucket.watt_seconds;
                    values.gpu_seconds += bucket.gpu_seconds;
                    values.gpu_ws += bucket.gpu_ws;
                    values.battery_ws += bucket.battery_ws;
                    values.peak_w = values.peak_w.max(bucket.peak_w);
                    values.cpu_seconds += bucket.cpu_seconds;
                    values.cpu_pct_seconds += bucket.cpu_pct_seconds;
                    values.gpu_temp_seconds += bucket.gpu_temp_seconds;
                    values.gpu_temp_c_seconds += bucket.gpu_temp_c_seconds;
                    has_detail[(relative / 60).min(minute_count - 1)] = true;
                }
            }
        }
        let mut minute_slots = vec![Bucket::default(); minute_count];
        if let Some(db) = &self.db {
            let mut stmt = db.prepare_cached(
                "SELECT minute, seconds, watt_seconds, battery_ws, gpu_seconds, gpu_ws, peak_w
                FROM minute_samples WHERE day = ?",
            )?;
            let mut rows = stmt.query([day.to_string()])?;
            while let Some(row) = rows.next()? {
                let Some(second) = minute_second_of_day(row.get::<_, i64>(0)?) else {
                    continue;
                };
                if second >= start_sec && second < end_sec {
                    let index = ((second - start_sec) / 60) as usize;
                    if index < minute_slots.len() {
                        let bucket = &mut minute_slots[index];
                        bucket.seconds += row.get::<_, f64>(1)?;
                        bucket.watt_seconds += row.get::<_, f64>(2)?;
                        bucket.battery_ws += row.get::<_, f64>(3)?;
                        bucket.gpu_seconds += row.get::<_, f64>(4)?;
                        bucket.gpu_ws += row.get::<_, f64>(5)?;
                        bucket.peak_w = bucket.peak_w.max(row.get::<_, f64>(6)?);
                    }
                }
            }
        }
        for (&(minute, pending_day), bucket) in &self.pending {
            if pending_day != day {
                continue;
            }
            let Some(second) = minute_second_of_day(minute) else {
                continue;
            };
            if second >= start_sec && second < end_sec {
                let index = ((second - start_sec) / 60) as usize;
                if index < minute_slots.len() {
                    let values = &mut minute_slots[index];
                    values.seconds += bucket.seconds;
                    values.watt_seconds += bucket.watt_seconds;
                    values.battery_ws += bucket.battery_ws;
                    values.gpu_seconds += bucket.gpu_seconds;
                    values.gpu_ws += bucket.gpu_ws;
                    values.peak_w = values.peak_w.max(bucket.peak_w);
                }
            }
        }
        if detailed {
            let per_minute = (60 / DETAIL_STEP) as usize;
            for (minute, bucket) in minute_slots.iter().enumerate() {
                if has_detail[minute] || bucket.seconds <= 0.0 {
                    continue;
                }
                for offset in 0..per_minute {
                    let slot = minute * per_minute + offset;
                    if slot < slots.len() {
                        slots[slot] = *bucket;
                        is_fallback[slot] = true;
                    }
                }
            }
        } else {
            for (index, bucket) in minute_slots.iter().enumerate() {
                slots[index].seconds += bucket.seconds;
                slots[index].watt_seconds += bucket.watt_seconds;
                slots[index].battery_ws += bucket.battery_ws;
                slots[index].gpu_seconds += bucket.gpu_seconds;
                slots[index].gpu_ws += bucket.gpu_ws;
                slots[index].peak_w = slots[index].peak_w.max(bucket.peak_w);
            }
        }
        Ok(slots
            .iter()
            .enumerate()
            .map(|(index, bucket)| DetailPoint {
                offset: start_sec + index as u32 * step,
                total_w: (bucket.seconds > 0.0).then(|| bucket.watt_seconds / bucket.seconds),
                gpu_w: (bucket.gpu_seconds > 0.0).then(|| bucket.gpu_ws / bucket.gpu_seconds),
                cpu_pct: (bucket.cpu_seconds > 0.0)
                    .then(|| bucket.cpu_pct_seconds / bucket.cpu_seconds),
                gpu_temp_c: (bucket.gpu_temp_seconds > 0.0)
                    .then(|| bucket.gpu_temp_c_seconds / bucket.gpu_temp_seconds),
                battery_frac: (bucket.watt_seconds > 0.0)
                    .then(|| (bucket.battery_ws / bucket.watt_seconds).clamp(0.0, 1.0)),
                is_fallback: is_fallback[index],
            })
            .collect())
    }
}

fn parse_watts(raw: &str) -> Option<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 10_000.0)
}

fn minute_second_of_day(minute: i64) -> Option<u32> {
    let local = DateTime::from_timestamp(minute * 60, 0)?.with_timezone(&Local);
    Some(local.hour() * 3600 + local.minute() * 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    #[test]
    fn energy_splits_at_boundary_and_does_not_count_sleep() {
        let mut state = EnergyState {
            db: None,
            pending: BTreeMap::new(),
            pending_trend: BTreeMap::new(),
            pending_detail: BTreeMap::new(),
            error: None,
        };
        let end = DateTime::from_timestamp(1_800_000_001, 0).unwrap();
        state.record(end - TimeDelta::seconds(2), end, 2.0, 100.0, None, true);
        assert_eq!(state.pending.len(), 2);
        assert!(state
            .pending
            .values()
            .all(|v| v.watt_seconds == 100.0 && v.battery_ws == 100.0));
        state.record(end, end + TimeDelta::seconds(60), 60.0, 100.0, None, false);
        assert_eq!(state.pending.values().map(|v| v.seconds).sum::<f64>(), 2.0);
        let plot = state.trend(end.timestamp()).unwrap();
        assert_eq!(plot[59].1, Some(100.0));
        assert_eq!(plot[59].2, None);
        assert_eq!(plot[57].1, None);
    }

    #[test]
    fn day_series_places_minutes_and_keeps_unrecorded_minutes_empty() {
        use chrono::TimeZone;
        let local = Local
            .with_ymd_and_hms(2026, 5, 3, 10, 20, 0)
            .earliest()
            .unwrap();
        let start = local.with_timezone(&Utc);
        let day = local.date_naive();
        let mut state = EnergyState {
            db: Some(EnergyState::open(Path::new(":memory:")).unwrap()),
            pending: BTreeMap::new(),
            pending_trend: BTreeMap::new(),
            pending_detail: BTreeMap::new(),
            error: None,
        };
        state.record(
            start,
            start + TimeDelta::seconds(4),
            4.0,
            80.0,
            Some(20.0),
            false,
        );
        state.flush().unwrap();
        let next = start + TimeDelta::minutes(2);
        state.record(next, next + TimeDelta::seconds(4), 4.0, 60.0, None, false);
        let trend = state.day_series(day, 0, 1440, false).unwrap();
        assert_eq!(trend.len(), 1440);
        assert_eq!(trend[10 * 60 + 19].1, None);
        assert_eq!(trend[10 * 60 + 20].1, Some(80.0));
        assert_eq!(trend[10 * 60 + 20].2, Some(20.0));
        assert_eq!(trend[10 * 60 + 21].1, None);
        assert_eq!(trend[10 * 60 + 22].1, Some(60.0));
        assert_eq!(trend[10 * 60 + 22].2, None);

        let detail = state
            .day_series(day, 10 * 60 + 20, 10 * 60 + 23, true)
            .unwrap();
        assert_eq!(detail.len(), 18);
        assert_eq!(detail[0].0, (10 * 60 + 20) * 60);
        assert_eq!(detail[0].1, Some(80.0));
        assert_eq!(detail[0].2, Some(20.0));
        assert_eq!(detail[1].1, None);
        assert_eq!(detail[6].1, None);
        assert_eq!(detail[12].1, Some(60.0));
        assert_eq!(detail[12].2, None);

        let old_minute = local
            .with_minute(25)
            .unwrap()
            .with_timezone(&Utc)
            .timestamp()
            / 60;
        state
            .db
            .as_ref()
            .unwrap()
            .execute(
                "INSERT INTO minute_samples VALUES (?, ?, 60, 5400, 0, 0, 0, 90)",
                params![old_minute, day.to_string()],
            )
            .unwrap();
        let fallback = state
            .day_series(day, 10 * 60 + 25, 10 * 60 + 26, true)
            .unwrap();
        assert_eq!(fallback.len(), 6);
        assert_eq!(fallback[0].0, (10 * 60 + 25) * 60);
        assert!(fallback.iter().all(|point| point.1 == Some(90.0)));
        assert!(fallback.iter().all(|point| point.2.is_none()));
    }

    #[test]
    fn settings_default_and_roundtrip() {
        let mut state = EnergyState {
            db: Some(EnergyState::open(Path::new(":memory:")).unwrap()),
            pending: BTreeMap::new(),
            pending_trend: BTreeMap::new(),
            pending_detail: BTreeMap::new(),
            error: None,
        };
        assert_eq!(state.load_settings().unwrap(), Settings::default());
        let expected = Settings {
            start_hidden: true,
            close_to_tray: false,
            electricity_price: Some(0.65),
            model_laptop: Some(false),
            model_base_w: Some(50.0),
            model_cpu_load_w: Some(110.0),
            model_gpu_load_w: Some(160.0),
            theme: ThemeMode::Dark,
            lang: Lang::En,
            tray_numeric_icon: false,
            mini_bar: true,
            retention_days: 90,
        };
        state.save_settings(expected).unwrap();
        assert_eq!(state.load_settings().unwrap(), expected);
        state.save_settings(Settings::default()).unwrap();
        assert_eq!(state.load_settings().unwrap(), Settings::default());
    }

    #[test]
    fn detail_extended_metrics_retention_and_exports() {
        use chrono::TimeZone;
        let local = Local
            .with_ymd_and_hms(2026, 5, 3, 14, 0, 0)
            .earliest()
            .unwrap();
        let start = local.with_timezone(&Utc);
        let day = local.date_naive();
        let mut state = EnergyState {
            db: Some(EnergyState::open(Path::new(":memory:")).unwrap()),
            pending: BTreeMap::new(),
            pending_trend: BTreeMap::new(),
            pending_detail: BTreeMap::new(),
            error: None,
        };
        state.record_full(
            start,
            start + TimeDelta::seconds(4),
            4.0,
            40.0,
            Some(12.0),
            true,
            Some(35.0),
            Some(62.5),
        );
        state.flush().unwrap();
        let series = state.day_detail_series(day, 14 * 60, 14 * 60 + 2, true).unwrap();
        assert_eq!(series[0].cpu_pct, Some(35.0));
        assert_eq!(series[0].gpu_temp_c, Some(62.5));
        assert_eq!(series[0].battery_frac, Some(1.0));
        assert!(!series[0].is_fallback);

        // Pruning old detail preserves minute_samples total
        let removed = state
            .prune_detail_older_than(30, day + TimeDelta::days(60))
            .unwrap();
        assert_eq!(removed, 1);
        assert!(state.days(day, day).unwrap()[&day].kwh > 0.0);

        // Fallback flag is set when detail was pruned
        let fallback = state.day_detail_series(day, 14 * 60, 14 * 60 + 1, true).unwrap();
        assert!(fallback[0].is_fallback);

        // Export CSV & JSON round-trip check
        let tmp = std::env::temp_dir().join("pm_p2_export_test");
        let csv_path = tmp.join("daily.csv");
        let json_path = tmp.join("daily.json");
        assert!(state.export_daily_csv(&csv_path, Some(0.6)).unwrap() >= 1);
        assert!(state.export_daily_json(&json_path, Some(0.6)).unwrap() >= 1);
        assert!(fs::read_to_string(&csv_path).unwrap().contains("2026-05-03"));
        assert!(fs::read_to_string(&json_path).unwrap().contains("\"date\":\"2026-05-03\""));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn trend_retains_ten_minutes_and_preserves_gaps() {
        let mut state = EnergyState {
            db: Some(EnergyState::open(Path::new(":memory:")).unwrap()),
            pending: BTreeMap::new(),
            pending_trend: BTreeMap::new(),
            pending_detail: BTreeMap::new(),
            error: None,
        };
        let now = 1_800_000_001;
        for offset in [-600, -590, -10, 0] {
            let start = DateTime::from_timestamp(now + offset, 0).unwrap();
            state.record(start, start + TimeDelta::seconds(1), 1.0, 50.0, None, false);
        }
        state.flush().unwrap();
        let trend = state.trend(now).unwrap();
        assert_eq!(trend.len(), 60);
        assert_eq!(trend[0], (now - 591, Some(50.0), None));
        assert!(trend[1..58].iter().all(|point| point.1.is_none()));
        assert_eq!(trend[59], (now - 1, Some(50.0), None));
        let count: i64 = state
            .db
            .as_ref()
            .unwrap()
            .query_row("SELECT count(*) FROM trend_samples", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 3);
    }

    #[test]
    fn assigns_energy_to_both_local_days_at_midnight() {
        use chrono::TimeZone;
        let local = Local
            .with_ymd_and_hms(2026, 1, 15, 0, 0, 0)
            .earliest()
            .unwrap();
        let midnight = local.with_timezone(&Utc);
        let today = local.date_naive();
        let yesterday = today.pred_opt().unwrap();
        let mut state = EnergyState {
            db: None,
            pending: BTreeMap::new(),
            pending_trend: BTreeMap::new(),
            pending_detail: BTreeMap::new(),
            error: None,
        };
        state.record(
            midnight - TimeDelta::seconds(1),
            midnight + TimeDelta::seconds(1),
            2.0,
            360.0,
            None,
            false,
        );
        let daily = state.days(yesterday, today).unwrap();
        assert_eq!(daily[&yesterday].kwh, 0.0001);
        assert_eq!(daily[&today].kwh, 0.0001);
    }

    #[test]
    fn flush_merges_buckets_without_double_counting() {
        let db = EnergyState::open(Path::new(":memory:")).unwrap();
        let mut state = EnergyState {
            db: Some(db),
            pending: BTreeMap::new(),
            pending_trend: BTreeMap::new(),
            pending_detail: BTreeMap::new(),
            error: None,
        };
        let start = DateTime::from_timestamp(1_800_000_001, 0).unwrap();
        let day = start.with_timezone(&Local).date_naive();
        for i in 0..2 {
            let at = start + TimeDelta::seconds(i);
            state.record(
                at,
                at + TimeDelta::seconds(1),
                1.0,
                120.0,
                Some(30.0),
                i == 0,
            );
            assert_eq!(state.days(day, day).unwrap()[&day].seconds, (i + 1) as f64);
            state.flush().unwrap();
        }
        let d = state.days(day, day).unwrap()[&day];
        assert_eq!(d.kwh, 240.0 / KWH);
        assert_eq!(d.battery_kwh, 120.0 / KWH);
        assert_eq!(d.peak_w, 120.0);
        assert_eq!(state.trend(start.timestamp()).unwrap()[59].2, Some(30.0));
        let (count, seconds, watts): (i64, f64, f64) = state
            .db
            .as_ref()
            .unwrap()
            .query_row(
                "SELECT COUNT(*), SUM(seconds), SUM(watt_seconds) FROM detail_samples WHERE day = ?",
                [day.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((count, seconds, watts), (1, 2.0, 240.0));
    }
}
