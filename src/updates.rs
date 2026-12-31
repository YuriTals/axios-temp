//! Atualizações: consulta a última release no GitHub, baixa o instalador e o
//! executa. Quem publica é o `scripts/release.mjs`.
//!
//! O app roda como administrador, então só aceita um instalador assinado com a
//! chave do projeto, mesmo que a conta do GitHub seja invadida.

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use ed25519_compact::{PublicKey, Signature};
use eframe::egui;
use serde::Deserialize;

use crate::model::Shared;
use crate::{http, tray, win};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/YuriTals/axios-temp/releases";
/// Par da chave privada usada em `scripts/release.mjs`.
const PUBLIC_KEY: &str = "efda5f9d65bcb2b2968c964fc78ab41ae1d92057dc403efb625164a0f54b7e37";

const MANIFEST_LIMIT: usize = 64 * 1024;
const SETUP_LIMIT: usize = 64 * 1024 * 1024;
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// No login a rede pode ainda não estar pronta.
const RETRY: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Update {
    #[default]
    Idle,
    Checking,
    /// Só depois de uma procura pedida pelo usuário.
    UpToDate,
    Available(String),
    Downloading(u8),
    Failed(String),
}

impl Update {
    fn busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading(_))
    }
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    signature: String,
}

type Version = (u32, u32, u32);

/// Só aceita `x.y.z`: a versão também entra no endereço do download.
fn parse_version(s: &str) -> Option<Version> {
    let mut parts = s.split('.').map(|p| {
        let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| p.parse().ok()).flatten()
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn is_newer(candidate: &str, current: &str) -> Option<bool> {
    Some(parse_version(candidate)? > parse_version(current)?)
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// A versão faz parte do que foi assinado: um instalador antigo não passa por novo.
fn verify(version: &str, setup: &[u8], signature: &str) -> bool {
    let check = || {
        let key = PublicKey::from_slice(&from_hex(PUBLIC_KEY)?).ok()?;
        let signature = Signature::from_slice(&from_hex(signature)?).ok()?;
        let message = [format!("Axios Temp {version}\n").as_bytes(), setup].concat();
        key.verify(message, &signature).ok()
    };
    check().is_some()
}

/// A última release, se for mais nova que este app.
fn latest() -> Result<Option<Manifest>, String> {
    let url = format!("{RELEASES}/latest/download/latest.json");
    let bytes = http::get(&url, MANIFEST_LIMIT, |_| ())?;
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|_| "resposta inesperada do servidor")?;
    let newer = is_newer(&manifest.version, VERSION).ok_or("resposta inesperada do servidor")?;
    Ok(newer.then_some(manifest))
}

fn set(shared: &Shared, ctx: &egui::Context, update: Update) {
    shared.lock().update = update;
    ctx.request_repaint();
}

/// Reserva a vez, para nunca haver duas procuras ou downloads juntos.
fn begin(shared: &Shared, update: Update) -> bool {
    let mut s = shared.lock();
    let free = !s.demo && !s.update.busy();
    if free {
        s.update = update;
    }
    free
}

/// `asked`: o usuário pediu, então a resposta aparece mesmo sem novidade.
/// Devolve `false` se não conseguiu consultar.
fn check(shared: &Shared, ctx: &egui::Context, asked: bool) -> bool {
    if !begin(shared, Update::Checking) {
        return true;
    }
    ctx.request_repaint();
    let found = latest();
    let ok = found.is_ok();
    let update = match found {
        Ok(Some(m)) => Update::Available(m.version),
        Ok(None) if asked => Update::UpToDate,
        Err(e) if asked => Update::Failed(e),
        _ => Update::Idle,
    };
    set(shared, ctx, update);
    ok
}

fn setup_path() -> Option<PathBuf> {
    Some(win::program_files()?.join("Axios Temp").join("atualizacao.exe"))
}

fn download_and_run(shared: &Shared, ctx: &egui::Context) -> Result<(), String> {
    if !win::is_elevated() {
        return Err("precisa de administrador".into());
    }
    let Some(manifest) = latest()? else {
        set(shared, ctx, Update::UpToDate);
        return Ok(());
    };
    let v = &manifest.version;
    let url = format!("{RELEASES}/download/v{v}/AxiosTemp-{v}-setup.exe");
    let mut shown = 0;
    let setup = http::get(&url, SETUP_LIMIT, |fraction| {
        let percent = (fraction * 100.0) as u8;
        if percent != shown {
            shown = percent;
            set(shared, ctx, Update::Downloading(percent));
        }
    })?;
    if !verify(v, &setup, &manifest.signature) {
        return Err("a assinatura do instalador não confere".into());
    }

    // Como no driver: só administradores escrevem aqui, então ninguém troca o
    // arquivo entre a conferência e a execução.
    let path = setup_path().ok_or("não achei a pasta Arquivos de Programas")?;
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, setup))
        .and_then(|()| Command::new(&path).args(["/S", "/UPDATE"]).spawn())
        .map_err(|e| format!("o instalador não abriu ({e})"))?;
    // O instalador troca o .exe e abre o app de novo.
    tray::remove_icons();
    std::process::exit(0);
}

fn install(shared: &Shared, ctx: &egui::Context) {
    if !begin(shared, Update::Downloading(0)) {
        return;
    }
    if let Err(e) = download_and_run(shared, ctx) {
        set(shared, ctx, Update::Failed(e));
    }
}

fn background(shared: &Shared, ctx: &egui::Context, work: fn(&Shared, &egui::Context)) {
    let (shared, ctx) = (shared.clone(), ctx.clone());
    let _ = std::thread::Builder::new().name("atualizar".into()).spawn(move || work(&shared, &ctx));
}

pub fn check_now(shared: &Shared, ctx: &egui::Context) {
    background(shared, ctx, |s, c| {
        check(s, c, true);
    });
}

/// Precisa rodar como administrador.
pub fn install_now(shared: &Shared, ctx: &egui::Context) {
    background(shared, ctx, install);
}

/// Procura ao abrir e depois de tempos em tempos.
/// `update`: esta instância foi aberta como administrador só para atualizar.
pub fn spawn(shared: &Shared, ctx: &egui::Context, update: bool) {
    if update {
        install_now(shared, ctx);
    }
    background(shared, ctx, |shared, ctx| {
        // Sobra da última atualização; o instalador leva um instante para fechar.
        std::thread::sleep(Duration::from_secs(5));
        if win::is_elevated()
            && !shared.lock().update.busy()
            && let Some(path) = setup_path()
        {
            let _ = std::fs::remove_file(path);
        }
        loop {
            let (wanted, waiting) = {
                let s = shared.lock();
                (s.config.check_updates, matches!(s.update, Update::Available(_) | Update::Failed(_)))
            };
            // Um aviso ou erro já na tela continua lá até o usuário agir.
            let ok = !wanted || waiting || check(shared, ctx, false);
            std::thread::sleep(if ok { CHECK_EVERY } else { RETRY });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assinado com a chave do projeto: mensagem "Axios Temp 0.0.0\nteste".
    const SIGNATURE: &str = "e6ebafc2147089a1d7e76f7734f32a7c4708bcb7c191fc1bb451cb1fbfc637c127b7858621d7783e76902982e67f3f92282aedf372de65e1f7f17f67781ad50b";

    #[test]
    fn only_the_signed_installer_and_version_pass() {
        assert!(verify("0.0.0", b"teste", SIGNATURE));
        assert!(!verify("0.0.0", b"Teste", SIGNATURE));
        assert!(!verify("9.0.0", b"teste", SIGNATURE));
        assert!(!verify("0.0.0", b"teste", ""));
        assert!(!verify("0.0.0", b"teste", &"0".repeat(128)));
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(is_newer("0.10.0", "0.9.9"), Some(true));
        assert_eq!(is_newer("0.2.0", "0.2.0"), Some(false));
        assert_eq!(is_newer("0.1.9", "0.2.0"), Some(false));
        for bad in ["", "1.2", "1.2.3.4", "1.2.x", "+1.2.3", "1.2.3/../..", "v1.2.3"] {
            assert_eq!(is_newer(bad, "0.1.0"), None, "{bad}");
        }
        assert!(parse_version(VERSION).is_some());
    }

    #[test]
    fn hex() {
        assert_eq!(from_hex("00ff"), Some(vec![0, 255]));
        assert_eq!(from_hex("0"), None);
        assert_eq!(from_hex("é0"), None);
    }
}
