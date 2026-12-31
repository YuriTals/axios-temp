//! Instala o driver PawnIO a partir do instalador oficial embutido no app.

use std::process::Command;

use crate::{pawnio, win};

/// PawnIO_setup.exe 2.2.0, sem modificação e assinado pelo autor.
static SETUP: &[u8] = include_bytes!("../assets/pawnio/PawnIO_setup.exe");

const REBOOT_REQUIRED: i32 = 3010;

/// Chamado pelo instalador do app (`--setup-driver`); devolve o código de saída.
pub fn setup() -> i32 {
    match pawnio::PawnIo::open() {
        Err(pawnio::OpenError::NotInstalled) => run().unwrap_or(1),
        _ => 0, // já instalado
    }
}

/// Precisa rodar como administrador. Espera o instalador terminar.
pub fn install() -> Result<(), String> {
    match run()? {
        0 => Ok(()),
        REBOOT_REQUIRED => Err("reinicie o Windows para concluir a instalação".into()),
        code => Err(format!("o instalador falhou (código {code})")),
    }
}

fn run() -> Result<i32, String> {
    // Arquivos de Programas só aceita escrita de administradores: ninguém troca
    // o instalador nem planta uma DLL ao lado dele antes de ele rodar.
    let dir = win::program_files().ok_or("não achei a pasta Arquivos de Programas")?;
    let dir = dir.join("Axios Temp");
    let setup = dir.join("PawnIO_setup.exe");
    let result = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&setup, SETUP))
        .and_then(|()| Command::new(&setup).args(["-install", "-silent"]).status());
    let _ = std::fs::remove_file(&setup);
    let _ = std::fs::remove_dir(&dir); // só sai se estiver vazia

    let status = result.map_err(|e| format!("o instalador não rodou ({e})"))?;
    Ok(status.code().unwrap_or(-1))
}
