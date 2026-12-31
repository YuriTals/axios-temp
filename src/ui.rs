//! Janela principal: um mostrador para cada componente, o gráfico dos dois e
//! os detalhes. Os ajustes ocupam o lugar do gráfico quando abertos.

use std::f32::consts::TAU;
use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2, ViewportCommand, WindowLevel, pos2,
    vec2,
};

use crate::cpu::Status;
use crate::model::{Config, HISTORY, Level, Range, Shared, State};
use crate::updates::{self, Update};
use crate::{autostart, tray, win};

pub const BG: Color32 = Color32::from_rgb(0x11, 0x10, 0x12);
const CARD: Color32 = Color32::from_rgb(0x1B, 0x1A, 0x1D);
const RAISED: Color32 = Color32::from_rgb(0x2B, 0x29, 0x2E);
const LINE: Color32 = Color32::from_rgb(0x2F, 0x2D, 0x32);
pub const INK: Color32 = Color32::from_rgb(0xF4, 0xF1, 0xF3);
const MUTED: Color32 = Color32::from_rgb(0xA5, 0xA0, 0xA8);

/// Quem é quem no gráfico. Verde, amarelo e vermelho ficam só para o estado.
const CPU: Color32 = Color32::from_rgb(0xDB, 0x4F, 0x96);
const GPU: Color32 = Color32::from_rgb(0x3B, 0x93, 0xE0);

/// Botão de atualizar: o azul da GPU escurecido, para o texto branco ficar legível.
const UPDATE: Color32 = Color32::from_rgb(0x1F, 0x6B, 0xB0);

const GOOD: Color32 = Color32::from_rgb(0x3D, 0xD1, 0x7F);
const WARN: Color32 = Color32::from_rgb(0xFF, 0xC9, 0x33);
const HIGH: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);

const GAP: f32 = 12.0;
const PAD: f32 = 16.0;
const GAUGE_CARD: f32 = 172.0;
const DETAIL_CARD: f32 = 182.0;
const FOOTER: f32 = 30.0;

/// Faixa do mostrador, em °C, e o arco que ela ocupa (aberto embaixo).
const SCALE: (f32, f32) = (20.0, 100.0);
const ARC: (f32, f32) = (TAU * 0.375, TAU * 0.75);

type Sample = (Option<f32>, Option<f32>);
type Series = (fn(&Sample) -> Option<f32>, Color32);

fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn level_look(level: Level) -> (&'static str, Color32) {
    match level {
        Level::Good => ("Boa", GOOD),
        Level::Warn => ("Atenção", WARN),
        Level::High => ("Alta", HIGH),
    }
}

/// Segoe UI do próprio Windows; sem ela, fica a fonte embutida no egui.
fn load_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = win::system_dir().and_then(|d| Some(d.parent()?.join("Fonts")));
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let families =
        [(FontFamily::Proportional, "segoeui.ttf"), (FontFamily::Name("bold".into()), "seguisb.ttf")];
    for (family, file) in families {
        let mut names = fallback.clone();
        if let Some(bytes) = dir.as_ref().and_then(|d| std::fs::read(d.join(file)).ok()) {
            fonts.font_data.insert(file.into(), Arc::new(FontData::from_owned(bytes)));
            names.insert(0, file.into());
        }
        fonts.families.insert(family, names);
    }
    ctx.set_fonts(fonts);
}

pub struct App {
    shared: Shared,
    saved: Config,
    on_top: bool,
    save_error: bool,
    settings: bool,
    /// Ainda falta esconder a janela, na abertura junto com o Windows.
    hide_pending: bool,
    /// Se o app abre com o Windows; relido sempre que os ajustes são abertos.
    startup: bool,
    startup_error: Option<String>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: Shared,
        settings: bool,
        hidden: bool,
        startup_error: Option<String>,
    ) -> Self {
        let ctx = &cc.egui_ctx;
        load_fonts(ctx);
        ctx.set_theme(egui::Theme::Dark);
        ctx.all_styles_mut(|s| {
            for font_id in s.text_styles.values_mut() {
                *font_id = font(14.0);
            }
            s.spacing.button_padding = vec2(12.0, 5.0);
            let v = &mut s.visuals;
            v.panel_fill = BG;
            v.window_fill = CARD;
            v.extreme_bg_color = RAISED;
            v.override_text_color = Some(INK);
            v.selection.bg_fill = GPU;
            v.widgets.inactive.weak_bg_fill = RAISED;
            v.widgets.inactive.bg_fill = RAISED;
            for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
                w.corner_radius = CornerRadius::same(6);
            }
        });
        let saved = shared.lock().config.clone();
        Self {
            shared,
            saved,
            on_top: false,
            save_error: false,
            settings,
            hide_pending: hidden,
            startup: settings && autostart::enabled(),
            startup_error,
        }
    }

    fn set_startup(&mut self, on: bool) {
        if !win::is_elevated() {
            // Só volta daqui se o UAC for recusado; aí nada muda.
            let flag = if on { "--startup-on" } else { "--startup-off" };
            restart_elevated(&format!("{flag} --settings"));
            return;
        }
        self.startup_error = autostart::set(on).err();
        self.startup = autostart::enabled();
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.hide_pending {
            self.hide_pending = !tray::finish_hidden_start();
            ctx.request_repaint();
        }
        let config = self.shared.lock().config.clone();
        if ctx.input(|i| i.viewport().close_requested()) && config.close_to_tray {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            tray::hide_main();
        }
        if config.always_on_top != self.on_top {
            self.on_top = config.always_on_top;
            let level = if self.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
        }
        // Espera soltar o mouse para não gravar a cada passo do arraste.
        if config != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            self.save_error = config.save().is_err();
            self.saved = config;
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let mut startup = self.startup;
        let mut clicked = None;
        let frame = egui::Frame::new().fill(BG).inner_margin(PAD);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let mut state = self.shared.lock();
            let s = &mut *state;
            let area = ui.max_rect();
            let half = (area.width() - GAP) / 2.0;
            // Duas metades lado a lado na altura pedida.
            let pair = |top: f32, height: f32| {
                let left = Rect::from_min_size(pos2(area.left(), top), vec2(half, height));
                (left, left.translate(vec2(half + GAP, 0.0)))
            };

            let (left, right) = pair(area.top(), GAUGE_CARD);
            card(ui, left, |ui| cpu_gauge(ui, s));
            card(ui, right, |ui| gpu_gauge(ui, s));

            let footer_top = area.bottom() - FOOTER;
            let body = Rect::from_min_max(
                pos2(area.left(), left.bottom() + GAP),
                pos2(area.right(), footer_top - GAP),
            );
            if self.settings {
                card(ui, body, |ui| settings(ui, &mut s.config, &mut startup));
            } else {
                let (left, right) = pair(body.bottom() - DETAIL_CARD, DETAIL_CARD);
                let top = Rect::from_min_max(body.min, pos2(body.right(), left.top() - GAP));
                card(ui, top, |ui| chart(ui, s));
                card(ui, left, |ui| cores(ui, s));
                card(ui, right, |ui| gpu_details(ui, s));
            }

            let rect = Rect::from_min_max(pos2(area.left(), footer_top), area.max);
            let layout = Layout::right_to_left(Align::Center);
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(layout), |ui| {
                let label = if self.settings { "Voltar" } else { "Ajustes" };
                if ui.button(label).clicked() {
                    self.settings = !self.settings;
                    self.startup_error = None;
                    if self.settings {
                        self.startup = autostart::enabled();
                        startup = self.startup;
                    }
                }
                if ui.button("Zerar mín. e máx.").clicked() {
                    s.reset_ranges();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if self.save_error {
                        ui.label(RichText::new("Não consegui salvar os ajustes.").color(WARN));
                    } else if let Some(e) = &self.startup_error {
                        let text = format!("Início com o Windows não alterado: {e}.");
                        ui.add(egui::Label::new(RichText::new(text).color(WARN)).truncate());
                    } else if s.demo {
                        ui.label(RichText::new("Demonstração: valores inventados").color(MUTED));
                    } else {
                        clicked = update_footer(ui, &s.update, self.settings);
                    }
                });
            });
        });
        // Fora do painel, com o estado já destravado: pode demorar um pouco.
        if startup != self.startup {
            self.set_startup(startup);
        }
        match clicked {
            Some(Click::Check) => updates::check_now(&self.shared, ui.ctx()),
            Some(Click::Install) if win::is_elevated() => updates::install_now(&self.shared, ui.ctx()),
            // Só volta daqui se o UAC for recusado; o botão continua lá.
            Some(Click::Install) => restart_elevated("--update"),
            None => {}
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        tray::remove_icons();
    }
}

#[derive(Clone, Copy)]
enum Click {
    Check,
    Install,
}

/// Fora dos ajustes, só aparece quando há algo a dizer.
fn update_footer(ui: &mut Ui, update: &Update, settings: bool) -> Option<Click> {
    let text = |ui: &mut Ui, text: String, color| {
        ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
    };
    let mut clicked = None;
    match update {
        Update::Available(version) => {
            let label = RichText::new(format!("Atualizar para a {version}")).color(Color32::WHITE);
            if ui.add(egui::Button::new(label).fill(UPDATE)).clicked() {
                clicked = Some(Click::Install);
            }
        }
        Update::Downloading(percent) => text(ui, format!("Baixando a atualização: {percent}%"), INK),
        Update::Checking if settings => text(ui, "Procurando atualização...".into(), MUTED),
        Update::Checking => {}
        Update::Idle | Update::UpToDate | Update::Failed(_) => {
            let failed = matches!(update, Update::Failed(_));
            let label = if failed { "Tentar de novo" } else { "Procurar atualização" };
            if (settings || failed) && ui.button(label).clicked() {
                clicked = Some(Click::Check);
            }
            match update {
                Update::Failed(e) => text(ui, format!("Não atualizei: {e}."), WARN),
                Update::UpToDate if settings => {
                    text(ui, format!("A {} é a mais recente", updates::VERSION), MUTED);
                }
                _ if settings => text(ui, format!("Versão {}", updates::VERSION), MUTED),
                _ => {}
            }
        }
    }
    clicked
}

fn card(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui)) {
    ui.painter().rect_filled(rect, 10, CARD);
    let inner = rect.shrink2(vec2(PAD, 14.0));
    let id = (rect.left() as i32, rect.top() as i32);
    ui.scope_builder(egui::UiBuilder::new().id_salt(id).max_rect(inner), |ui| {
        ui.set_clip_rect(rect);
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        add(ui);
    });
}

fn row(ui: &mut Ui, height: f32) -> (Rect, egui::Painter) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    (rect, ui.painter().clone())
}

fn pair_row(ui: &mut Ui, label: &str, value: &str) {
    let (r, p) = row(ui, 18.0);
    p.text(r.left_center(), Align2::LEFT_CENTER, label, font(13.0), MUTED);
    p.text(r.right_center(), Align2::RIGHT_CENTER, value, font(13.0), INK);
}

// ---------------------------------------------------------------- mostradores

fn arc(p: &egui::Painter, center: Pos2, radius: f32, from: f32, to: f32, width: f32, color: Color32) {
    let angle = |t: f32| {
        let f = ((t - SCALE.0) / (SCALE.1 - SCALE.0)).clamp(0.0, 1.0);
        ARC.0 + f * ARC.1
    };
    let (a, b) = (angle(from), angle(to));
    let at = |a: f32| center + radius * Vec2::angled(a);
    let steps = ((b - a) / 0.05).ceil().max(1.0) as usize;
    let points = (0..=steps).map(|i| at(a + (b - a) * i as f32 / steps as f32)).collect();
    p.line(points, Stroke::new(width, color));
    if width > 4.0 {
        p.circle_filled(at(a), width / 2.0, color);
        p.circle_filled(at(b), width / 2.0, color);
    }
}

struct Reading<'a> {
    kind: &'a str,
    name: &'a str,
    color: Color32,
    temp: Option<f32>,
    warn: f32,
    limit: f32,
    by_temp: bool,
}

/// Desenha o título e o mostrador; devolve a área livre à direita dele.
fn gauge(ui: &mut Ui, v: &Reading<'_>) -> Rect {
    let (title, p) = row(ui, 20.0);
    let k = p.text(title.left_center(), Align2::LEFT_CENTER, v.kind, bold(15.0), INK);
    let at = pos2(k.right() + 8.0, title.center().y);
    p.text(at, Align2::LEFT_CENTER, v.name, font(13.0), MUTED);

    let body = Rect::from_min_max(pos2(title.left(), title.bottom() + 6.0), ui.max_rect().max);
    let radius = 52.0;
    let center = pos2(body.left() + radius + 10.0, body.top() + radius + 10.0);

    arc(&p, center, radius, SCALE.0, SCALE.1, 9.0, RAISED);
    if v.by_temp {
        let zones = [(SCALE.0, v.warn, GOOD), (v.warn, v.limit, WARN), (v.limit, SCALE.1, HIGH)];
        for (from, to, color) in zones {
            // Uma folga separa as faixas sem precisar de risco entre elas.
            arc(&p, center, radius + 9.0, from + 0.6, to - 0.6, 2.0, color);
        }
    }
    match v.temp {
        Some(t) => {
            let (_, by_level) = level_look(Level::of(t, v.warn, v.limit));
            let color = if v.by_temp { by_level } else { v.color };
            arc(&p, center, radius, SCALE.0, t.max(SCALE.0 + 0.5), 9.0, color);
            let n = p.text(center, Align2::CENTER_CENTER, format!("{t:.0}"), bold(42.0), INK);
            p.text(pos2(n.right() + 1.0, n.top() + 8.0), Align2::LEFT_TOP, "°", bold(20.0), MUTED);
        }
        None => {
            p.text(center, Align2::CENTER_CENTER, "–", bold(42.0), MUTED);
        }
    }
    Rect::from_min_max(pos2(center.x + radius + 28.0, body.top() + 4.0), body.max)
}

fn side(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui)) {
    ui.scope_builder(egui::UiBuilder::new().id_salt("lado").max_rect(rect), |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        add(ui);
    });
}

fn status_row(ui: &mut Ui, v: &Reading<'_>) {
    let Some(t) = v.temp else { return };
    let (word, color) = level_look(Level::of(t, v.warn, v.limit));
    let (r, p) = row(ui, 24.0);
    let dot = pos2(r.left() + 5.0, r.center().y);
    p.circle_filled(dot, 5.0, if v.by_temp { color } else { v.color });
    p.text(pos2(r.left() + 18.0, r.center().y), Align2::LEFT_CENTER, word, bold(16.0), INK);
}

fn range_rows(ui: &mut Ui, range: Range) {
    if let Some((lo, hi)) = range.0 {
        pair_row(ui, "Mínima", &format!("{lo:.0} °C"));
        pair_row(ui, "Máxima", &format!("{hi:.0} °C"));
    }
}

/// "AMD Ryzen 5 3600 6-Core Processor" -> "Ryzen 5 3600"
/// "12th Gen Intel(R) Core(TM) i5-12400F" -> "Core i5-12400F"
fn short_cpu_name(name: &str) -> String {
    let name = name.replace("(R)", " ").replace("(TM)", " ");
    let name = name.split_once(" Gen ").map_or(name.as_str(), |(_, rest)| rest);
    name.split_whitespace()
        .filter(|w| !["AMD", "Intel", "CPU"].contains(w))
        .take_while(|w| !w.contains("-Core") && !["with", "@"].contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Passa o lugar para uma instância elevada; se o UAC for recusado, segue aberto.
fn restart_elevated(args: &str) {
    if win::relaunch_elevated(args) {
        tray::remove_icons();
        std::process::exit(0);
    }
}

fn cpu_gauge(ui: &mut Ui, s: &State) {
    let v = Reading {
        kind: "CPU",
        name: &short_cpu_name(&s.cpu_name),
        color: CPU,
        temp: s.cpu_temp,
        warn: s.config.cpu_warn,
        limit: s.config.cpu_limit,
        by_temp: s.config.temp_colors,
    };
    let rest = gauge(ui, &v);
    let notice = |ui: &mut Ui, text: &str| {
        ui.label(RichText::new(text).size(13.0));
    };
    side(ui, rest, |ui| match &s.cpu_status {
        Status::Ok => {
            status_row(ui, &v);
            range_rows(ui, s.cpu_range);
            if let Some(w) = s.cpu_watts {
                pair_row(ui, "Energia", &format!("{w:.0} W"));
            }
        }
        Status::DriverMissing => {
            match &s.driver_error {
                Some(e) => notice(ui, &format!("Driver não instalado: {e}.")),
                None => notice(ui, "Falta o driver que lê a temperatura da CPU."),
            }
            if ui.button("Instalar driver").clicked() {
                restart_elevated("--install-driver");
            }
        }
        Status::NeedsAdmin => {
            notice(ui, "A temperatura da CPU precisa de administrador.");
            if ui.button("Permitir").clicked() {
                restart_elevated("");
            }
        }
        Status::Unsupported => notice(ui, "Não leio a temperatura deste processador, só de Ryzen e Intel."),
        Status::Error(e) => notice(ui, &format!("Sem temperatura: {e}.")),
    });
}

fn gpu_gauge(ui: &mut Ui, s: &State) {
    let name = s.gpu.as_ref().map(|g| g.name.as_str()).unwrap_or_default();
    let v = Reading {
        kind: "GPU",
        name: name.trim_start_matches("NVIDIA ").trim_start_matches("GeForce "),
        color: GPU,
        temp: s.gpu_temp(),
        warn: s.config.gpu_warn,
        limit: s.config.gpu_limit,
        by_temp: s.config.temp_colors,
    };
    let rest = gauge(ui, &v);
    side(ui, rest, |ui| match &s.gpu {
        Ok(g) => {
            status_row(ui, &v);
            range_rows(ui, s.gpu_range);
            if let Some(w) = g.watts {
                pair_row(ui, "Energia", &format!("{w:.0} W"));
            }
        }
        Err(e) => {
            ui.label(RichText::new(format!("Não consegui ler uma GPU NVIDIA: {e}.")).size(13.0));
        }
    });
}

// ------------------------------------------------------------------- detalhes

fn title(ui: &mut Ui, text: &str) -> Rect {
    let (r, p) = row(ui, 20.0);
    p.text(r.left_center(), Align2::LEFT_CENTER, text, bold(14.0), INK);
    r
}

/// Rótulo, barra e valor. `value_width` alinha as barras de um mesmo cartão.
fn meter(ui: &mut Ui, label: &str, fraction: f32, color: Color32, value: &str, value_width: f32) {
    let (r, p) = row(ui, 15.0);
    p.text(r.left_center(), Align2::LEFT_CENTER, label, font(13.0), MUTED);
    p.text(r.right_center(), Align2::RIGHT_CENTER, value, font(13.0), INK);
    let track = Rect::from_min_max(
        pos2(r.left() + 66.0, r.center().y - 2.5),
        pos2(r.right() - value_width, r.center().y + 2.5),
    );
    p.rect_filled(track, 3, RAISED);
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.0 {
        // Nunca menor que a ponta arredondada.
        let width = (track.width() * fraction).max(5.0);
        p.rect_filled(Rect::from_min_size(track.min, vec2(width, 5.0)), 3, color);
    }
}

fn cores(ui: &mut Ui, s: &State) {
    title(ui, "Núcleos");
    ui.spacing_mut().item_spacing.y = 5.0;
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (i, c) in s.cores.iter().enumerate() {
            let label = format!("Núcleo {}", i + 1);
            let value = format!("{:.0}%   {:.2} GHz", c.load, c.mhz / 1000.0);
            meter(ui, &label, c.load / 100.0, CPU, &value, 110.0);
        }
    });
}

fn gpu_details(ui: &mut Ui, s: &State) {
    title(ui, "Placa de vídeo");
    ui.spacing_mut().item_spacing.y = 9.0;
    let Ok(g) = &s.gpu else { return };
    let width = 96.0;
    if let Some(v) = g.load {
        meter(ui, "Uso", v / 100.0, GPU, &format!("{v:.0}%"), width);
    }
    if let Some((used, total)) = g.vram {
        meter(ui, "Memória", used / total, GPU, &format!("{used:.1} de {total:.0} GB"), width);
    }
    if let (Some(w), Some(limit)) = (g.watts, g.watts_limit) {
        meter(ui, "Energia", w / limit, GPU, &format!("{w:.0} de {limit:.0} W"), width);
    }
    if let Some(v) = g.fan {
        let text = if v == 0.0 { "parada".into() } else { format!("{v:.0}%") };
        meter(ui, "Ventoinha", v / 100.0, GPU, &text, width);
    }
    if let Some(v) = g.mhz {
        pair_row(ui, "Clock", &format!("{:.2} GHz", v / 1000.0));
    }
}

// -------------------------------------------------------------------- gráfico

fn ago(samples: usize) -> String {
    match samples {
        0 => "agora".into(),
        s if s < 60 => format!("há {s} s"),
        s if s % 60 == 0 => format!("há {} min", s / 60),
        s => format!("há {} min {:02} s", s / 60, s % 60),
    }
}

fn chart(ui: &mut Ui, s: &State) {
    let head = title(ui, "Temperatura");
    let p = ui.painter().clone();
    let mut right = head.right();
    for (name, color) in [("GPU", GPU), ("CPU", CPU)] {
        let at = pos2(right, head.center().y);
        let text = p.text(at, Align2::RIGHT_CENTER, name, font(13.0), MUTED);
        let end = text.left() - 6.0;
        p.hline(end - 14.0..=end, head.center().y, Stroke::new(2.0, color));
        right = end - 30.0;
    }

    let (outer, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let plot = Rect::from_min_max(outer.min + vec2(26.0, 8.0), outer.max - vec2(0.0, 20.0));
    let temps = || s.history.iter().flat_map(|&(c, g)| [c, g]).flatten();
    let lo = (temps().fold(40.0, f32::min) / 10.0).floor() * 10.0;
    let hi = (temps().fold(70.0, f32::max) / 10.0).ceil() * 10.0;
    // Começa mostrando um minuto e abre até dez, para não nascer vazio.
    let span = s.history.len().saturating_sub(1).clamp(60, HISTORY - 1);
    let x = |age: usize| plot.right() - age as f32 / span as f32 * plot.width();
    let y = |t: f32| plot.bottom() - (t - lo) / (hi - lo) * plot.height();

    let step = if hi - lo > 30.0 { 20.0 } else { 10.0 };
    let mut t = lo;
    while t <= hi {
        p.hline(plot.x_range(), y(t), Stroke::new(1.0, LINE));
        let at = pos2(plot.left() - 8.0, y(t));
        p.text(at, Align2::RIGHT_CENTER, format!("{t:.0}"), font(12.0), MUTED);
        t += step;
    }
    let base = plot.bottom() + 5.0;
    let oldest = ago((span + 1) / 60 * 60);
    p.text(pos2(plot.left(), base), Align2::LEFT_TOP, oldest, font(12.0), MUTED);
    p.text(pos2(plot.right(), base), Align2::RIGHT_TOP, "agora", font(12.0), MUTED);

    let Some(last) = s.history.len().checked_sub(1) else { return };
    let series: [Series; 2] = [(|h| h.1, GPU), (|h| h.0, CPU)];
    for (get, color) in series {
        // Uma falha de leitura interrompe a linha em vez de ligar os pontos.
        let mut run: Vec<Pos2> = Vec::new();
        for (i, h) in s.history.iter().enumerate() {
            if let Some(t) = get(h) {
                run.push(pos2(x(last - i), y(t)));
            } else if run.len() > 1 {
                p.line(std::mem::take(&mut run), Stroke::new(2.0, color));
            } else {
                run.clear();
            }
        }
        if run.len() > 1 {
            p.line(run, Stroke::new(2.0, color));
        }
    }

    let Some(mouse) = response.hover_pos() else { return };
    let age = ((plot.right() - mouse.x) / plot.width() * span as f32).round();
    let age = (age.max(0.0) as usize).min(last);
    let sample = s.history[last - age];
    let px = x(age);
    p.vline(px, plot.y_range(), Stroke::new(1.0, MUTED));
    for (get, color) in series {
        if let Some(t) = get(&sample) {
            p.circle(pos2(px, y(t)), 4.0, color, Stroke::new(2.0, CARD));
        }
    }
    let side = if px > plot.center().x { -134.0 } else { 10.0 };
    let tip = Rect::from_min_size(pos2(px + side, plot.top() + 4.0), vec2(124.0, 64.0));
    p.rect_filled(tip, 6, RAISED);
    let line = |n: f32| tip.min + vec2(10.0, 13.0 + n * 18.0);
    p.text(line(0.0), Align2::LEFT_CENTER, ago(age), font(12.0), MUTED);
    let rows = [("CPU", sample.0, CPU), ("GPU", sample.1, GPU)];
    for (n, (name, t, color)) in rows.into_iter().enumerate() {
        let at = line(n as f32 + 1.0);
        p.circle_filled(at + vec2(4.0, 0.0), 4.0, color);
        p.text(at + vec2(14.0, 0.0), Align2::LEFT_CENTER, name, font(13.0), MUTED);
        let value = t.map_or("sem dado".into(), |t| format!("{t:.0} °C"));
        let at = pos2(tip.right() - 10.0, at.y);
        p.text(at, Align2::RIGHT_CENTER, value, font(13.0), INK);
    }
}

// -------------------------------------------------------------------- ajustes

/// Linha inteira clicável, com a chave à direita.
fn switch(ui: &mut Ui, on: &mut bool, label: &str) {
    let size = vec2(ui.available_width(), 30.0);
    let (r, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, label)
    });
    let p = ui.painter();
    p.text(r.left_center(), Align2::LEFT_CENTER, label, font(14.0), INK);
    let pill = Rect::from_min_size(pos2(r.right() - 38.0, r.center().y - 10.0), vec2(38.0, 20.0));
    p.rect_filled(pill, 10, if *on { GPU } else { RAISED });
    let knob = if *on { pill.right() - 10.0 } else { pill.left() + 10.0 };
    p.circle_filled(pos2(knob, pill.center().y), 7.0, INK);
    if response.has_focus() {
        let ring = pill.expand(2.0);
        p.rect_stroke(ring, 12, Stroke::new(1.5, INK), egui::StrokeKind::Outside);
    }
}

fn settings(ui: &mut Ui, c: &mut Config, startup: &mut bool) {
    title(ui, "Cores e limites");
    switch(ui, &mut c.temp_colors, "Mudar de cor conforme a temperatura");

    let columns = [("CPU", &mut c.cpu_warn, &mut c.cpu_limit), ("GPU", &mut c.gpu_warn, &mut c.gpu_limit)];
    let limits = |ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>| {
        let drag = egui::DragValue::new(value).range(range).speed(0.5).max_decimals(0);
        ui.add_sized(vec2(64.0, 26.0), drag.suffix(" °C"));
    };
    for (name, warn, limit) in columns {
        ui.horizontal(|ui| {
            ui.set_min_height(30.0);
            let (r, _) = ui.allocate_exact_size(vec2(32.0, 26.0), Sense::hover());
            ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, bold(14.0), INK);
            for (color, text) in [(WARN, "Atenção em"), (HIGH, "Alta em")] {
                ui.add_space(12.0);
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 26.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 5.0, color);
                ui.label(RichText::new(text).color(MUTED));
                if color == WARN {
                    limits(ui, warn, 30.0..=*limit - 1.0);
                } else {
                    limits(ui, limit, *warn + 1.0..=110.0);
                }
            }
        });
    }
    ui.label(RichText::new("Abaixo de atenção, a temperatura é boa e fica verde.").size(13.0).color(MUTED));

    ui.add_space(14.0);
    title(ui, "Comportamento");
    switch(ui, startup, "Iniciar junto com o Windows, na bandeja");
    switch(ui, &mut c.alerts, "Avisar quando a temperatura ficar alta");
    switch(ui, &mut c.close_to_tray, "Continuar na bandeja ao fechar a janela");
    switch(ui, &mut c.always_on_top, "Manter a janela sempre por cima");
    switch(ui, &mut c.check_updates, "Procurar atualizações sozinho");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_names() {
        assert_eq!(short_cpu_name("AMD Ryzen 5 3600 6-Core Processor"), "Ryzen 5 3600");
        assert_eq!(short_cpu_name("AMD Ryzen 7 2700X Eight-Core Processor"), "Ryzen 7 2700X");
        assert_eq!(short_cpu_name("12th Gen Intel(R) Core(TM) i5-12400F"), "Core i5-12400F");
        assert_eq!(short_cpu_name("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz"), "Core i7-9700K");
        assert_eq!(short_cpu_name("Intel(R) Core(TM) Ultra 7 265K"), "Core Ultra 7 265K");
    }

    #[test]
    fn ages() {
        assert_eq!(ago(0), "agora");
        assert_eq!(ago(59), "há 59 s");
        assert_eq!(ago(125), "há 2 min 05 s");
        assert_eq!(ago(600), "há 10 min");
    }
}
