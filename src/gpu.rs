//! Sensores da GPU NVIDIA, pela NVML que vem com o driver.

use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};

#[derive(Debug, Clone, Default)]
pub struct GpuData {
    pub name: String,
    pub temp: Option<f32>,
    pub watts: Option<f32>,
    pub watts_limit: Option<f32>,
    pub load: Option<f32>,
    pub fan: Option<f32>,
    pub mhz: Option<f32>,
    /// Memória de vídeo usada e total, em GiB.
    pub vram: Option<(f32, f32)>,
}

pub struct Gpu(Nvml);

impl Gpu {
    pub fn open() -> Result<Self, String> {
        // Caminho completo: o app pode rodar elevado, então nunca deixamos o
        // Windows procurar a DLL na pasta atual.
        let path = crate::win::system_dir().ok_or("pasta do sistema não encontrada")?;
        let path = path.join("nvml.dll");
        Nvml::builder().lib_path(path.as_os_str()).init().map(Self).map_err(|e| e.to_string())
    }

    pub fn read(&self) -> Result<GpuData, String> {
        const GIB: f32 = (1u64 << 30) as f32;
        let d = self.0.device_by_index(0).map_err(|e| e.to_string())?;
        let num = |v: u32| v as f32;
        Ok(GpuData {
            name: d.name().unwrap_or_else(|_| "GPU NVIDIA".into()),
            temp: d.temperature(TemperatureSensor::Gpu).ok().map(num),
            watts: d.power_usage().ok().map(|mw| mw as f32 / 1000.0),
            watts_limit: d.enforced_power_limit().ok().map(|mw| mw as f32 / 1000.0),
            load: d.utilization_rates().ok().map(|u| num(u.gpu)),
            fan: d.fan_speed(0).ok().map(num),
            mhz: d.clock_info(Clock::Graphics).ok().map(num),
            vram: d.memory_info().ok().map(|m| (m.used as f32 / GIB, m.total as f32 / GIB)),
        })
    }
}
