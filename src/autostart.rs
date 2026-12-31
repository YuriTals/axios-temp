//! Início junto com o Windows, por uma tarefa agendada.
//!
//! A chave `Run` do registro não serve: o app precisa de administrador para ler
//! a CPU, e o UAC apareceria a cada login. A tarefa abre já elevada, sem perguntar.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::win;

/// O desinstalador apaga a tarefa por este nome.
const TASK: &str = "Axios Temp";

fn schtasks(args: &[&str]) -> Result<(), String> {
    let exe = win::system_dir().ok_or("não achei a pasta do sistema")?.join("schtasks.exe");
    let status = Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("o Agendador de Tarefas não abriu ({e})"))?;
    match status.code() {
        Some(0) => Ok(()),
        code => Err(format!("o Agendador de Tarefas recusou (código {})", code.unwrap_or(-1))),
    }
}

pub fn enabled() -> bool {
    schtasks(&["/Query", "/TN", TASK]).is_ok()
}

/// Precisa rodar como administrador.
pub fn set(on: bool) -> Result<(), String> {
    if !on {
        return if enabled() { schtasks(&["/Delete", "/TN", TASK, "/F"]) } else { Ok(()) };
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let user = win::user_sid().ok_or("não consegui identificar o usuário")?;
    let programs = win::program_files().ok_or("não achei a pasta Arquivos de Programas")?;
    let xml = task_xml(&exe, &user, exe.starts_with(&programs));

    // Como no instalador do driver: uma pasta em que só administradores
    // escrevem, para ninguém trocar o arquivo antes de o Windows ler.
    let dir = programs.join("Axios Temp");
    let file = dir.join("tarefa.xml");
    let utf16: Vec<u8> =
        std::iter::once(0xFEFF).chain(xml.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    let result = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&file, utf16))
        .map_err(|e| format!("não consegui gravar a tarefa ({e})"))
        .and_then(|()| schtasks(&["/Create", "/TN", TASK, "/XML", &file.to_string_lossy(), "/F"]));
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_dir(&dir); // só sai se estiver vazia
    result
}

/// `protected`: o .exe está em Arquivos de Programas. Fora de lá qualquer
/// programa poderia trocá-lo e ganhar administrador, então a tarefa não eleva.
fn task_xml(exe: &Path, user: &str, protected: bool) -> String {
    let level = if protected { "HighestAvailable" } else { "LeastPrivilege" };
    let exe = exe.to_string_lossy().replace('&', "&amp;");
    // Sem estes ajustes o Windows encerraria o app após 3 dias e não o abriria
    // num notebook fora da tomada.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger><UserId>{user}</UserId></LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>{level}</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--hidden</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_protected_exe_starts_elevated() {
        let xml = |protected| task_xml(Path::new(r"C:\a & b\axios-temp.exe"), "S-1-5-21-1", protected);
        assert!(xml(true).contains("<RunLevel>HighestAvailable<"));
        assert!(xml(false).contains("<RunLevel>LeastPrivilege<"));
        assert!(xml(true).contains(r"<Command>C:\a &amp; b\axios-temp.exe<"));
    }

    #[test]
    fn current_user_has_a_sid() {
        assert!(win::user_sid().unwrap().starts_with("S-1-5-"));
    }
}
