//! **Webcam e microfoni dalla sessione dell'utente** (Windows).
//!
//! Il servizio gira come SYSTEM nella sessione 0, separata da chi usa il PC.
//! Lì Windows può non elencare webcam e microfoni, o negarli: la privacy si
//! decide per utente. Quando dal servizio non si vede niente, ffmpeg si avvia
//! con l'accesso dell'utente collegato:
//!
//! ```text
//! servizio ── lanusb in-user-session ffmpeg … (sessione 0, tubi normali)
//!               └─ lanusb user-io ID ffmpeg … (sessione dell'utente)
//!                    └─ ffmpeg
//! ```
//!
//! I due si parlano con tre named pipe dal nome a caso, aperte solo a SYSTEM e
//! a quell'utente. Se il servizio ferma il primo, il terzo tubo si chiude e
//! anche ffmpeg si ferma.

use std::path::{Path, PathBuf};

const RELAY: &str = "in-user-session";
const HELPER: &str = "user-io";

/// Il comando `exe args` fatto partire nella sessione dell'utente; `None` se
/// non serve (non siamo un servizio) o se non è collegato nessuno.
pub fn wrap(exe: &Path, args: &[String]) -> Option<(PathBuf, Vec<String>)> {
    if !needed() {
        return None;
    }
    let me = std::env::current_exe().ok()?;
    let mut a = vec![RELAY.to_string(), exe.to_string_lossy().into_owned()];
    a.extend(args.iter().cloned());
    Some((me, a))
}

/// Da chiamare all'inizio di `main`: se il programma è stato avviato per fare
/// da ponte lo fa e termina.
pub fn run_if_asked() {
    let mut a = std::env::args();
    let what = a.nth(1);
    let rest: Vec<String> = a.collect();
    match what.as_deref() {
        Some(RELAY) if !rest.is_empty() => std::process::exit(relay(&rest)),
        Some(HELPER) if rest.len() > 1 => std::process::exit(helper(&rest)),
        _ => {}
    }
}

/// Un argomento tra virgolette, come lo rilegge un programma Windows.
#[cfg_attr(not(windows), allow(dead_code))]
fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"', '\n']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes));
    out.push('"');
    out
}

#[cfg(not(windows))]
fn needed() -> bool {
    false
}

#[cfg(not(windows))]
fn relay(_: &[String]) -> i32 {
    2
}

#[cfg(not(windows))]
fn helper(_: &[String]) -> i32 {
    2
}

#[cfg(windows)]
use win::{helper, needed, relay};

#[cfg(windows)]
mod win {
    use super::{quote, HELPER};
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_USER};
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND};
    use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
    use windows_sys::Win32::System::RemoteDesktop::{WTSActive, WTSEnumerateSessionsW, WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSQueryUserToken, WTS_SESSION_INFOW};
    use windows_sys::Win32::System::Threading::{CreateProcessAsUserW, GetExitCodeProcess, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, INFINITE, PROCESS_INFORMATION, STARTUPINFOW};

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain([0]).collect()
    }

    fn session() -> u32 {
        let mut s = u32::MAX;
        // SAFETY: scrive un u32 nostro.
        unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut s) };
        s
    }

    /// L'accesso dell'utente che sta usando il PC: prima chi è davanti allo
    /// schermo, poi chi è collegato da remoto.
    fn user_token() -> Option<OwnedHandle> {
        let mut ids = Vec::new();
        // SAFETY: l'elenco è di Windows e si libera dopo averlo copiato.
        unsafe {
            let c = WTSGetActiveConsoleSessionId();
            if c != u32::MAX && c != 0 {
                ids.push(c);
            }
            let (mut p, mut n): (*mut WTS_SESSION_INFOW, u32) = (null_mut(), 0);
            if WTSEnumerateSessionsW(null_mut(), 0, 1, &mut p, &mut n) != 0 && !p.is_null() {
                for s in std::slice::from_raw_parts(p, n as usize) {
                    if s.State == WTSActive && s.SessionId != 0 && !ids.contains(&s.SessionId) {
                        ids.push(s.SessionId);
                    }
                }
                WTSFreeMemory(p.cast());
            }
            ids.into_iter().find_map(|id| {
                let mut t: HANDLE = null_mut();
                (WTSQueryUserToken(id, &mut t) != 0 && !t.is_null()).then(|| OwnedHandle::from_raw_handle(t.cast()))
            })
        }
    }

    pub fn needed() -> bool {
        session() == 0 && user_token().is_some()
    }

    /// SID dell'utente, come testo.
    fn user_sid(token: &OwnedHandle) -> Option<String> {
        // u64: TOKEN_USER contiene un puntatore, serve l'allineamento.
        let mut buf = [0u64; 32];
        let mut len = 0u32;
        // SAFETY: memoria nostra della misura dichiarata; la stringa si libera.
        unsafe {
            if GetTokenInformation(token.as_raw_handle().cast(), TokenUser, buf.as_mut_ptr().cast(), std::mem::size_of_val(&buf) as u32, &mut len) == 0 {
                return None;
            }
            let u = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut s: *mut u16 = null_mut();
            if ConvertSidToStringSidW(u.User.Sid, &mut s) == 0 {
                return None;
            }
            let n = (0..).take_while(|i| *s.add(*i) != 0).count();
            let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
            LocalFree(s.cast());
            Some(out)
        }
    }

    fn pipe(name: &str, inbound: bool, sddl: Option<&str>) -> std::io::Result<File> {
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: stringhe terminate da zero; il descrittore vive fino a dopo la creazione.
        unsafe {
            if let Some(s) = sddl {
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(s).as_ptr(), 1, &mut sd, null_mut()) == 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
            let h = CreateNamedPipeW(
                wide(name).as_ptr(),
                if inbound { PIPE_ACCESS_INBOUND } else { PIPE_ACCESS_OUTBOUND } | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                1 << 20,
                1 << 20,
                0,
                if sd.is_null() { null() } else { &sa },
            );
            let e = std::io::Error::last_os_error();
            if !sd.is_null() {
                LocalFree(sd.cast());
            }
            if h == INVALID_HANDLE_VALUE { Err(e) } else { Ok(File::from_raw_handle(h.cast())) }
        }
    }

    fn connect(p: &File) -> bool {
        // SAFETY: handle valido finché vive `p`.
        unsafe { ConnectNamedPipe(p.as_raw_handle().cast(), null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED }
    }

    fn start(token: Option<&OwnedHandle>, args: &[String]) -> std::io::Result<OwnedHandle> {
        let me = std::env::current_exe()?;
        let Some(token) = token else {
            let c = Command::new(me).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW).spawn()?;
            return Ok(c.into());
        };
        let line = std::iter::once(me.to_string_lossy().into_owned()).chain(args.iter().cloned()).map(|a| quote(&a)).collect::<Vec<_>>().join(" ");
        let (mut line, mut desk, app) = (wide(&line), wide("winsta0\\default"), wide(&me.to_string_lossy()));
        // SAFETY: strutture azzerate e compilate; tutte le stringhe vivono fino alla fine della chiamata.
        unsafe {
            let mut env = null_mut();
            let has_env = CreateEnvironmentBlock(&mut env, token.as_raw_handle().cast(), 0) != 0;
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            si.lpDesktop = desk.as_mut_ptr();
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessAsUserW(
                token.as_raw_handle().cast(),
                app.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                if has_env { env } else { null_mut() },
                null(),
                &si,
                &mut pi,
            );
            let e = std::io::Error::last_os_error();
            if has_env {
                DestroyEnvironmentBlock(env);
            }
            if ok == 0 {
                return Err(e);
            }
            drop(OwnedHandle::from_raw_handle(pi.hThread.cast()));
            Ok(OwnedHandle::from_raw_handle(pi.hProcess.cast()))
        }
    }

    /// Nella sessione 0: apre i tubi, avvia l'aiutante e travasa.
    pub fn relay(args: &[String]) -> i32 {
        match relay_inner(args) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("lanusb: {e}");
                3
            }
        }
    }

    fn relay_inner(args: &[String]) -> std::io::Result<i32> {
        // Fuori dalla sessione 0 (prove) l'aiutante parte come programma normale.
        let token = if session() == 0 { user_token() } else { None };
        let sddl = token.as_ref().and_then(user_sid).map(|s| format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{s})"));
        let id = uuid::Uuid::new_v4().simple().to_string();
        let name = |k: &str| format!(r"\\.\pipe\lanusb-{id}-{k}");
        let (o, e, c) = (pipe(&name("o"), true, sddl.as_deref())?, pipe(&name("e"), true, sddl.as_deref())?, pipe(&name("c"), false, sddl.as_deref())?);
        let mut a = vec![HELPER.to_string(), id];
        a.extend(args.iter().cloned());
        let child = start(token.as_ref(), &a)?;
        let joined = Arc::new(AtomicUsize::new(0));
        let pour = |mut p: File, err: bool| {
            let joined = joined.clone();
            std::thread::spawn(move || {
                if !connect(&p) {
                    return;
                }
                joined.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    let n = match p.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    let r = if err { std::io::stderr().write_all(&buf[..n]) } else { std::io::stdout().lock().write_all(&buf[..n]).and_then(|()| std::io::stdout().flush()) };
                    if r.is_err() {
                        // Chi ascoltava se n'è andato: si chiude tutto.
                        std::process::exit(0);
                    }
                }
            })
        };
        let threads = [pour(o, false), pour(e, true)];
        // Resta aperto finché viviamo: quando si chiude, l'aiutante si ferma.
        let _hold = std::thread::spawn(move || {
            connect(&c);
            loop {
                std::thread::park();
            }
        });
        let mut code = 1u32;
        // SAFETY: handle del processo valido.
        unsafe {
            if WaitForSingleObject(child.as_raw_handle().cast(), INFINITE) == WAIT_OBJECT_0 {
                GetExitCodeProcess(child.as_raw_handle().cast(), &mut code);
            }
        }
        // Se è morto senza collegarsi, i tubi aspetterebbero per sempre.
        if joined.load(Ordering::SeqCst) == 2 {
            for t in threads {
                let _ = t.join();
            }
        }
        Ok(code as i32)
    }

    /// Nella sessione dell'utente: ffmpeg con le uscite sui tubi.
    pub fn helper(args: &[String]) -> i32 {
        let name = |k: &str| format!(r"\\.\pipe\lanusb-{}-{k}", args[0]);
        let write = |k: &str| std::fs::OpenOptions::new().write(true).open(name(k));
        let (Ok(o), Ok(e), Ok(mut c)) = (write("o"), write("e"), File::open(name("c"))) else { return 4 };
        let Ok(mut child) = Command::new(&args[1]).args(&args[2..]).stdin(Stdio::null()).stdout(Stdio::from(o)).stderr(Stdio::from(e)).creation_flags(CREATE_NO_WINDOW).spawn() else { return 5 };
        let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let g = gone.clone();
        std::thread::spawn(move || {
            let _ = c.read(&mut [0u8; 1]);
            g.store(true, Ordering::SeqCst);
        });
        loop {
            match child.try_wait() {
                Ok(Some(s)) => return s.code().unwrap_or(1),
                Ok(None) if gone.load(Ordering::SeqCst) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return 0;
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(60)),
                Err(_) => return 1,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(quote("video=HD"), "video=HD");
        assert_eq!(quote("video=HD Webcam"), "\"video=HD Webcam\"");
        assert_eq!(quote(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote(r"C:\Program Files\"), r#""C:\Program Files\\""#);
        assert_eq!(quote(""), "\"\"");
    }

    #[test]
    #[cfg(not(windows))]
    fn only_on_windows_services() {
        assert_eq!(wrap(Path::new("ffmpeg"), &["-i".into()]), None);
    }
}
