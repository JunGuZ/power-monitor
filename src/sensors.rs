use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_REMOTE, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows_sys::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, D3DKMT_ADAPTER_PERFDATA,
    D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO,
    KMTQAITYPE_ADAPTERPERFDATA, KMTQAITYPE_ADAPTERTYPE, KMTQUERYADAPTERINFOTYPE,
};
use windows_sys::Win32::Foundation::{FreeLibrary, FILETIME, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W,
    PDH_FMT_DOUBLE, PDH_MORE_DATA,
};
use windows_sys::Win32::System::Power::{
    CallNtPowerInformation, GetSystemPowerStatus, SystemBatteryState, SYSTEM_BATTERY_STATE,
    SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Debug)]
pub struct GpuReading {
    pub name: String,
    pub usage_pct: Option<f64>,
    pub power_w: Option<f64>,
    pub temp_c: Option<f64>,
    pub vendor_id: u32,
    pub luid: u64,
}

/// Optional user overrides configured from the Settings UI.
/// Priority: UI override > environment variable > built-in default.
#[derive(Clone, Copy, Debug, Default)]
pub struct ModelOverrides {
    pub laptop: Option<bool>,
    pub base_w: Option<f64>,
    pub cpu_load_w: Option<f64>,
    pub gpu_load_w: Option<f64>,
}

/// Model coefficients are estimates, in watts. GPU telemetry is added separately.
#[derive(Clone, Copy, Debug)]
pub struct PowerModelInputs {
    pub base_w: f64,
    pub cpu_load_w: f64,
    pub gpu_load_w: f64,
    pub laptop: bool,
}

impl PowerModelInputs {
    pub fn defaults(laptop: bool) -> (f64, f64, f64) {
        if laptop {
            (12.0, 38.0, 35.0)
        } else {
            (45.0, 95.0, 120.0)
        }
    }

    fn resolve(laptop: bool, env: &ModelOverrides, ui: &ModelOverrides) -> Self {
        let (def_base, def_cpu, def_gpu) = Self::defaults(laptop);
        Self {
            base_w: ui.base_w.or(env.base_w).unwrap_or(def_base),
            cpu_load_w: ui.cpu_load_w.or(env.cpu_load_w).unwrap_or(def_cpu),
            gpu_load_w: ui.gpu_load_w.or(env.gpu_load_w).unwrap_or(def_gpu),
            laptop,
        }
    }
}

fn read_env_overrides() -> ModelOverrides {
    fn watts(key: &str) -> Option<f64> {
        std::env::var(key)
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 10_000.0)
    }
    let laptop = match std::env::var("POWER_MONITOR_FORM_FACTOR").ok().as_deref() {
        Some("laptop") => Some(true),
        Some("desktop") => Some(false),
        _ => None,
    };
    ModelOverrides {
        laptop,
        base_w: watts("POWER_MONITOR_BASE_W"),
        cpu_load_w: watts("POWER_MONITOR_CPU_LOAD_W"),
        gpu_load_w: watts("POWER_MONITOR_GPU_LOAD_W"),
    }
}

#[derive(Clone, Debug)]
pub struct SensorSnapshot {
    pub total_w: f64,
    /// Sum of available adapter power telemetry. None means no adapter reported watts.
    /// This can be partial when some adapters lack a power sensor.
    pub gpu_w: Option<f64>,
    pub cpu_pct: Option<f64>,
    pub battery_power: bool,
    pub on_battery: Option<bool>,
    pub gpus: Vec<GpuReading>,
    pub model_inputs: PowerModelInputs,
}

const NVIDIA_VENDOR: u32 = 0x10de;
const SOFTWARE_OR_INDIRECT: u32 = (1 << 2) | (1 << 6);

struct AdapterHandle(u32);

impl AdapterHandle {
    fn open(luid: u64) -> Option<Self> {
        let mut args = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: windows_sys::Win32::Foundation::LUID {
                LowPart: luid as u32,
                HighPart: (luid >> 32) as i32,
            },
            hAdapter: 0,
        };
        (unsafe { D3DKMTOpenAdapterFromLuid(&mut args) } == 0).then(|| Self(args.hAdapter))
    }

    fn query<T>(&self, kind: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> bool {
        let mut args = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.0,
            Type: kind,
            pPrivateDriverData: (data as *mut T).cast(),
            PrivateDriverDataSize: size_of::<T>() as u32,
        };
        unsafe { D3DKMTQueryAdapterInfo(&mut args) == 0 }
    }

    fn temperature(&self) -> Option<f64> {
        let mut data: D3DKMT_ADAPTER_PERFDATA = unsafe { zeroed() };
        (self.query(KMTQAITYPE_ADAPTERPERFDATA, &mut data)
            && (1..=1500).contains(&data.Temperature))
        .then(|| data.Temperature as f64 / 10.0)
    }
}

impl Drop for AdapterHandle {
    fn drop(&mut self) {
        unsafe {
            D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.0 });
        }
    }
}

fn enumerate_adapters() -> Vec<GpuReading> {
    let mut adapters = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return adapters;
        };
        let mut index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            index += 1;
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE | DXGI_ADAPTER_FLAG_REMOTE).0 as u32 != 0 {
                continue;
            }
            let luid =
                ((desc.AdapterLuid.HighPart as u32 as u64) << 32) | desc.AdapterLuid.LowPart as u64;
            if let Some(handle) = AdapterHandle::open(luid) {
                let mut adapter_type = 0u32;
                if handle.query(KMTQAITYPE_ADAPTERTYPE, &mut adapter_type)
                    && adapter_type & SOFTWARE_OR_INDIRECT != 0
                {
                    continue;
                }
            }
            let end = desc
                .Description
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(desc.Description.len());
            adapters.push(GpuReading {
                name: String::from_utf16_lossy(&desc.Description[..end]),
                usage_pct: None,
                power_w: None,
                temp_c: None,
                vendor_id: desc.VendorId,
                luid,
            });
        }
    }
    adapters
}

struct GpuEngineSampler {
    query: isize,
    counter: isize,
}

impl GpuEngineSampler {
    fn new() -> Option<Self> {
        unsafe {
            let mut query = 0;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut sampler = Self { query, counter: 0 };
            let path: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage\0"
                .encode_utf16()
                .collect();
            if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut sampler.counter) != 0 {
                return None;
            }
            // Rate counters require a baseline. New instances remain unavailable until primed.
            PdhCollectQueryData(query);
            Some(sampler)
        }
    }

    fn sample(&mut self) -> HashMap<u64, f64> {
        let result = HashMap::new();
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return result;
            }
            // Re-probe on each retry because instances may appear while allocating.
            for _ in 0..3 {
                let mut bytes = 0;
                let mut count = 0;
                // PDH_FMT_NOCAP100 is 0x8000 in pdh.h. Preserve process values
                // before summing each engine and clamping its final percentage.
                let format = PDH_FMT_DOUBLE | 0x8000;
                let status = PdhGetFormattedCounterArrayW(
                    self.counter,
                    format,
                    &mut bytes,
                    &mut count,
                    std::ptr::null_mut(),
                );
                if status != PDH_MORE_DATA || bytes == 0 || bytes > 64 * 1024 * 1024 {
                    return result;
                }
                // u64 storage provides alignment for PDH items and their f64 union.
                let words = (bytes as usize).div_ceil(size_of::<u64>());
                let mut storage = vec![0u64; words];
                let items = storage.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
                let capacity = bytes;
                let status = PdhGetFormattedCounterArrayW(
                    self.counter,
                    format,
                    &mut bytes,
                    &mut count,
                    items,
                );
                if status == PDH_MORE_DATA {
                    continue;
                }
                if status != 0
                    || count as usize > capacity as usize / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
                {
                    return result;
                }
                let mut engines: HashMap<(u64, u32, u32), f64> = HashMap::new();
                for item in std::slice::from_raw_parts(items, count as usize) {
                    if !matches!(
                        item.FmtValue.CStatus,
                        PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                    ) {
                        continue;
                    }
                    let value = item.FmtValue.Anonymous.doubleValue;
                    if !value.is_finite() || value < 0.0 || item.szName.is_null() {
                        continue;
                    }
                    // Names live inside the returned buffer. Bound UTF-16 reads to it.
                    let start = item.szName as usize;
                    let buffer_start = storage.as_ptr() as usize;
                    let buffer_end = buffer_start + capacity as usize;
                    if start < buffer_start || start >= buffer_end || start % 2 != 0 {
                        continue;
                    }
                    let name = std::slice::from_raw_parts(item.szName, (buffer_end - start) / 2);
                    let Some(end) = name.iter().position(|c| *c == 0) else {
                        continue;
                    };
                    if let Some(key) = engine_key(&String::from_utf16_lossy(&name[..end])) {
                        *engines.entry(key).or_default() += value;
                    }
                }
                return busiest_engines(engines);
            }
        }
        result
    }
}

impl Drop for GpuEngineSampler {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

fn busiest_engines(engines: HashMap<(u64, u32, u32), f64>) -> HashMap<u64, f64> {
    let mut result = HashMap::new();
    // Processes share an engine. Different engines can run concurrently.
    for ((luid, _, _), value) in engines {
        let busiest = result.entry(luid).or_insert(0.0_f64);
        *busiest = busiest.max(value.clamp(0.0, 100.0));
    }
    result
}

fn engine_key(name: &str) -> Option<(u64, u32, u32)> {
    // pid_N_luid_0xHIGH_0xLOW_phys_N_eng_N_engtype_3D
    let (_, tail) = name.split_once("_luid_")?;
    let mut parts = tail.split('_');
    let high = u32::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()?;
    let low = u32::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()?;
    if parts.next()? != "phys" {
        return None;
    }
    let physical = parts.next()?.parse().ok()?;
    if parts.next()? != "eng" {
        return None;
    }
    let engine = parts.next()?.parse().ok()?;
    Some((((high as u64) << 32) | low as u64, physical, engine))
}

type NvmlDevice = *mut c_void;
type NvmlInit = unsafe extern "C" fn() -> i32;
type NvmlShutdown = unsafe extern "C" fn() -> i32;
type NvmlCount = unsafe extern "C" fn(*mut u32) -> i32;
type NvmlHandle = unsafe extern "C" fn(u32, *mut NvmlDevice) -> i32;
type NvmlPower = unsafe extern "C" fn(NvmlDevice, *mut u32) -> i32;
type NvmlTemperature = unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> i32;
type NvmlUuid = unsafe extern "C" fn(NvmlDevice, *mut u8, u32) -> i32;

struct Library(HMODULE);
impl Library {
    fn load_system(name: &str) -> Option<Self> {
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // Constrain both the DLL and its dependency resolution to System32.
        let module = unsafe { LoadLibraryExW(name.as_ptr(), 0, LOAD_LIBRARY_SEARCH_SYSTEM32) };
        (module != 0).then(|| Self(module))
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

// NVML does not expose a documented LUID API. The NVIDIA CUDA driver exposes
// both the Windows graphics LUID and the same GPU UUID used by NVML. Join by
// UUID, not by ordinal, name, or an incomplete PCI address.
fn cuda_luids() -> Option<HashMap<[u8; 16], Vec<u64>>> {
    type Init = unsafe extern "system" fn(u32) -> i32;
    type Count = unsafe extern "system" fn(*mut i32) -> i32;
    type Device = unsafe extern "system" fn(*mut i32, i32) -> i32;
    type GetLuid = unsafe extern "system" fn(*mut u8, *mut u32, i32) -> i32;
    type GetUuid = unsafe extern "system" fn(*mut [u8; 16], i32) -> i32;

    let library = Library::load_system("nvcuda.dll")?;
    let module = library.0;
    unsafe {
        let init: Init = std::mem::transmute(GetProcAddress(module, b"cuInit\0".as_ptr())?);
        let count: Count =
            std::mem::transmute(GetProcAddress(module, b"cuDeviceGetCount\0".as_ptr())?);
        let device: Device =
            std::mem::transmute(GetProcAddress(module, b"cuDeviceGet\0".as_ptr())?);
        let get_luid: GetLuid =
            std::mem::transmute(GetProcAddress(module, b"cuDeviceGetLuid\0".as_ptr())?);
        let get_uuid: GetUuid = std::mem::transmute(
            GetProcAddress(module, b"cuDeviceGetUuid_v2\0".as_ptr())
                .or_else(|| GetProcAddress(module, b"cuDeviceGetUuid\0".as_ptr()))?,
        );
        let mut count_out = 0;
        if init(0) != 0 || count(&mut count_out) != 0 {
            return None;
        }
        let mut luids: HashMap<[u8; 16], Vec<u64>> = HashMap::new();
        for index in 0..count_out {
            let mut handle = 0;
            let mut luid = [0; 8];
            let mut node_mask = 0;
            let mut uuid = [0; 16];
            if device(&mut handle, index) == 0
                && get_luid(luid.as_mut_ptr(), &mut node_mask, handle) == 0
                && node_mask != 0
                && get_uuid(&mut uuid, handle) == 0
            {
                luids
                    .entry(uuid)
                    .or_default()
                    .push(u64::from_le_bytes(luid));
            }
        }
        Some(luids)
    }
}

fn parse_nvml_uuid(bytes: &[u8]) -> Option<[u8; 16]> {
    let end = bytes.iter().position(|&c| c == 0)?;
    let text = std::str::from_utf8(&bytes[..end])
        .ok()?
        .strip_prefix("GPU-")?;
    let mut parts = text.split('-');
    let mut result = [0; 16];
    let mut index = 0;
    for length in [8, 4, 4, 4, 12] {
        let part = parts.next()?;
        if part.len() != length || !part.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        for i in (0..length).step_by(2) {
            result[index] = u8::from_str_radix(&part[i..i + 2], 16).ok()?;
            index += 1;
        }
    }
    parts.next().is_none().then_some(result)
}

struct NvmlReader {
    _library: Library,
    shutdown: NvmlShutdown,
    power: Option<NvmlPower>,
    temperature: Option<NvmlTemperature>,
    devices: HashMap<u64, NvmlDevice>,
}

impl NvmlReader {
    fn new(adapters: &[GpuReading]) -> Option<Self> {
        if !adapters.iter().any(|a| a.vendor_id == NVIDIA_VENDOR) {
            return None;
        }
        let luids = cuda_luids()?;
        unsafe {
            let library = Library::load_system("nvml.dll")?;
            let module = library.0;
            let init: NvmlInit =
                std::mem::transmute(GetProcAddress(module, b"nvmlInit_v2\0".as_ptr())?);
            let shutdown: NvmlShutdown =
                std::mem::transmute(GetProcAddress(module, b"nvmlShutdown\0".as_ptr())?);
            let count_fn: NvmlCount =
                std::mem::transmute(GetProcAddress(module, b"nvmlDeviceGetCount_v2\0".as_ptr())?);
            let handle_fn: NvmlHandle = std::mem::transmute(GetProcAddress(
                module,
                b"nvmlDeviceGetHandleByIndex_v2\0".as_ptr(),
            )?);
            let get_uuid: NvmlUuid =
                std::mem::transmute(GetProcAddress(module, b"nvmlDeviceGetUUID\0".as_ptr())?);
            let power = GetProcAddress(module, b"nvmlDeviceGetPowerUsage\0".as_ptr())
                .map(|f| std::mem::transmute::<_, NvmlPower>(f));
            let temperature = GetProcAddress(module, b"nvmlDeviceGetTemperature\0".as_ptr())
                .map(|f| std::mem::transmute::<_, NvmlTemperature>(f));
            if init() != 0 {
                return None;
            }
            let mut reader = Self {
                _library: library,
                shutdown,
                power,
                temperature,
                devices: HashMap::new(),
            };
            let mut count = 0;
            if count_fn(&mut count) != 0 {
                return Some(reader);
            }
            let mut matches: HashMap<u64, Vec<NvmlDevice>> = HashMap::new();
            for index in 0..count {
                let mut device = std::ptr::null_mut();
                let mut uuid_text = [0; 80];
                if handle_fn(index, &mut device) != 0
                    || device.is_null()
                    || get_uuid(device, uuid_text.as_mut_ptr(), uuid_text.len() as u32) != 0
                {
                    continue;
                }
                let Some(uuid) = parse_nvml_uuid(&uuid_text) else {
                    continue;
                };
                let Some(luid_matches) = luids.get(&uuid) else {
                    continue;
                };
                if luid_matches.len() != 1 {
                    continue;
                }
                let luid = luid_matches[0];
                if adapters
                    .iter()
                    .filter(|a| a.vendor_id == NVIDIA_VENDOR && a.luid == luid)
                    .count()
                    == 1
                {
                    matches.entry(luid).or_default().push(device);
                }
            }
            for (luid, devices) in matches {
                if devices.len() == 1 {
                    reader.devices.insert(luid, devices[0]);
                }
            }
            Some(reader)
        }
    }

    fn read(&self, luid: u64) -> (Option<f64>, Option<f64>) {
        let Some(&device) = self.devices.get(&luid) else {
            return (None, None);
        };
        unsafe {
            let mut mw = 0;
            let power = self
                .power
                .and_then(|f| (f(device, &mut mw) == 0).then_some(mw as f64 / 1000.0));
            let mut degrees = 0;
            let temperature = self
                .temperature
                .and_then(|f| (f(device, 0, &mut degrees) == 0).then_some(degrees as f64));
            (power, temperature)
        }
    }
}
impl Drop for NvmlReader {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
        }
        // The library field drops after shutdown and releases the DLL reference.
    }
}

pub struct CpuSampler {
    previous: Option<(u64, u64, u64)>,
}
impl CpuSampler {
    pub fn new() -> Self {
        let mut sampler = Self { previous: None };
        sampler.sample();
        sampler
    }
    pub fn sample(&mut self) -> Option<f64> {
        unsafe {
            let mut idle: FILETIME = zeroed();
            let mut kernel: FILETIME = zeroed();
            let mut user: FILETIME = zeroed();
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
                return None;
            }
            fn ticks(t: FILETIME) -> u64 {
                ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
            }
            let current = (ticks(idle), ticks(kernel), ticks(user));
            let previous = self.previous.replace(current)?;
            let idle = current.0.checked_sub(previous.0)?;
            let total = current
                .1
                .checked_sub(previous.1)?
                .checked_add(current.2.checked_sub(previous.2)?)?;
            if total == 0 {
                return None;
            }
            Some((total.saturating_sub(idle) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
        }
    }
}

struct BatteryReading {
    watts: Option<f64>,
    on_battery: Option<bool>,
    present: Option<bool>,
}
fn read_battery() -> BatteryReading {
    unsafe {
        let mut state: SYSTEM_BATTERY_STATE = zeroed();
        let valid = CallNtPowerInformation(
            SystemBatteryState,
            std::ptr::null(),
            0,
            &mut state as *mut _ as *mut c_void,
            size_of::<SYSTEM_BATTERY_STATE>() as u32,
        ) == 0;
        let mut status: SYSTEM_POWER_STATUS = zeroed();
        let power_status = GetSystemPowerStatus(&mut status) != 0;
        let on_battery = if power_status {
            match status.ACLineStatus {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            }
        } else {
            None
        }
        .or_else(|| (valid && state.BatteryPresent != 0).then_some(state.AcOnLine == 0));
        let present = if valid {
            Some(state.BatteryPresent != 0)
        } else if power_status && status.BatteryFlag != 255 {
            Some(status.BatteryFlag & 128 == 0)
        } else {
            None
        };
        // The signed rate is negative when discharging. Reject unknown sentinels
        // and a positive (charging) rate inconsistent with the state flags.
        let rate = state.Rate as i32;
        let watts = if valid
            && state.BatteryPresent != 0
            && state.AcOnLine == 0
            && state.Discharging != 0
            && rate != i32::MIN
            && rate != -1
            && rate <= 0
            && on_battery != Some(false)
        {
            Some(rate.unsigned_abs() as f64 / 1000.0)
        } else {
            None
        };
        BatteryReading {
            watts,
            on_battery,
            present,
        }
    }
}

pub struct SensorHub {
    adapters: Vec<GpuReading>,
    adapter_handles: Vec<Option<AdapterHandle>>,
    nvml: Option<NvmlReader>,
    gpu_engines: Option<GpuEngineSampler>,
    cpu: CpuSampler,
    env_overrides: ModelOverrides,
    ui_overrides: ModelOverrides,
}
impl SensorHub {
    pub fn new() -> Self {
        let adapters = enumerate_adapters();
        let adapter_handles = adapters
            .iter()
            .map(|a| AdapterHandle::open(a.luid))
            .collect();
        let nvml = NvmlReader::new(&adapters);
        Self {
            adapters,
            adapter_handles,
            nvml,
            gpu_engines: GpuEngineSampler::new(),
            cpu: CpuSampler::new(),
            env_overrides: read_env_overrides(),
            ui_overrides: ModelOverrides::default(),
        }
    }
    pub fn set_overrides(&mut self, overrides: ModelOverrides) {
        self.ui_overrides = overrides;
    }
    pub fn sample(&mut self) -> SensorSnapshot {
        let cpu_pct = self.cpu.sample();
        let battery = read_battery();
        let laptop = self
            .ui_overrides
            .laptop
            .or(self.env_overrides.laptop)
            .unwrap_or_else(|| battery.present.unwrap_or(false));
        let model_inputs =
            PowerModelInputs::resolve(laptop, &self.env_overrides, &self.ui_overrides);
        let usage = self
            .gpu_engines
            .as_mut()
            .map(|s| s.sample())
            .unwrap_or_default();
        let gpus: Vec<GpuReading> = self
            .adapters
            .iter()
            .zip(self.adapter_handles.iter())
            .map(|(adapter, handle)| {
                let mut reading = adapter.clone();
                reading.usage_pct = usage.get(&reading.luid).copied();
                reading.temp_c = handle.as_ref().and_then(|h| h.temperature());
                if let Some(nvml) = &self.nvml {
                    let (power, temperature) = nvml.read(reading.luid);
                    if power.is_some() {
                        reading.power_w = power;
                    }
                    if temperature.is_some() {
                        reading.temp_c = temperature;
                    }
                }
                reading
            })
            .collect();
        let gpu_w = gpus.iter().filter_map(|g| g.power_w).reduce(|a, b| a + b);
        let modeled_gpu_w = gpus
            .iter()
            .filter(|g| g.power_w.is_none())
            .map(|g| model_inputs.gpu_load_w * g.usage_pct.unwrap_or(0.0) / 100.0)
            .sum::<f64>();
        let modeled_cpu_other =
            model_inputs.base_w + model_inputs.cpu_load_w * cpu_pct.unwrap_or(0.0) / 100.0;
        // Battery draw remains the unmodified battery-side measurement, even when
        // independent GPU sampling reports more watts during a transient.
        let total_w = battery
            .watts
            .unwrap_or(modeled_cpu_other + gpu_w.unwrap_or(0.0) + modeled_gpu_w);
        SensorSnapshot {
            total_w,
            gpu_w,
            cpu_pct,
            battery_power: battery.watts.is_some(),
            on_battery: battery.on_battery,
            gpus,
            model_inputs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_busiest_engine_per_adapter() {
        let entries = [
            (
                "pid_1_luid_0xfffffffe_0x00000031_phys_0_eng_0_engtype_3D",
                30.0,
            ),
            (
                "pid_2_luid_0xfffffffe_0x00000031_phys_0_eng_0_engtype_3D",
                40.0,
            ),
            (
                "pid_2_luid_0xfffffffe_0x00000031_phys_0_eng_1_engtype_Copy",
                60.0,
            ),
            (
                "pid_2_luid_0xfffffffe_0x00000031_phys_1_eng_0_engtype_3D",
                55.0,
            ),
            (
                "pid_3_luid_0x00000000_0x00000032_phys_0_eng_0_engtype_3D",
                0.0,
            ),
        ];
        let mut engines = HashMap::new();
        for (name, value) in entries {
            *engines.entry(engine_key(name).unwrap()).or_default() += value;
        }
        let usage = busiest_engines(engines);
        assert_eq!(usage[&0xffff_fffe_0000_0031], 70.0);
        assert_eq!(usage[&0x32], 0.0);
        assert!(!usage.contains_key(&0x33));
        assert_eq!(engine_key("unexpected instance"), None);
    }

    #[test]
    fn parses_nvml_gpu_uuid_in_cuda_byte_order() {
        assert_eq!(
            parse_nvml_uuid(b"GPU-00112233-4455-6677-8899-aabbccddeeff\0"),
            Some([
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff,
            ]),
        );
        assert_eq!(
            parse_nvml_uuid(b"MIG-00112233-4455-6677-8899-aabbccddeeff\0"),
            None
        );
    }
}
