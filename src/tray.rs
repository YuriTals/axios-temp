//! Thread dos sensores e dos ícones da bandeja.
//!
//! Tudo roda numa janela Win32 oculta com timer próprio, então o
//! monitoramento continua mesmo com a janela principal escondida.

use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering};

use eframe::egui;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, DIB_RGB_COLORS, DT_CENTER, DT_NOCLIP, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, GdiFlush, NONANTIALIASED_QUALITY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::model::{Alarm, Level, Shared};
use crate::sensors::Sensors;
use crate::updates::Update;
use crate::win::{copy_wide, wide};

const CLASS: &str = "AxiosTempTray";
const SHOW_MESSAGE: &str = "AxiosTemp.Show";
const WM_TRAY: u32 = WM_APP + 1;
const CPU_ICON: u32 = 1;
const GPU_ICON: u32 = 2;
const CMD_OPEN: usize = 1;
const CMD_QUIT: usize = 2;

/// Janela principal; preenchida quando o egui a cria.
pub static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
/// Janela oculta desta instância.
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

fn main_hwnd() -> HWND {
    MAIN_HWND.load(Ordering::Acquire) as HWND
}

pub fn hide_main() {
    unsafe { ShowWindow(main_hwnd(), SW_HIDE) };
}

/// Conclui a abertura escondida: o eframe sempre mostra a janela depois do
/// primeiro quadro, então ela nasce encoberta e aqui é escondida de verdade.
/// `false` enquanto esse quadro não saiu.
pub fn finish_hidden_start() -> bool {
    let hwnd = main_hwnd();
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return false;
    }
    hide_main();
    crate::win::cloak(hwnd, false);
    true
}

fn show_main() {
    let hwnd = main_hwnd();
    if hwnd.is_null() {
        return;
    }
    unsafe {
        ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(hwnd);
    }
}

fn message(name: &str) -> u32 {
    unsafe { RegisterWindowMessageW(wide(name).as_ptr()) }
}

/// Já existe outro Axios Temp aberto?
pub fn running_instance() -> Option<HWND> {
    let hwnd = unsafe { FindWindowW(wide(CLASS).as_ptr(), null()) };
    (!hwnd.is_null()).then_some(hwnd)
}

/// Pede para a instância que já está aberta mostrar a janela dela.
pub fn ask_to_show(hwnd: HWND) {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        AllowSetForegroundWindow(pid);
        PostMessageW(hwnd, message(SHOW_MESSAGE), 0, 0);
    }
}

fn icon_data(hwnd: HWND, id: u32) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = id;
    d
}

/// Tira os ícones da bandeja antes de o processo terminar.
pub fn remove_icons() {
    let hwnd = TRAY_HWND.load(Ordering::Acquire) as HWND;
    for id in [CPU_ICON, GPU_ICON] {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd, id)) };
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Style {
    color: u32,
    /// Número branco sobre fundo vermelho.
    hot: bool,
    /// Traço embaixo do número, da mesma cor dele.
    underline: bool,
}

struct Icon {
    id: u32,
    label: &'static str,
    /// Cor do número quando as cores por temperatura estão desligadas.
    color: u32,
    /// O que está desenhado agora.
    shown: Option<(String, Style)>,
    handle: HICON,
    alarm: Alarm,
}

impl Icon {
    fn new(id: u32, label: &'static str, color: u32) -> Self {
        Self { id, label, color, shown: None, handle: null_mut(), alarm: Alarm::default() }
    }

    fn set(&mut self, hwnd: HWND, text: String, style: Style, tip: &str) {
        let is_new = self.shown.is_none();
        let redraw = self.shown.as_ref().is_none_or(|(t, s)| *t != text || *s != style);
        let old = self.handle;
        if redraw {
            let icon = draw_icon(&text, style);
            if icon.is_null() {
                return;
            }
            self.handle = icon;
        }
        let mut d = icon_data(hwnd, self.id);
        d.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = self.handle;
        copy_wide(&mut d.szTip, tip);
        let ok = unsafe { Shell_NotifyIconW(if is_new { NIM_ADD } else { NIM_MODIFY }, &d) } != 0;
        if redraw && !old.is_null() {
            unsafe { DestroyIcon(old) };
        }
        // Se a barra de tarefas não aceitou, tenta adicionar no próximo tique.
        self.shown = ok.then_some((text, style));
    }

    fn remove(&mut self, hwnd: HWND) {
        if self.shown.take().is_some() {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd, self.id)) };
        }
    }

    fn balloon(&self, hwnd: HWND, flags: u32, title: &str, text: &str) {
        let mut d = icon_data(hwnd, self.id);
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = flags;
        copy_wide(&mut d.szInfoTitle, title);
        copy_wide(&mut d.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }
}

/// Desenha o número como o Core Temp: Tahoma 8 sem suavização, só pixels
/// cheios, que é o que fica nítido em 16 px.
fn draw_icon(text: &str, style: Style) -> HICON {
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = size;
        info.bmiHeader.biHeight = -size;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB as _;

        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            DeleteDC(dc);
            return null_mut();
        }
        let height = size * 11 / 16; // 8 pt a 96 DPI
        let face = wide("Tahoma");
        let quality = NONANTIALIASED_QUALITY as _;
        let font = CreateFontW(-height, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, quality, 0, face.as_ptr());
        let old_bitmap = SelectObject(dc, bitmap as _);
        let old_font = SelectObject(dc, font as _);
        SetBkMode(dc, TRANSPARENT as _);
        SetTextColor(dc, 0x00FF_FFFF);
        let mut rect = RECT { left: -size, top: 0, right: size * 2, bottom: size };
        let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP;
        DrawTextW(dc, wide(text).as_ptr(), -1, &mut rect, format as _);
        GdiFlush();

        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        for p in pixels {
            *p = match (*p & 0xFF != 0, style.hot) {
                (true, false) => 0xFF00_0000 | style.color,
                (false, false) => 0,
                (true, true) => 0xFFFF_FFFF,
                (false, true) => 0xFFC8_1E1E,
            };
        }

        if style.underline {
            let color = if style.hot { 0xFFFFFF } else { style.color };
            let thick = (size / 8) as usize;
            let all = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
            let start = all.len() - thick * size as usize;
            all[start..].fill(0xFF00_0000 | color);
        }

        SelectObject(dc, old_bitmap);
        SelectObject(dc, old_font);
        let mask = CreateBitmap(size, size, 1, 1, null());
        let mut icon: ICONINFO = std::mem::zeroed();
        icon.fIcon = 1;
        icon.hbmMask = mask;
        icon.hbmColor = bitmap;
        let handle = CreateIconIndirect(&icon);

        DeleteObject(font as _);
        DeleteObject(mask as _);
        DeleteObject(bitmap as _);
        DeleteDC(dc);
        handle
    }
}

struct Tray {
    shared: Shared,
    ctx: egui::Context,
    sensors: Sensors,
    cpu: Icon,
    gpu: Icon,
    /// Versão nova que já foi avisada.
    announced: Option<String>,
    taskbar_created: u32,
    show: u32,
}

impl Tray {
    fn tick(&mut self, hwnd: HWND) {
        self.sensors.update(&self.shared);
        let (cpu, gpu, config) = {
            let s = self.shared.lock();
            (s.cpu_temp, s.gpu_temp(), s.config.clone())
        };
        let icons = [
            (&mut self.cpu, cpu, config.cpu_warn, config.cpu_limit),
            (&mut self.gpu, gpu, config.gpu_warn, config.gpu_limit),
        ];
        for (icon, temp, warn, limit) in icons {
            match temp {
                Some(t) => {
                    let tip = format!("{} {t:.0} °C - Axios Temp", icon.label);
                    let level = Level::of(t, warn, limit);
                    let color = match level {
                        _ if !config.temp_colors => icon.color,
                        Level::Good => 0x5CFF7A,
                        Level::Warn | Level::High => 0xFFD800,
                    };
                    // Com as duas na mesma cor, o traço diz qual é a GPU.
                    let underline = config.temp_colors && icon.id == GPU_ICON;
                    let style = Style { color, hot: level == Level::High, underline };
                    icon.set(hwnd, format!("{t:.0}"), style, &tip);
                }
                // Sem nenhum sensor ainda resta um ícone, senão a janela
                // escondida ficaria inacessível.
                None if icon.id == CPU_ICON && gpu.is_none() => {
                    let style = Style { color: icon.color, hot: false, underline: false };
                    icon.set(hwnd, "?".into(), style, "Axios Temp - sem sensores");
                }
                None => icon.remove(hwnd),
            }
            if icon.alarm.check(temp, limit) && config.alerts {
                icon.balloon(
                    hwnd,
                    NIIF_WARNING,
                    &format!("{} a {:.0} °C", icon.label, temp.unwrap_or_default()),
                    &format!("Passou do limite de {limit:.0} °C que você definiu."),
                );
            }
        }
        self.announce_update(hwnd);
        if unsafe { IsWindowVisible(main_hwnd()) } != 0 {
            self.ctx.request_repaint();
        }
    }

    /// Avisa uma vez por versão; com a janela aberta, o rodapé dela já mostra.
    fn announce_update(&mut self, hwnd: HWND) {
        let Update::Available(version) = self.shared.lock().update.clone() else { return };
        if self.announced.as_ref() == Some(&version) {
            return;
        }
        if unsafe { IsWindowVisible(main_hwnd()) } == 0 {
            let Some(icon) = [&self.cpu, &self.gpu].into_iter().find(|i| i.shown.is_some()) else {
                return;
            };
            let title = format!("Axios Temp {version} disponível");
            icon.balloon(hwnd, NIIF_INFO, &title, "Clique aqui para abrir o app e atualizar.");
        }
        self.announced = Some(version);
    }
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

/// Só entra se o estado não estiver em uso: o Windows pode reentrar no
/// `wndproc` no meio de outra mensagem.
fn with_tray<R>(f: impl FnOnce(&mut Tray) -> R) -> Option<R> {
    TRAY.with(|t| t.try_borrow_mut().ok()?.as_mut().map(f))
}

fn menu(hwnd: HWND) {
    let cmd = unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, CMD_OPEN, wide("Abrir Axios Temp").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, CMD_QUIT, wide("Sair").as_ptr());
        SetMenuDefaultItem(menu, CMD_OPEN as u32, 0);
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // Sem isto o menu não fecha quando se clica fora dele.
        SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
        let cmd = TrackPopupMenu(menu, flags, at.x, at.y, 0, hwnd, null());
        DestroyMenu(menu);
        cmd as usize
    };
    match cmd {
        CMD_OPEN => show_main(),
        CMD_QUIT => {
            remove_icons();
            std::process::exit(0);
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            with_tray(|t| t.tick(hwnd));
            return 0;
        }
        WM_TRAY => {
            match lp as u32 {
                WM_LBUTTONUP | NIN_BALLOONUSERCLICK => show_main(),
                WM_RBUTTONUP => menu(hwnd),
                _ => {}
            }
            return 0;
        }
        _ => {}
    }
    if let Some((taskbar_created, show)) = with_tray(|t| (t.taskbar_created, t.show)) {
        if msg == show {
            show_main();
            return 0;
        }
        if msg == taskbar_created {
            // O Explorer reiniciou: os ícones sumiram e serão recriados.
            with_tray(|t| {
                t.cpu.shown = None;
                t.gpu.shown = None;
            });
            return 0;
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

pub fn spawn(shared: Shared, ctx: egui::Context) {
    std::thread::Builder::new()
        .name("sensores".into())
        .spawn(move || run(shared, ctx))
        .expect("não foi possível criar a thread dos sensores");
}

fn run(shared: Shared, ctx: egui::Context) {
    let hwnd = unsafe {
        let class = wide(CLASS);
        let instance = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let (name, none) = (class.as_ptr(), null_mut());
        CreateWindowExW(0, name, name, 0, 0, 0, 0, 0, none, null_mut(), instance, null())
    };
    TRAY_HWND.store(hwnd as isize, Ordering::Release);

    let (taskbar_created, show) = (message("TaskbarCreated"), message(SHOW_MESSAGE));
    for m in [taskbar_created, show] {
        // Elevado, o app não receberia mensagens de processos comuns.
        unsafe { ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, null_mut()) };
    }

    let name = shared.lock().cpu_name.clone();
    let mut tray = Tray {
        shared,
        ctx,
        sensors: Sensors::open(&name),
        cpu: Icon::new(CPU_ICON, "CPU", 0xFFD800),
        gpu: Icon::new(GPU_ICON, "GPU", 0x7FF0FF),
        announced: None,
        taskbar_created,
        show,
    };
    tray.tick(hwnd);
    TRAY.with(|t| *t.borrow_mut() = Some(tray));

    unsafe {
        SetTimer(hwnd, 1, 1000, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
