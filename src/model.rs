//! Estado compartilhado entre a thread dos sensores e a janela.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::cpu::{CoreLoad, Status};
use crate::gpu::GpuData;
use crate::updates::Update;

/// Uma amostra por segundo, dez minutos de histórico.
pub const HISTORY: usize = 600;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub alerts: bool,
    /// Verde, amarelo e vermelho conforme a temperatura; senão, cores fixas.
    pub temp_colors: bool,
    pub cpu_warn: f32,
    pub cpu_limit: f32,
    pub gpu_warn: f32,
    pub gpu_limit: f32,
    pub close_to_tray: bool,
    pub always_on_top: bool,
    pub check_updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            alerts: true,
            temp_colors: true,
            cpu_warn: 70.0,
            cpu_limit: 85.0,
            gpu_warn: 70.0,
            gpu_limit: 83.0,
            close_to_tray: true,
            always_on_top: false,
            check_updates: true,
        }
    }
}

impl Config {
    fn path() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Axios Temp\config.json"))
    }

    pub fn load() -> Self {
        let read = || serde_json::from_str(&std::fs::read_to_string(Self::path()?).ok()?).ok();
        read().unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::path().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(path.parent().expect("config tem pasta"))?;
        std::fs::write(path, serde_json::to_string_pretty(self)?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Level {
    Good,
    Warn,
    High,
}

impl Level {
    pub fn of(temp: f32, warn: f32, limit: f32) -> Self {
        if temp >= limit {
            Self::High
        } else if temp >= warn {
            Self::Warn
        } else {
            Self::Good
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Range(pub Option<(f32, f32)>);

impl Range {
    pub fn add(&mut self, v: Option<f32>) {
        if let Some(v) = v {
            let (lo, hi) = self.0.unwrap_or((v, v));
            self.0 = Some((lo.min(v), hi.max(v)));
        }
    }
}

/// Dispara uma vez após três leituras seguidas no limite e só rearma quando a
/// temperatura cai 5 °C, para não repetir o aviso a cada oscilação.
#[derive(Debug, Default)]
pub struct Alarm {
    hot: u8,
    fired: bool,
}

impl Alarm {
    pub fn check(&mut self, temp: Option<f32>, limit: f32) -> bool {
        let Some(t) = temp else { return false };
        if t >= limit {
            self.hot = self.hot.saturating_add(1);
            if self.hot >= 3 && !self.fired {
                self.fired = true;
                return true;
            }
        } else {
            self.hot = 0;
            if t < limit - 5.0 {
                self.fired = false;
            }
        }
        false
    }
}

pub struct State {
    pub config: Config,
    pub cpu_name: String,
    pub cpu_status: Status,
    /// Por que a instalação do driver não deu certo, se foi tentada.
    pub driver_error: Option<String>,
    pub cpu_temp: Option<f32>,
    pub ccds: Vec<f32>,
    pub cpu_watts: Option<f32>,
    pub cores: Vec<CoreLoad>,
    pub gpu: Result<GpuData, String>,
    pub cpu_range: Range,
    pub gpu_range: Range,
    pub history: VecDeque<(Option<f32>, Option<f32>)>,
    pub demo: bool,
    pub update: Update,
}

impl State {
    pub fn new(config: Config, demo: bool) -> Self {
        Self {
            config,
            cpu_name: crate::win::cpu_name().unwrap_or_else(|| "CPU".into()),
            cpu_status: Status::Ok,
            driver_error: None,
            cpu_temp: None,
            ccds: Vec::new(),
            cpu_watts: None,
            cores: Vec::new(),
            gpu: Ok(GpuData::default()),
            cpu_range: Range::default(),
            gpu_range: Range::default(),
            history: VecDeque::with_capacity(HISTORY),
            demo,
            update: Update::default(),
        }
    }

    pub fn gpu_temp(&self) -> Option<f32> {
        self.gpu.as_ref().ok().and_then(|g| g.temp)
    }

    /// Registra as temperaturas atuais no histórico e nos mín/máx.
    pub fn record(&mut self) {
        let (cpu, gpu) = (self.cpu_temp, self.gpu_temp());
        self.cpu_range.add(cpu);
        self.gpu_range.add(gpu);
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back((cpu, gpu));
    }

    pub fn reset_ranges(&mut self) {
        self.cpu_range = Range::default();
        self.gpu_range = Range::default();
        self.cpu_range.add(self.cpu_temp);
        self.gpu_range.add(self.gpu_temp());
    }
}

#[derive(Clone)]
pub struct Shared(Arc<Mutex<State>>);

impl Shared {
    pub fn new(state: State) -> Self {
        Self(Arc::new(Mutex::new(state)))
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alarm_needs_three_readings_and_rearms_after_cooling() {
        let mut a = Alarm::default();
        let mut feed = |t: f32| a.check(Some(t), 85.0);
        assert!(!feed(90.0));
        assert!(!feed(84.0)); // pico isolado zera a contagem
        assert!(!feed(85.0));
        assert!(!feed(86.0));
        assert!(feed(86.0));
        assert!(!feed(90.0)); // já avisou
        assert!(!feed(82.0)); // ainda não esfriou 5 °C
        assert!(!feed(86.0) && !feed(86.0) && !feed(86.0));
        assert!(!feed(79.0)); // rearma
        assert!(!feed(86.0) && !feed(86.0));
        assert!(feed(86.0));
    }

    #[test]
    fn levels_change_exactly_at_the_thresholds() {
        let of = |t| Level::of(t, 70.0, 85.0);
        assert_eq!([of(69.9), of(70.0), of(84.9), of(85.0)], [
            Level::Good,
            Level::Warn,
            Level::Warn,
            Level::High
        ]);
    }

    #[test]
    fn alarm_ignores_missing_sensor() {
        let mut a = Alarm::default();
        assert!((0..10).all(|_| !a.check(None, 85.0)));
    }

    #[test]
    fn history_is_bounded_and_range_skips_gaps() {
        let mut s = State::new(Config::default(), false);
        for i in 0..HISTORY + 50 {
            s.cpu_temp = (i % 2 == 0).then_some(40.0 + (i % 10) as f32);
            s.record();
        }
        assert_eq!(s.history.len(), HISTORY);
        assert_eq!(s.cpu_range, Range(Some((40.0, 48.0))));
        assert_eq!(s.gpu_range, Range(None));
    }

    #[test]
    fn config_accepts_missing_fields() {
        let c: Config = serde_json::from_str(r#"{"cpu_limit": 70}"#).unwrap();
        assert_eq!(c, Config { cpu_limit: 70.0, ..Config::default() });
    }
}
