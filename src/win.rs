//! Pequenos utilitários de Win32.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use eframe::egui::Color32;

use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LocalFree};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_CLOAK, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, IsUserAnAdmin, SHGetKnownFolderPath, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copia `s` para um buffer fixo, sempre terminando em zero.
pub fn copy_wide(dst: &mut [u16], s: &str) {
    dst.fill(0);
    let room = dst.len() - 1;
    for (d, c) in dst[..room].iter_mut().zip(s.encode_utf16()) {
        *d = c;
    }
}

// Estas pastas vêm do Windows, e não de variáveis de ambiente, que qualquer
// programa do usuário pode alterar antes de o app rodar elevado.

pub fn system_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (len > 0 && len < buf.len()).then(|| OsString::from_wide(&buf[..len]).into())
}

pub fn program_files() -> Option<PathBuf> {
    unsafe {
        let mut p = null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut p);
        let path = (hr == 0).then(|| {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            OsString::from_wide(std::slice::from_raw_parts(p, len)).into()
        });
        CoTaskMemFree(p as _);
        path
    }
}

const CPU_KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";

pub fn cpu_name() -> Option<String> {
    let mut buf = [0u16; 256];
    let mut len = size_of_val(&buf) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(CPU_KEY).as_ptr(),
            wide("ProcessorNameString").as_ptr(),
            RRF_RT_REG_SZ as _,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]).trim().to_owned())
}

pub fn cpu_base_mhz() -> Option<f64> {
    let mut mhz = 0u32;
    let mut len = 4u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(CPU_KEY).as_ptr(),
            wide("~MHz").as_ptr(),
            RRF_RT_REG_DWORD as _,
            null_mut(),
            (&raw mut mhz).cast(),
            &mut len,
        )
    };
    (rc == 0 && mhz > 0).then_some(mhz as f64)
}

/// Pinta a barra de título com as cores do app (Windows 11; antes disso, nada muda).
pub fn paint_title_bar(hwnd: HWND, back: Color32, text: Color32) {
    for (what, c) in [(DWMWA_CAPTION_COLOR, back), (DWMWA_TEXT_COLOR, text)] {
        let bgr = u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
        unsafe { DwmSetWindowAttribute(hwnd, what as _, (&raw const bgr).cast(), 4) };
    }
}

/// Esconde a janela da tela mesmo que ela esteja "visível" para o Windows.
pub fn cloak(hwnd: HWND, on: bool) {
    let on = on as i32;
    unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK as _, (&raw const on).cast(), 4) };
}

/// Este processo está rodando como administrador?
pub fn is_elevated() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// SID do usuário deste processo, no formato `S-1-5-...`.
pub fn user_sid() -> Option<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        // TOKEN_USER seguido do SID (até 68 bytes); u64 garante o alinhamento.
        let mut buf = [0u64; 16];
        let mut len = 0;
        let size = size_of_val(&buf) as u32;
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size, &mut len);
        CloseHandle(token);
        let mut text = null_mut();
        let sid = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        if ok == 0 || ConvertSidToStringSidW(sid, &mut text) == 0 {
            return None;
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Some(sid)
    }
}

/// ShellExecute devolve um valor maior que 32 quando dá certo.
fn shell(verb: &str, file: &str, args: &str) -> bool {
    let rc = unsafe {
        ShellExecuteW(
            null_mut(),
            wide(verb).as_ptr(),
            wide(file).as_ptr(),
            wide(args).as_ptr(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    rc as isize > 32
}

/// Abre outra instância elevada. `false` se o usuário recusar o UAC.
pub fn relaunch_elevated(args: &str) -> bool {
    match std::env::current_exe() {
        Ok(exe) => shell("runas", &exe.to_string_lossy(), &format!("--elevated {args}")),
        Err(_) => false,
    }
}
