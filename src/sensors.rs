//! Reúne todos os sensores e atualiza o estado a cada tique.

use std::time::{Duration, Instant};

use crate::cpu::{CoreCounters, CoreLoad, Sensor, Status, Thermal};
use crate::gpu::{Gpu, GpuData};
use crate::model::{HISTORY, Shared, State};

/// De quanto em quanto tempo tentar de novo um sensor que não abriu
/// (por exemplo, enquanto o driver está sendo instalado).
const RETRY: Duration = Duration::from_secs(5);

pub struct Sensors {
    cpu: Result<Sensor, Status>,
    gpu: Result<Gpu, String>,
    counters: Option<CoreCounters>,
    last_try: Instant,
    cpu_name: String,
    tick: u32,
}

impl Sensors {
    pub fn open(cpu_name: &str) -> Self {
        Self {
            cpu: Sensor::open(cpu_name),
            gpu: Gpu::open(),
            counters: CoreCounters::open(),
            last_try: Instant::now(),
            cpu_name: cpu_name.to_owned(),
            tick: 0,
        }
    }

    pub fn update(&mut self, shared: &Shared) {
        if shared.lock().demo {
            let mut s = shared.lock();
            // Na abertura, preenche quase todo o histórico de uma vez.
            let steps = if self.tick == 0 { HISTORY as u32 - 60 } else { 1 };
            for _ in 0..steps {
                self.tick += 1;
                demo(&mut s, self.tick as f32);
            }
            return;
        }
        if self.last_try.elapsed() >= RETRY {
            self.last_try = Instant::now();
            if matches!(&self.cpu, Err(s) if *s != Status::Unsupported) {
                self.cpu = Sensor::open(&self.cpu_name);
            }
            if self.gpu.is_err() {
                self.gpu = Gpu::open();
            }
        }

        // Lê tudo antes de travar o estado, para nunca segurar a janela.
        let (thermal, status) = match &mut self.cpu {
            Ok(sensor) => {
                let t = sensor.read();
                let s = if t.temp.is_some() {
                    Status::Ok
                } else {
                    Status::Error("a CPU não respondeu à leitura".into())
                };
                (t, s)
            }
            Err(s) => (Thermal::default(), s.clone()),
        };
        let gpu = self.gpu.as_ref().map_err(Clone::clone).and_then(Gpu::read);
        let cores = self.counters.as_ref().map(CoreCounters::read).unwrap_or_default();

        let mut s = shared.lock();
        s.cpu_temp = thermal.temp;
        s.ccds = thermal.ccds;
        s.cpu_watts = thermal.watts;
        s.cpu_status = status;
        s.cores = cores;
        s.gpu = gpu;
        s.record();
    }
}

/// Valores inventados, para ver a interface sem sensores (`--demo`).
fn demo(s: &mut State, t: f32) {
    let busy = ((t / 70.0).sin() * 0.5 + 0.5).powi(2);
    let temp = 44.0 + 30.0 * busy + 2.5 * (t / 3.0).sin();
    s.cpu_temp = Some(temp);
    s.ccds = vec![temp - 1.5];
    s.cpu_watts = Some(28.0 + 55.0 * busy);
    s.cores = (0..6)
        .map(|c| CoreLoad {
            load: (busy * 90.0 + 8.0 * (t / 4.0 + c as f32).sin() + 6.0).clamp(1.0, 100.0),
            mhz: 3600.0 + 500.0 * busy,
        })
        .collect();
    s.gpu = Ok(GpuData {
        name: "GPU de demonstração".into(),
        temp: Some((41.0 + 27.0 * ((t / 90.0).cos() * 0.5 + 0.5)).round()),
        watts: Some(25.0 + 150.0 * busy),
        watts_limit: Some(200.0),
        load: Some((busy * 97.0).round()),
        fan: Some((busy * 60.0).round()),
        mhz: Some(210.0 + 1700.0 * busy),
        vram: Some((1.2 + 3.0 * busy, 8.0)),
    });
    s.record();
}
