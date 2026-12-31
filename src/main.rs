#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod cpu;
mod driver;
mod gpu;
mod http;
mod model;
mod pawnio;
mod sensors;
mod tray;
mod ui;
mod updates;
mod win;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use model::{Config, Shared, State};

/// Lê os sensores algumas vezes e grava o resultado em texto, sem janela.
fn probe(path: &str) -> std::io::Result<()> {
    use std::fmt::Write;
    let shared = Shared::new(State::new(Config::default(), false));
    let name = shared.lock().cpu_name.clone();
    let mut sensors = sensors::Sensors::open(&name);
    let mut out = format!("{name}\n");
    for _ in 0..5 {
        std::thread::sleep(Duration::from_secs(1));
        sensors.update(&shared);
        let s = shared.lock();
        let _ = writeln!(
            out,
            "cpu {:?} {:?} ccds {:?} {:?} W\n  {:?}\ngpu {:?}",
            s.cpu_status, s.cpu_temp, s.ccds, s.cpu_watts, s.cores, s.gpu
        );
    }
    std::fs::write(path, out)
}

fn window_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("ícone válido")
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);

    if let [flag, path] = args.as_slice()
        && flag == "--probe"
    {
        probe(path).expect("não foi possível gravar o arquivo");
        return Ok(());
    }

    if has("--setup-driver") {
        std::process::exit(driver::setup());
    }

    let demo = has("--demo");
    if has("--elevated") {
        // Fomos abertos por outra instância, que está terminando.
        let start = Instant::now();
        while tray::running_instance().is_some() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    // Aberto pelo Windows no login: fica só na bandeja.
    let hidden = has("--hidden");
    if !demo && let Some(other) = tray::running_instance() {
        if !hidden {
            tray::ask_to_show(other);
        }
        return Ok(());
    }
    let settings = has("--settings");
    let update = has("--update");
    // Com o PawnIO instalado só falta a permissão: pede já na abertura. Se o
    // UAC for recusado, o app abre assim mesmo, só sem a temperatura da CPU.
    if !demo
        && !has("--elevated")
        && matches!(pawnio::PawnIo::open(), Err(pawnio::OpenError::NeedsAdmin))
        && win::relaunch_elevated(if hidden { "--hidden" } else { "" })
    {
        return Ok(());
    }

    let mut state = State::new(Config::load(), demo);
    if has("--install-driver")
        && matches!(pawnio::PawnIo::open(), Err(pawnio::OpenError::NotInstalled))
    {
        state.driver_error = driver::install().err();
    }
    // Pedido feito nos ajustes por uma instância sem administrador.
    let startup_error = [("--startup-on", true), ("--startup-off", false)]
        .into_iter()
        .find(|(flag, _)| has(flag))
        .and_then(|(_, on)| autostart::set(on).err());
    let shared = Shared::new(state);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Axios Temp")
            .with_icon(window_icon())
            .with_inner_size([640.0, 660.0])
            .with_min_inner_size([600.0, 660.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Axios Temp",
        options,
        Box::new(move |cc| {
            if let Ok(handle) = cc.window_handle()
                && let RawWindowHandle::Win32(h) = handle.as_raw()
            {
                tray::MAIN_HWND.store(h.hwnd.get(), Ordering::Release);
                win::paint_title_bar(h.hwnd.get() as _, ui::BG, ui::INK);
                if hidden {
                    win::cloak(h.hwnd.get() as _, true);
                }
            }
            tray::spawn(shared.clone(), cc.egui_ctx.clone());
            updates::spawn(&shared, &cc.egui_ctx, update);
            Ok(Box::new(ui::App::new(cc, shared, settings, hidden, startup_error)))
        }),
    )
}
