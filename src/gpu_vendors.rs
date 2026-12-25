//! Zero-admin dynamic GPU telemetry for AMD Radeon (ADL2 via `atiadlxx.dll`) and
//! Intel Graphics / Arc (IGCL via `ControlLib.dll`), implemented cleanly against the
//! published GPUOpen ADL and Intel IGCL C specifications.
//!
//! All libraries are loaded dynamically at runtime with RAII cleanup (`Drop`). On machines
//! without the vendor DLL (or when a discrete NVIDIA GPU is already measured via NVML),
//! callers keep using NVML or fall back to PDH `\GPU Engine(*)`.

use crate::power::GpuSource;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr;
use std::time::Instant;
use windows::core::{s, w};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

// =============================================================================
// Public Reading & Selection Logic
// =============================================================================

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VendorGpuReading {
    pub source: GpuSource,
    pub power_w: Option<f64>,
    pub util_pct: Option<f64>,
    pub temp_c: Option<f64>,
    pub name: Option<String>,
    pub is_discrete: bool,
}

/// Selects the primary GPU reading while preventing double-counting of integrated APUs
/// whose power draw is already included in the CPU RAPL package counter.
///
/// Priority:
/// 1. Active NVIDIA NVML reading (always treated as discrete).
/// 2. First discrete AMD ADL2 or Intel IGCL GPU.
/// 3. Integrated AMD/Intel GPU only when no discrete GPU is present — and its wattage is
///    suppressed when `cpu_rapl_active` is `true` so APU package power is never counted twice.
pub fn select_gpu_reading(
    nvml: Option<VendorGpuReading>,
    vendor_gpus: &[VendorGpuReading],
    cpu_rapl_active: bool,
) -> Option<VendorGpuReading> {
    if let Some(nv) = nvml {
        return Some(nv);
    }
    if let Some(dgpu) = vendor_gpus.iter().find(|g| g.is_discrete) {
        return Some(dgpu.clone());
    }
    if let Some(igpu) = vendor_gpus.first() {
        let mut chosen = igpu.clone();
        if cpu_rapl_active {
            chosen.power_w = None;
        }
        return Some(chosen);
    }
    None
}

/// Distinguishes integrated APUs/SoC graphics from discrete GPUs by vendor adapter name
/// (plus Intel's explicit `CTL_ADAPTER_PROPERTIES_FLAG_INTEGRATED` flag when known).
pub(crate) fn classify_amd_is_discrete(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    // Common AMD integrated graphics names (Ryzen 7000/8000/9000 & Vega APU families).
    if low == "amd radeon(tm) graphics"
        || low == "amd radeon graphics"
        || low.contains("radeon(tm) vega")
        || low.contains("radeon vega")
        || low.contains("radeon 610m")
        || low.contains("radeon 660m")
        || low.contains("radeon 680m")
        || low.contains("radeon 740m")
        || low.contains("radeon 760m")
        || low.contains("radeon 780m")
        || low.contains("radeon 860m")
        || low.contains("radeon 880m")
        || low.contains("radeon 890m")
        || low.contains("radeon 8060s")
        || low.contains("radeon 8050s")
        || low.contains("radeon 8040s")
    {
        return false;
    }
    // Discrete Radeon RX / PRO / Instinct lines (and explicit numbered desktop/mobile RX SKUs).
    low.contains("rx ")
        || low.contains("radeon pro")
        || low.contains("instinct")
        || low.contains("firepro")
        || low.contains("vii")
        || low.contains("r9 ")
        || low.contains("r7 ")
}

fn c_buf_to_string(buf: &[c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .trim()
        .to_string()
}

/// Owned dynamic DLL wrapper ensuring `FreeLibrary` runs strictly on drop.
struct OwnedLib(HMODULE);

impl Drop for OwnedLib {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = FreeLibrary(self.0);
            }
        }
    }
}

// =============================================================================
// AMD Display Library (ADL2) — `atiadlxx.dll` (GPUOpen ADL SDK v18 ABI)
// =============================================================================

const ADL_MAX_PATH: usize = 256;
const ADL_OK: c_int = 0;
const ADL_PMLOG_MAX_SENSORS: usize = 256;
const ADL_PMLOG_TEMPERATURE_EDGE: usize = 8;
const ADL_PMLOG_INFO_ACTIVITY_GFX: usize = 19;
const ADL_PMLOG_ASIC_POWER: usize = 23;
const ADL_PMLOG_BOARD_POWER: usize = 73;

type AdlMainMallocCallback = unsafe extern "C" fn(c_int) -> *mut c_void;
type FnAdl2MainControlCreate =
    unsafe extern "C" fn(AdlMainMallocCallback, c_int, *mut *mut c_void) -> c_int;
type FnAdl2MainControlDestroy = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnAdl2AdapterNumberOfAdaptersGet = unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int;
type FnAdl2AdapterAdapterInfoGet =
    unsafe extern "C" fn(*mut c_void, *mut AdlAdapterInfo, c_int) -> c_int;
type FnAdl2NewQueryPmLogDataGet =
    unsafe extern "C" fn(*mut c_void, c_int, *mut AdlPmLogDataOutput) -> c_int;

#[repr(C)]
#[derive(Clone, Copy)]
struct AdlAdapterInfo {
    i_size: c_int,
    i_adapter_index: c_int,
    str_udid: [c_char; ADL_MAX_PATH],
    i_bus_number: c_int,
    i_device_number: c_int,
    i_function_number: c_int,
    i_vendor_id: c_int,
    str_adapter_name: [c_char; ADL_MAX_PATH],
    str_display_name: [c_char; ADL_MAX_PATH],
    i_present: c_int,
    i_exist: c_int,
    str_driver_path: [c_char; ADL_MAX_PATH],
    str_driver_path_ext: [c_char; ADL_MAX_PATH],
    str_pnp_string: [c_char; ADL_MAX_PATH],
    i_os_display_index: c_int,
}

impl Default for AdlAdapterInfo {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AdlSingleSensorData {
    supported: c_int,
    value: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AdlPmLogDataOutput {
    size: c_int,
    sensors: [AdlSingleSensorData; ADL_PMLOG_MAX_SENSORS],
}

impl Default for AdlPmLogDataOutput {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

/// Allocator callback matching `ADL_MAIN_MALLOC_CALLBACK` using the C runtime `malloc`
/// linked by MSVC (`ucrtbase`) so ADL2 can safely release buffers with its own `free`.
unsafe extern "C" fn adl_malloc(size: c_int) -> *mut c_void {
    extern "C" {
        fn malloc(size: usize) -> *mut c_void;
    }
    if size <= 0 {
        return ptr::null_mut();
    }
    malloc(size as usize)
}

#[derive(Clone)]
struct AdlAdapterMeta {
    index: c_int,
    name: String,
    is_discrete: bool,
}

struct AmdAdlProbe {
    _lib: OwnedLib,
    ctx: *mut c_void,
    fn_destroy: FnAdl2MainControlDestroy,
    fn_pmlog: FnAdl2NewQueryPmLogDataGet,
    adapters: Vec<AdlAdapterMeta>,
}

// SAFETY: ADL2 context handle is owned solely by `HardwareSampler`'s single sampler thread.
unsafe impl Send for AmdAdlProbe {}

impl Drop for AmdAdlProbe {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe {
                let _ = (self.fn_destroy)(self.ctx);
            }
            self.ctx = ptr::null_mut();
        }
    }
}

impl AmdAdlProbe {
    fn try_init() -> Option<Self> {
        // F-20: search System32 directly to prevent DLL planting when running elevated.
        let lib_handle =
            unsafe { LoadLibraryExW(w!("atiadlxx.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .ok()?;
        let lib = OwnedLib(lib_handle);

        let fn_create: FnAdl2MainControlCreate =
            unsafe { std::mem::transmute(GetProcAddress(lib.0, s!("ADL2_Main_Control_Create"))?) };
        let fn_destroy: FnAdl2MainControlDestroy =
            unsafe { std::mem::transmute(GetProcAddress(lib.0, s!("ADL2_Main_Control_Destroy"))?) };
        let fn_num: FnAdl2AdapterNumberOfAdaptersGet = unsafe {
            std::mem::transmute(GetProcAddress(lib.0, s!("ADL2_Adapter_NumberOfAdapters_Get"))?)
        };
        let fn_info: FnAdl2AdapterAdapterInfoGet =
            unsafe { std::mem::transmute(GetProcAddress(lib.0, s!("ADL2_Adapter_AdapterInfo_Get"))?) };
        let fn_pmlog: FnAdl2NewQueryPmLogDataGet =
            unsafe { std::mem::transmute(GetProcAddress(lib.0, s!("ADL2_New_QueryPMLogData_Get"))?) };

        let mut ctx: *mut c_void = ptr::null_mut();
        if unsafe { fn_create(adl_malloc, 1, &mut ctx) } != ADL_OK || ctx.is_null() {
            return None;
        }

        let mut probe = Self {
            _lib: lib,
            ctx,
            fn_destroy,
            fn_pmlog,
            adapters: Vec::new(),
        };

        let mut num_adapters: c_int = 0;
        if unsafe { fn_num(probe.ctx, &mut num_adapters) } != ADL_OK
            || num_adapters <= 0
            || num_adapters > 64
        {
            return None;
        }

        let mut infos = vec![
            AdlAdapterInfo {
                i_size: std::mem::size_of::<AdlAdapterInfo>() as c_int,
                ..Default::default()
            };
            num_adapters as usize
        ];
        let info_bytes = (infos.len() * std::mem::size_of::<AdlAdapterInfo>()) as c_int;
        if unsafe { fn_info(probe.ctx, infos.as_mut_ptr(), info_bytes) } != ADL_OK {
            return None;
        }

        // Deduplicate by physical `(bus, device, function)` so multi-display logical entries
        // don't query the same GPU chip multiple times.
        let mut seen_bdf = Vec::<(c_int, c_int, c_int)>::new();
        for info in &infos {
            if info.i_vendor_id != 1002 && info.i_vendor_id != 0x1002 {
                continue;
            }
            if info.i_exist == 0 {
                continue;
            }
            let bdf = (info.i_bus_number, info.i_device_number, info.i_function_number);
            if seen_bdf.contains(&bdf) {
                continue;
            }
            seen_bdf.push(bdf);
            let name = c_buf_to_string(&info.str_adapter_name);
            let is_discrete = classify_amd_is_discrete(&name);
            probe.adapters.push(AdlAdapterMeta {
                index: info.i_adapter_index,
                name,
                is_discrete,
            });
        }

        if probe.adapters.is_empty() {
            return None;
        }
        Some(probe)
    }

    fn sample(&self, out: &mut Vec<VendorGpuReading>) {
        for adp in &self.adapters {
            let mut data = AdlPmLogDataOutput {
                size: std::mem::size_of::<AdlPmLogDataOutput>() as c_int,
                ..Default::default()
            };
            if unsafe { (self.fn_pmlog)(self.ctx, adp.index, &mut data) } != ADL_OK {
                continue;
            }

            let read_sensor = |idx: usize| -> Option<f64> {
                let s = data.sensors.get(idx)?;
                if s.supported != 0 {
                    Some(s.value as f64)
                } else {
                    None
                }
            };

            let board_w = read_sensor(ADL_PMLOG_BOARD_POWER).filter(|&v| v > 0.0 && v < 1500.0);
            let asic_w = read_sensor(ADL_PMLOG_ASIC_POWER).filter(|&v| v > 0.0 && v < 1500.0);
            let power_w = board_w.or(asic_w);
            let util_pct = read_sensor(ADL_PMLOG_INFO_ACTIVITY_GFX).map(|v| v.clamp(0.0, 100.0));
            let temp_c = read_sensor(ADL_PMLOG_TEMPERATURE_EDGE).filter(|&v| (0.0..=130.0).contains(&v));

            if power_w.is_some() || util_pct.is_some() || temp_c.is_some() {
                out.push(VendorGpuReading {
                    source: GpuSource::Adl,
                    power_w,
                    util_pct,
                    temp_c,
                    name: (!adp.name.is_empty()).then(|| adp.name.clone()),
                    is_discrete: adp.is_discrete,
                });
            }
        }
    }
}

// =============================================================================
// Intel Graphics Control Library (IGCL) — `ControlLib.dll` (IGCL v1.1 ABI)
// =============================================================================

const CTL_RESULT_SUCCESS: u32 = 0;
const CTL_IMPL_VERSION_1_1: u32 = (1 << 16) | 1;
const CTL_INIT_FLAG_USE_LEVEL_ZERO: u32 = 1;
const CTL_MAX_DEVICE_NAME_LEN: usize = 100;
const CTL_MAX_RESERVED_SIZE: usize = 108;
const CTL_ADAPTER_PROPERTIES_FLAG_INTEGRATED: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CtlApplicationId {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CtlInitArgs {
    size: u32,
    version: u8,
    app_version: u32,
    flags: u32,
    supported_version: u32,
    application_uid: CtlApplicationId,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CtlFirmwareVersion {
    major_version: u64,
    minor_version: u64,
    build_number: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CtlAdapterBdf {
    bus: u8,
    device: u8,
    function: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CtlDeviceAdapterProperties {
    size: u32,
    version: u8,
    p_device_id: *mut c_void,
    device_id_size: u32,
    device_type: u32,
    supported_subfunction_flags: u32,
    driver_version: u64,
    firmware_version: CtlFirmwareVersion,
    pci_vendor_id: u32,
    pci_device_id: u32,
    rev_id: u32,
    num_eus_per_sub_slice: u32,
    num_sub_slices_per_slice: u32,
    num_slices: u32,
    name: [c_char; CTL_MAX_DEVICE_NAME_LEN],
    graphics_adapter_properties: u32,
    frequency: u32,
    pci_subsys_id: u16,
    pci_subsys_vendor_id: u16,
    adapter_bdf: CtlAdapterBdf,
    num_xe_cores: u32,
    reserved: [c_char; CTL_MAX_RESERVED_SIZE],
}

impl Default for CtlDeviceAdapterProperties {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CtlPowerEnergyCounter {
    size: u32,
    version: u8,
    energy: u64,    // microjoules (monotonic)
    timestamp: u64, // microseconds (monotonic)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CtlEngineStats {
    size: u32,
    version: u8,
    active_time: u64, // microseconds (monotonic)
    timestamp: u64,   // microseconds (monotonic)
}

type FnCtlInit = unsafe extern "C" fn(*mut CtlInitArgs, *mut *mut c_void) -> u32;
type FnCtlClose = unsafe extern "C" fn(*mut c_void) -> u32;
type FnCtlEnumerateDevices = unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> u32;
type FnCtlGetDeviceProperties =
    unsafe extern "C" fn(*mut c_void, *mut CtlDeviceAdapterProperties) -> u32;
type FnCtlEnumPowerDomains = unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> u32;
type FnCtlPowerGetEnergyCounter =
    unsafe extern "C" fn(*mut c_void, *mut CtlPowerEnergyCounter) -> u32;
type FnCtlEnumEngineGroups = unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> u32;
type FnCtlEngineGetActivity = unsafe extern "C" fn(*mut c_void, *mut CtlEngineStats) -> u32;

struct IgclDeviceState {
    name: String,
    is_discrete: bool,
    power_handles: Vec<*mut c_void>,
    engine_handles: Vec<*mut c_void>,
    prev_energy: HashMap<usize, (u64, u64)>,
    prev_engine: HashMap<usize, (u64, u64)>,
}

struct IntelIgclProbe {
    _lib: OwnedLib,
    api_handle: *mut c_void,
    fn_close: FnCtlClose,
    fn_energy: Option<FnCtlPowerGetEnergyCounter>,
    fn_engine_activity: Option<FnCtlEngineGetActivity>,
    devices: Vec<IgclDeviceState>,
}

// SAFETY: Owned exclusively by `HardwareSampler`'s single sampler thread.
unsafe impl Send for IntelIgclProbe {}

impl Drop for IntelIgclProbe {
    fn drop(&mut self) {
        if !self.api_handle.is_null() {
            unsafe {
                let _ = (self.fn_close)(self.api_handle);
            }
            self.api_handle = ptr::null_mut();
        }
    }
}

impl IntelIgclProbe {
    fn try_init() -> Option<Self> {
        // F-20: search System32 directly to prevent DLL planting when running elevated.
        let lib_handle =
            unsafe { LoadLibraryExW(w!("ControlLib.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .ok()?;
        let lib = OwnedLib(lib_handle);

        let fn_init: FnCtlInit =
            unsafe { std::mem::transmute(GetProcAddress(lib.0, s!("ctlInit"))?) };
        let fn_close: FnCtlClose =
            unsafe { std::mem::transmute(GetProcAddress(lib.0, s!("ctlClose"))?) };
        let fn_enum_dev: FnCtlEnumerateDevices =
            unsafe { std::mem::transmute(GetProcAddress(lib.0, s!("ctlEnumerateDevices"))?) };
        let fn_dev_props: FnCtlGetDeviceProperties =
            unsafe { std::mem::transmute(GetProcAddress(lib.0, s!("ctlGetDeviceProperties"))?) };
        let fn_enum_pwr: Option<FnCtlEnumPowerDomains> = unsafe {
            GetProcAddress(lib.0, s!("ctlEnumPowerDomains")).map(|p| std::mem::transmute(p))
        };
        let fn_energy: Option<FnCtlPowerGetEnergyCounter> = unsafe {
            GetProcAddress(lib.0, s!("ctlPowerGetEnergyCounter")).map(|p| std::mem::transmute(p))
        };
        let fn_enum_eng: Option<FnCtlEnumEngineGroups> = unsafe {
            GetProcAddress(lib.0, s!("ctlEnumEngineGroups")).map(|p| std::mem::transmute(p))
        };
        let fn_engine_activity: Option<FnCtlEngineGetActivity> = unsafe {
            GetProcAddress(lib.0, s!("ctlEngineGetActivity")).map(|p| std::mem::transmute(p))
        };

        let mut args = CtlInitArgs {
            size: std::mem::size_of::<CtlInitArgs>() as u32,
            version: 0,
            app_version: CTL_IMPL_VERSION_1_1,
            flags: CTL_INIT_FLAG_USE_LEVEL_ZERO,
            supported_version: 0,
            application_uid: CtlApplicationId::default(),
        };
        let mut api_handle: *mut c_void = ptr::null_mut();
        if unsafe { fn_init(&mut args, &mut api_handle) } != CTL_RESULT_SUCCESS
            || api_handle.is_null()
        {
            return None;
        }

        let mut probe = Self {
            _lib: lib,
            api_handle,
            fn_close,
            fn_energy,
            fn_engine_activity,
            devices: Vec::new(),
        };

        let mut dev_count: u32 = 0;
        if unsafe { fn_enum_dev(probe.api_handle, &mut dev_count, ptr::null_mut()) }
            != CTL_RESULT_SUCCESS
            || dev_count == 0
            || dev_count > 16
        {
            return None;
        }
        let mut dev_handles = vec![ptr::null_mut::<c_void>(); dev_count as usize];
        if unsafe { fn_enum_dev(probe.api_handle, &mut dev_count, dev_handles.as_mut_ptr()) }
            != CTL_RESULT_SUCCESS
        {
            return None;
        }

        for h_dev in dev_handles.into_iter().take(dev_count as usize) {
            if h_dev.is_null() {
                continue;
            }
            let mut props = CtlDeviceAdapterProperties {
                size: std::mem::size_of::<CtlDeviceAdapterProperties>() as u32,
                version: 0,
                ..Default::default()
            };
            if unsafe { fn_dev_props(h_dev, &mut props) } != CTL_RESULT_SUCCESS {
                continue;
            }
            // Only Intel PCI vendor (0x8086).
            if props.pci_vendor_id != 0x8086 {
                continue;
            }
            let name = c_buf_to_string(&props.name);
            let is_integrated =
                (props.graphics_adapter_properties & CTL_ADAPTER_PROPERTIES_FLAG_INTEGRATED) != 0;

            let mut power_handles = Vec::new();
            if let Some(ep) = fn_enum_pwr {
                let mut pc: u32 = 0;
                if unsafe { ep(h_dev, &mut pc, ptr::null_mut()) } == CTL_RESULT_SUCCESS
                    && pc > 0
                    && pc <= 16
                {
                    let mut hs = vec![ptr::null_mut::<c_void>(); pc as usize];
                    if unsafe { ep(h_dev, &mut pc, hs.as_mut_ptr()) } == CTL_RESULT_SUCCESS {
                        power_handles = hs
                            .into_iter()
                            .take(pc as usize)
                            .filter(|p| !p.is_null())
                            .collect();
                    }
                }
            }

            let mut engine_handles = Vec::new();
            if let Some(ee) = fn_enum_eng {
                let mut ec: u32 = 0;
                if unsafe { ee(h_dev, &mut ec, ptr::null_mut()) } == CTL_RESULT_SUCCESS
                    && ec > 0
                    && ec <= 16
                {
                    let mut hs = vec![ptr::null_mut::<c_void>(); ec as usize];
                    if unsafe { ee(h_dev, &mut ec, hs.as_mut_ptr()) } == CTL_RESULT_SUCCESS {
                        engine_handles = hs
                            .into_iter()
                            .take(ec as usize)
                            .filter(|p| !p.is_null())
                            .collect();
                    }
                }
            }

            if !power_handles.is_empty() || !engine_handles.is_empty() {
                probe.devices.push(IgclDeviceState {
                    name,
                    is_discrete: !is_integrated,
                    power_handles,
                    engine_handles,
                    prev_energy: HashMap::new(),
                    prev_engine: HashMap::new(),
                });
            }
        }

        if probe.devices.is_empty() {
            return None;
        }
        Some(probe)
    }

    fn sample(&mut self, out: &mut Vec<VendorGpuReading>) {
        for dev in &mut self.devices {
            let mut max_w: Option<f64> = None;
            if let Some(fn_energy) = self.fn_energy {
                for &h in &dev.power_handles {
                    let mut ec = CtlPowerEnergyCounter {
                        size: std::mem::size_of::<CtlPowerEnergyCounter>() as u32,
                        version: 0,
                        energy: 0,
                        timestamp: 0,
                    };
                    if unsafe { fn_energy(h, &mut ec) } != CTL_RESULT_SUCCESS {
                        continue;
                    }
                    let key = h as usize;
                    if let Some((pe, pt)) = dev.prev_energy.insert(key, (ec.energy, ec.timestamp)) {
                        if ec.energy >= pe && ec.timestamp > pt {
                            let de_uj = (ec.energy - pe) as f64;
                            let dt_us = (ec.timestamp - pt) as f64;
                            let w = de_uj / dt_us; // uJ / us == W
                            if w.is_finite() && (0.0..=1500.0).contains(&w) {
                                max_w = Some(max_w.map_or(w, |m| m.max(w)));
                            }
                        }
                    }
                }
            }

            let mut max_util: Option<f64> = None;
            if let Some(fn_eng) = self.fn_engine_activity {
                for &h in &dev.engine_handles {
                    let mut st = CtlEngineStats {
                        size: std::mem::size_of::<CtlEngineStats>() as u32,
                        version: 0,
                        active_time: 0,
                        timestamp: 0,
                    };
                    if unsafe { fn_eng(h, &mut st) } != CTL_RESULT_SUCCESS {
                        continue;
                    }
                    let key = h as usize;
                    if let Some((pa, pt)) =
                        dev.prev_engine.insert(key, (st.active_time, st.timestamp))
                    {
                        if st.active_time >= pa && st.timestamp > pt {
                            let da = (st.active_time - pa) as f64;
                            let dt = (st.timestamp - pt) as f64;
                            let pct = (da / dt * 100.0).clamp(0.0, 100.0);
                            if pct.is_finite() {
                                max_util = Some(max_util.map_or(pct, |m| m.max(pct)));
                            }
                        }
                    }
                }
            }

            if max_w.is_some() || max_util.is_some() {
                out.push(VendorGpuReading {
                    source: GpuSource::Igcl,
                    power_w: max_w.map(|w| (w * 100.0).round() / 100.0),
                    util_pct: max_util.map(|u| (u * 10.0).round() / 10.0),
                    temp_c: None,
                    name: (!dev.name.is_empty()).then(|| dev.name.clone()),
                    is_discrete: dev.is_discrete,
                });
            }
        }
    }
}

// =============================================================================
// Combined Lazy Probe Manager
// =============================================================================

pub struct VendorGpuProbe {
    amd: Option<AmdAdlProbe>,
    intel: Option<IntelIgclProbe>,
    tried_init: bool,
    last_retry: Instant,
    scratch: Vec<VendorGpuReading>,
}

impl Default for VendorGpuProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl VendorGpuProbe {
    pub fn new() -> Self {
        Self {
            amd: None,
            intel: None,
            tried_init: false,
            last_retry: Instant::now(),
            scratch: Vec::with_capacity(4),
        }
    }

    pub fn has_any(&self) -> bool {
        self.amd.is_some() || self.intel.is_some()
    }

    /// Queries non-NVIDIA vendor GPU APIs (AMD ADL2 & Intel IGCL). Safe to call even when neither
    /// DLL is present; initialization runs lazily once (with a 60 s retry if both were absent).
    pub fn sample_all(&mut self) -> &[VendorGpuReading] {
        if !self.tried_init || (!self.has_any() && self.last_retry.elapsed().as_secs() >= 60) {
            self.tried_init = true;
            self.last_retry = Instant::now();
            if self.amd.is_none() {
                self.amd = AmdAdlProbe::try_init();
            }
            if self.intel.is_none() {
                self.intel = IntelIgclProbe::try_init();
            }
        }

        self.scratch.clear();
        if let Some(ref amd) = self.amd {
            amd.sample(&mut self.scratch);
        }
        if let Some(ref mut intel) = self.intel {
            intel.sample(&mut self.scratch);
        }
        &self.scratch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amd_discrete_vs_integrated_classification() {
        assert!(!classify_amd_is_discrete("AMD Radeon(TM) Graphics"));
        assert!(!classify_amd_is_discrete("AMD Radeon 780M"));
        assert!(!classify_amd_is_discrete("AMD Radeon(TM) Vega 8 Graphics"));
        assert!(!classify_amd_is_discrete(""));
        assert!(classify_amd_is_discrete("AMD Radeon RX 7900 XTX"));
        assert!(classify_amd_is_discrete("AMD Radeon PRO W7800"));
        assert!(classify_amd_is_discrete("Radeon RX 6700 XT"));
    }

    #[test]
    fn select_gpu_reading_prefers_nvml_then_discrete_and_guards_rapl_double_count() {
        let nvml = VendorGpuReading {
            source: GpuSource::Nvml,
            power_w: Some(28.5),
            util_pct: Some(15.0),
            temp_c: Some(36.0),
            name: Some("RTX 4070 Ti SUPER".into()),
            is_discrete: true,
        };
        let amd_igpu = VendorGpuReading {
            source: GpuSource::Adl,
            power_w: Some(6.2),
            util_pct: Some(1.0),
            temp_c: Some(44.0),
            name: Some("AMD Radeon(TM) Graphics".into()),
            is_discrete: false,
        };
        let intel_arc = VendorGpuReading {
            source: GpuSource::Igcl,
            power_w: Some(45.0),
            util_pct: Some(33.0),
            temp_c: None,
            name: Some("Intel(R) Arc(TM) A770".into()),
            is_discrete: true,
        };

        // 1. NVML always wins over integrated AMD APU.
        let picked = select_gpu_reading(Some(nvml.clone()), std::slice::from_ref(&amd_igpu), true).unwrap();
        assert_eq!(picked.source, GpuSource::Nvml);
        assert_eq!(picked.power_w, Some(28.5));

        // 2. Without NVML, discrete Intel Arc wins over integrated AMD APU and keeps power even with RAPL.
        let picked =
            select_gpu_reading(None, &[amd_igpu.clone(), intel_arc.clone()], true).unwrap();
        assert_eq!(picked.source, GpuSource::Igcl);
        assert_eq!(picked.power_w, Some(45.0));

        // 3. Integrated GPU alone suppresses power when CPU RAPL package is active (no double-count!).
        let picked_rapl = select_gpu_reading(None, std::slice::from_ref(&amd_igpu), true).unwrap();
        assert_eq!(picked_rapl.source, GpuSource::Adl);
        assert_eq!(picked_rapl.power_w, None);
        assert_eq!(picked_rapl.util_pct, Some(1.0));

        // 4. Integrated GPU without CPU RAPL keeps its measured wattage.
        let picked_no_rapl = select_gpu_reading(None, &[amd_igpu], false).unwrap();
        assert_eq!(picked_no_rapl.power_w, Some(6.2));

        // 5. Empty input yields None.
        assert!(select_gpu_reading(None, &[], true).is_none());
    }

    #[test]
    fn vendor_struct_sizes_match_c_abi_expectations() {
        // AdapterInfo: 6*4 bytes ints (size/idx/bdf/vendor) + 2*4 (present/exist) + 1*4 (os_idx) + 6*256 char arrays = 1572
        assert_eq!(
            std::mem::size_of::<AdlAdapterInfo>(),
            9 * 4 + 6 * ADL_MAX_PATH
        );
        assert_eq!(
            std::mem::size_of::<AdlPmLogDataOutput>(),
            4 + ADL_PMLOG_MAX_SENSORS * 8
        );
        assert_eq!(std::mem::size_of::<CtlPowerEnergyCounter>(), 24);
        assert_eq!(std::mem::size_of::<CtlEngineStats>(), 24);
        assert_eq!(std::mem::size_of::<CtlInitArgs>(), 36);
    }
}
