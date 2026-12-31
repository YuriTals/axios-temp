//! Sensores da CPU: temperatura e potência (Ryzen e Intel, via PawnIO) e
//! uso/clock por núcleo (contadores do Windows, sem driver).

use std::arch::x86_64::__cpuid;
use std::ptr::{null, null_mut};
use std::time::Instant;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue,
    PdhOpenQueryW,
};
use windows_sys::Win32::System::SystemInformation::{
    GetLogicalProcessorInformation, RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentThread, ReleaseMutex, SetThreadAffinityMask, WaitForSingleObject,
};

use crate::pawnio::{OpenError, PawnIo};
use crate::win::{self, wide};

static AMD_MODULE: &[u8] = include_bytes!("../assets/pawnio/AMDFamily17.bin");
static INTEL_MODULE: &[u8] = include_bytes!("../assets/pawnio/IntelMSR.bin");

// Mesmos registradores usados pelo k10temp (Linux) e pelo LibreHardwareMonitor.
const SMN_TCTL: u32 = 0x0005_9800;
const SMN_CCD_ZEN2_3: u32 = 0x0005_9954;
const SMN_CCD_ZEN4_5: u32 = 0x0005_9B08;
/// Deixa o contador passar de 100% (turbo); falta no windows-sys.
const PDH_FMT_NOCAP100: u32 = 0x8000;
const MSR_PWR_UNIT: u32 = 0xC001_0299;
const MSR_PKG_ENERGY: u32 = 0xC001_029B;

// Intel: os mesmos do coretemp e do intel_rapl (Linux).
const MSR_CORE_THERM: u32 = 0x19C;
const MSR_TEMP_TARGET: u32 = 0x1A2;
const MSR_PKG_THERM: u32 = 0x1B1;
const MSR_INTEL_PWR_UNIT: u32 = 0x606;
const MSR_INTEL_PKG_ENERGY: u32 = 0x611;
/// Limite térmico dos Intel que não informam o próprio (anteriores a 2008).
const DEFAULT_TJ_MAX: f32 = 100.0;

/// Temperatura Tctl: bits 31:21, passo de 0,125 °C, com faixa deslocada em
/// 49 °C quando RANGE_SEL ou TJ_SEL estão ligados.
pub fn decode_tctl(raw: u32) -> f32 {
    let t = (raw >> 21) as f32 * 0.125;
    let shifted = raw & 0x8_0000 != 0 || raw & 0x3_0000 == 0x3_0000;
    if shifted { t - 49.0 } else { t }
}

/// Temperatura de um chiplet (CCD); `None` se ele não existir.
pub fn decode_ccd(raw: u32) -> Option<f32> {
    let v = raw & 0xFFF;
    let t = v as f32 * 0.125 - 305.0;
    (v != 0 && t < 125.0).then_some(t)
}

/// Limite térmico (TjMax) da Intel, bits 23:16.
pub fn decode_tj_max(raw: u64) -> f32 {
    match (raw >> 16) & 0xFF {
        0 => DEFAULT_TJ_MAX,
        t => t as f32,
    }
}

/// A Intel informa quantos graus faltam para o limite, bits 22:16.
pub fn decode_intel_temp(raw: u64, tj_max: f32) -> f32 {
    tj_max - ((raw >> 16) & 0x7F) as f32
}

/// Temperatura de um núcleo; `None` se o bit 31 não marca a leitura como válida.
pub fn decode_intel_core(raw: u64, tj_max: f32) -> Option<f32> {
    (raw & 0x8000_0000 != 0).then(|| decode_intel_temp(raw, tj_max))
}

/// Os primeiros Ryzen reportam Tctl acima da temperatura real.
fn tctl_offset(name: &str) -> f32 {
    if ["1600X", "1700X", "1800X"].iter().any(|m| name.contains(m)) {
        -20.0
    } else if name.contains("2700X") {
        -10.0
    } else if name.contains("Threadripper 19") || name.contains("Threadripper 29") {
        -27.0
    } else {
        0.0
    }
}

/// Potência média entre duas leituras do contador de energia de 32 bits.
pub fn package_watts(unit_raw: u64, prev: u32, now: u32, seconds: f64) -> Option<f32> {
    let joules = 0.5f64.powi(((unit_raw >> 8) & 0x1F) as i32);
    (seconds > 0.0).then(|| (now.wrapping_sub(prev) as f64 * joules / seconds) as f32)
}

fn family_model() -> (u32, u32) {
    let eax = __cpuid(1).eax;
    let (base_family, base_model) = ((eax >> 8) & 0xF, (eax >> 4) & 0xF);
    if base_family == 0xF {
        (base_family + ((eax >> 20) & 0xFF), (((eax >> 16) & 0xF) << 4) | base_model)
    } else {
        (base_family, base_model)
    }
}

fn is_amd() -> bool {
    let v = __cpuid(0);
    (v.ebx, v.edx, v.ecx) == (0x6874_7541, 0x6974_6E65, 0x444D_4163)
}

fn is_intel() -> bool {
    let v = __cpuid(0);
    (v.ebx, v.edx, v.ecx) == (0x756E_6547, 0x4965_6E69, 0x6C65_746E)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Ok,
    DriverMissing,
    NeedsAdmin,
    Unsupported,
    Error(String),
}

#[derive(Debug, Clone, Default)]
pub struct CoreLoad {
    pub load: f32,
    pub mhz: f32,
}

/// Mutex que os monitores de hardware usam entre si para não misturar
/// acessos ao par índice/dado do barramento PCI.
struct PciMutex(HANDLE);

impl PciMutex {
    fn with<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        match unsafe { WaitForSingleObject(self.0, 100) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => {}
            _ => return None,
        }
        let out = f();
        unsafe { ReleaseMutex(self.0) };
        Some(out)
    }
}

impl Drop for PciMutex {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Debug, Default)]
pub struct Thermal {
    pub temp: Option<f32>,
    pub ccds: Vec<f32>,
    pub watts: Option<f32>,
}

/// O sensor da CPU desta máquina.
pub enum Sensor {
    Ryzen(Ryzen),
    Intel(Intel),
}

impl Sensor {
    pub fn open(cpu_name: &str) -> Result<Self, Status> {
        if is_intel() {
            Intel::open().map(Self::Intel)
        } else {
            Ryzen::open(cpu_name).map(Self::Ryzen)
        }
    }

    pub fn read(&mut self) -> Thermal {
        match self {
            Self::Ryzen(s) => s.read(),
            Self::Intel(s) => s.read(),
        }
    }
}

fn open_module(module: &[u8]) -> Result<PawnIo, Status> {
    let io = PawnIo::open().map_err(|e| match e {
        OpenError::NotInstalled => Status::DriverMissing,
        OpenError::NeedsAdmin => Status::NeedsAdmin,
        OpenError::Other(c) => Status::Error(format!("PawnIO não abriu (erro {c})")),
    })?;
    io.load(module).map_err(|c| Status::Error(format!("PawnIO recusou o módulo (erro {c})")))?;
    Ok(io)
}

fn read_msr(io: &PawnIo, index: u32) -> Option<u64> {
    io.call("ioctl_read_msr", index as u64).ok()
}

/// Potência média desde a leitura anterior do contador de energia.
#[derive(Default)]
struct PowerMeter(Option<(Instant, u32)>);

impl PowerMeter {
    fn update(&mut self, energy: Option<u64>, unit: Option<u64>) -> Option<f32> {
        let now = energy.map(|e| (Instant::now(), e as u32));
        let (t0, e0) = std::mem::replace(&mut self.0, now)?;
        let (t1, e1) = now?;
        package_watts(unit?, e0, e1, (t1 - t0).as_secs_f64())
    }
}

pub struct Intel {
    io: PawnIo,
    tj_max: f32,
    /// Sensor do processador inteiro (desde 2011); sem ele, vale o núcleo mais quente.
    package: bool,
    cores: Vec<usize>,
    /// Os Atom antigos contam a energia em outra unidade: ficam sem potência.
    power: Option<PowerMeter>,
}

impl Intel {
    fn open() -> Result<Self, Status> {
        let thermal = if __cpuid(0).eax >= 6 { __cpuid(6).eax } else { 0 };
        if thermal & 1 == 0 {
            return Err(Status::Unsupported);
        }
        let io = open_module(INTEL_MODULE)?;
        let old_atom = matches!(family_model(), (6, 0x37 | 0x4A | 0x4C | 0x5A | 0x5D));
        Ok(Self {
            tj_max: read_msr(&io, MSR_TEMP_TARGET).map_or(DEFAULT_TJ_MAX, decode_tj_max),
            package: thermal & (1 << 6) != 0,
            cores: core_masks(),
            power: (!old_atom).then(PowerMeter::default),
            io,
        })
    }

    /// Cada núcleo só informa a própria temperatura, então a thread passa por todos.
    fn hottest_core(&self) -> Option<f32> {
        let thread = unsafe { GetCurrentThread() };
        let mut original = 0;
        let mut hottest: Option<f32> = None;
        for &mask in &self.cores {
            let previous = unsafe { SetThreadAffinityMask(thread, mask) };
            if previous == 0 {
                continue;
            }
            if original == 0 {
                original = previous;
            }
            let temp = read_msr(&self.io, MSR_CORE_THERM)
                .and_then(|raw| decode_intel_core(raw, self.tj_max));
            hottest = hottest.into_iter().chain(temp).reduce(f32::max);
        }
        if original != 0 {
            unsafe { SetThreadAffinityMask(thread, original) };
        }
        hottest
    }

    fn read(&mut self) -> Thermal {
        let temp = if self.package {
            read_msr(&self.io, MSR_PKG_THERM)
                .filter(|&raw| raw != 0)
                .map(|raw| decode_intel_temp(raw, self.tj_max))
        } else {
            self.hottest_core()
        };
        let io = &self.io;
        let watts = self.power.as_mut().and_then(|p| {
            p.update(read_msr(io, MSR_INTEL_PKG_ENERGY), read_msr(io, MSR_INTEL_PWR_UNIT))
        });
        Thermal { temp, ccds: Vec::new(), watts }
    }
}

pub struct Ryzen {
    io: PawnIo,
    pci: PciMutex,
    ccd_base: Option<u32>,
    offset: f32,
    power: PowerMeter,
}

impl Ryzen {
    pub fn open(cpu_name: &str) -> Result<Self, Status> {
        let (family, model) = family_model();
        if !is_amd() || !(0x17..=0x1A).contains(&family) {
            return Err(Status::Unsupported);
        }
        let io = open_module(AMD_MODULE)?;
        let mutex = unsafe { CreateMutexW(null(), 0, wide(r"Global\Access_PCI").as_ptr()) };
        if mutex.is_null() {
            return Err(Status::Error("sem acesso ao mutex Access_PCI".into()));
        }
        Ok(Self {
            io,
            pci: PciMutex(mutex),
            ccd_base: match model {
                0x31 | 0x71 | 0x21 => Some(SMN_CCD_ZEN2_3),
                0x61 | 0x44 => Some(SMN_CCD_ZEN4_5),
                _ => None,
            },
            offset: tctl_offset(cpu_name),
            power: PowerMeter::default(),
        })
    }

    fn smn(&self, addr: u32) -> Option<u32> {
        self.io.call("ioctl_read_smn", addr as u64).ok().map(|v| v as u32)
    }

    pub fn read(&mut self) -> Thermal {
        let (temp, ccds) = self
            .pci
            .with(|| {
                let temp = self
                    .smn(SMN_TCTL)
                    .filter(|&r| r != 0 && r != u32::MAX)
                    .map(|r| decode_tctl(r) + self.offset);
                let ccds = self
                    .ccd_base
                    .map(|base| (0..8).filter_map(|i| decode_ccd(self.smn(base + i * 4)?)).collect())
                    .unwrap_or_default();
                (temp, ccds)
            })
            .unwrap_or_default();

        let watts =
            self.power.update(read_msr(&self.io, MSR_PKG_ENERGY), read_msr(&self.io, MSR_PWR_UNIT));
        Thermal { temp, ccds, watts }
    }
}

/// Uso e clock por núcleo físico, pelos contadores de desempenho do Windows.
pub struct CoreCounters {
    query: PDH_HQUERY,
    /// Por núcleo físico: (uso, desempenho) de cada thread.
    cores: Vec<Vec<(PDH_HCOUNTER, PDH_HCOUNTER)>>,
    base_mhz: f64,
}

/// Máscara de threads de cada núcleo físico (grupo 0, até 64 threads).
fn core_masks() -> Vec<usize> {
    let mut len = 0u32;
    unsafe { GetLogicalProcessorInformation(null_mut(), &mut len) };
    let size = size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
    let mut info: Vec<SYSTEM_LOGICAL_PROCESSOR_INFORMATION> =
        vec![unsafe { std::mem::zeroed() }; (len as usize).div_ceil(size)];
    if info.is_empty() || unsafe { GetLogicalProcessorInformation(info.as_mut_ptr(), &mut len) } == 0 {
        return Vec::new();
    }
    info.truncate(len as usize / size);
    info.iter()
        .filter(|i| i.Relationship == RelationProcessorCore)
        .map(|i| i.ProcessorMask)
        .collect()
}

impl CoreCounters {
    pub fn open() -> Option<Self> {
        let mut query: PDH_HQUERY = unsafe { std::mem::zeroed() };
        if unsafe { PdhOpenQueryW(null(), 0, &mut query) } != 0 {
            return None;
        }
        let add = |thread: u32, what: &str| {
            let path = wide(&format!(r"\Processor Information(0,{thread})\{what}"));
            let mut counter: PDH_HCOUNTER = unsafe { std::mem::zeroed() };
            let rc = unsafe { PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) };
            (rc == 0).then_some(counter)
        };
        let cores = core_masks()
            .into_iter()
            .map(|mask| {
                (0..usize::BITS)
                    .filter(|b| mask & (1 << b) != 0)
                    .filter_map(|t| Some((add(t, "% Processor Time")?, add(t, "% Processor Performance")?)))
                    .collect()
            })
            .collect();
        // A primeira coleta serve só de referência para a próxima.
        unsafe { PdhCollectQueryData(query) };
        Some(Self { query, cores, base_mhz: win::cpu_base_mhz()? })
    }

    pub fn read(&self) -> Vec<CoreLoad> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return Vec::new();
        }
        let value = |counter| {
            let mut v: PDH_FMT_COUNTERVALUE = unsafe { std::mem::zeroed() };
            let fmt = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
            let rc = unsafe { PdhGetFormattedCounterValue(counter, fmt, null_mut(), &mut v) };
            (rc == 0).then_some(unsafe { v.Anonymous.doubleValue })
        };
        self.cores
            .iter()
            .filter_map(|threads| {
                let v: Vec<(f64, f64)> =
                    threads.iter().filter_map(|&(l, p)| Some((value(l)?, value(p)?))).collect();
                if v.is_empty() {
                    return None;
                }
                let load = v.iter().map(|x| x.0).sum::<f64>() / v.len() as f64;
                let perf = v.iter().map(|x| x.1).fold(0.0, f64::max);
                Some(CoreLoad {
                    load: load.clamp(0.0, 100.0) as f32,
                    mhz: (perf / 100.0 * self.base_mhz) as f32,
                })
            })
            .collect()
    }
}

impl Drop for CoreCounters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tctl_plain_and_shifted_range() {
        assert_eq!(decode_tctl(400 << 21), 50.0);
        assert_eq!(decode_tctl((792 << 21) | 0x8_0000), 50.0);
        assert_eq!(decode_tctl((792 << 21) | 0x3_0000), 50.0);
        // Só um dos bits de TJ_SEL não desloca a faixa.
        assert_eq!(decode_tctl((400 << 21) | 0x1_0000), 50.0);
    }

    #[test]
    fn ccd_absent_and_present() {
        assert_eq!(decode_ccd(0), None);
        assert_eq!(decode_ccd(0xFFF), None);
        assert_eq!(decode_ccd(2840), Some(50.0));
        // Bits acima de 11:0 não fazem parte da temperatura.
        assert_eq!(decode_ccd(0xABCD_0000 | 2840), Some(50.0));
    }

    #[test]
    fn watts_handles_counter_wraparound() {
        let unit = 16 << 8; // 1/65536 J por passo
        assert_eq!(package_watts(unit, 0, 65536 * 60, 1.0), Some(60.0));
        assert_eq!(package_watts(unit, u32::MAX - 65535, 65536 * 59, 1.0), Some(60.0));
        assert_eq!(package_watts(unit, 0, 1, 0.0), None);
    }

    #[test]
    fn intel_temperature_counts_down_from_the_limit() {
        assert_eq!(decode_tj_max(100 << 16), 100.0);
        // O deslocamento do limite, bits 29:24, não entra na conta.
        assert_eq!(decode_tj_max((5 << 24) | (105 << 16) | 0x0A00), 105.0);
        assert_eq!(decode_tj_max(0), DEFAULT_TJ_MAX);
        // 0x8845_0000: leitura válida, 69 graus abaixo do limite.
        assert_eq!(decode_intel_temp(0x8845_0000, 100.0), 31.0);
        assert_eq!(decode_intel_core(0x8845_0000, 100.0), Some(31.0));
        assert_eq!(decode_intel_core(0x0845_0000, 100.0), None);
    }

    #[test]
    fn early_ryzen_offset() {
        assert_eq!(tctl_offset("AMD Ryzen 7 2700X Eight-Core"), -10.0);
        assert_eq!(tctl_offset("AMD Ryzen 5 3600 6-Core Processor"), 0.0);
    }
}
