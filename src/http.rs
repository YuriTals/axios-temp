//! Download por HTTPS com o WinHTTP, que já vem no Windows: usa o proxy e os
//! certificados do sistema e segue os redirecionamentos do GitHub.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

use crate::win::wide;

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, String> {
        if raw.is_null() { Err(last_error()) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn last_error() -> String {
    format!("sem conexão com o servidor (erro {})", unsafe { GetLastError() })
}

fn check(ok: i32) -> Result<(), String> {
    if ok != 0 { Ok(()) } else { Err(last_error()) }
}

/// Separa o endereço em (https, servidor, porta, caminho).
fn split_url(url: &str) -> Option<(bool, &str, u16, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let (host, path) = rest.split_at(rest.find('/')?);
    match host.split_once(':') {
        Some((host, port)) => Some((secure, host, port.parse().ok()?, path)),
        None => Some((secure, host, if secure { 443 } else { 80 }, path)),
    }
}

fn header(request: &Handle, what: u32) -> Option<u32> {
    let (mut value, mut len) = (0u32, 4u32);
    let query = what | WINHTTP_QUERY_FLAG_NUMBER;
    let out = (&raw mut value).cast();
    let ok = unsafe { WinHttpQueryHeaders(request.0, query, null(), out, &mut len, null_mut()) };
    (ok != 0).then_some(value)
}

/// Baixa `url` para a memória, recusando respostas maiores que `limit`.
/// `progress` recebe a fração já baixada, quando o servidor informa o tamanho.
pub fn get(url: &str, limit: usize, mut progress: impl FnMut(f32)) -> Result<Vec<u8>, String> {
    let (secure, host, port, path) = split_url(url).ok_or("endereço inválido")?;
    let (host, path) = (wide(host), wide(path));
    let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
    unsafe {
        // Declarados nesta ordem para serem fechados na inversa.
        let agent = wide("AxiosTemp");
        let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(agent.as_ptr(), proxy, null(), null(), 0))?;
        check(WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000))?;
        let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
        let verb = wide("GET");
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        ))?;
        check(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;

        match header(&request, WINHTTP_QUERY_STATUS_CODE) {
            Some(200) => {}
            code => return Err(format!("o servidor respondeu {}", code.unwrap_or(0))),
        }
        let total = header(&request, WINHTTP_QUERY_CONTENT_LENGTH).map(|n| n as usize);
        let mut body = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0;
            let room = chunk.len() as u32;
            check(WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), room, &mut read))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > limit {
                return Err("arquivo maior que o esperado".into());
            }
            if let Some(total) = total.filter(|&t| t > 0) {
                progress(body.len() as f32 / total as f32);
            }
        }
        if total.is_some_and(|t| t != body.len()) {
            return Err("o download veio incompleto".into());
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// Servidor de uma resposta só; devolve o endereço dele.
    fn serve(response: &'static [u8]) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/arquivo", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            stream.write_all(response).unwrap();
        });
        url
    }

    #[test]
    fn urls() {
        assert_eq!(split_url("https://a.com/b/c"), Some((true, "a.com", 443, "/b/c")));
        assert_eq!(split_url("http://127.0.0.1:81/x"), Some((false, "127.0.0.1", 81, "/x")));
        assert_eq!(split_url("ftp://a.com/b"), None);
    }

    #[test]
    fn downloads_and_reports_progress() {
        let url = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nteste");
        let mut last = 0.0;
        assert_eq!(get(&url, 100, |f| last = f).unwrap(), b"teste");
        assert_eq!(last, 1.0);
    }

    #[test]
    fn refuses_errors_and_oversized_files() {
        let url = serve(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert_eq!(get(&url, 100, |_| ()), Err("o servidor respondeu 404".into()));
        let url = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nteste");
        assert_eq!(get(&url, 4, |_| ()), Err("arquivo maior que o esperado".into()));
    }

    /// Usa a internet: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn follows_github_redirects() {
        let url = "https://github.com/YuriTals/axios-cleaner/releases/latest/download/latest.json";
        assert!(get(url, 1 << 20, |_| ()).unwrap().starts_with(b"{"));
    }
}
