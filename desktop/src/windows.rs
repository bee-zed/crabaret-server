//! What a person sees on Windows: an icon near the clock, with a menu.
use crate::{
    server::{elsewhere, Server},
    Places, Running, NAME,
};
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    sync::{Arc, Mutex, OnceLock},
};
use windows_sys::{
    w,
    Win32::{
        Foundation::*,
        Security::Cryptography::*,
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{OpenProcess, TerminateProcess, CREATE_NO_WINDOW, PROCESS_TERMINATE},
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

const CLASS: *const u16 = w!("CrabaretServerIcon");
const ICON: u32 = WM_APP + 1;
const READY: u32 = WM_APP + 2;
const ENDED: u32 = WM_APP + 3;
const SHOW: u32 = WM_APP + 4;
const OPEN: usize = 1;
const LOG: usize = 2;
const STOP: usize = 3;

struct State {
    server: Arc<Server>,
    address: Mutex<Option<String>>,
    port: Mutex<u16>,
    log: PathBuf,
    quiet: bool,
    result: Mutex<Option<Result<(), String>>>,
    taskbar: u32,
}
static STATE: OnceLock<State> = OnceLock::new();

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref()
        .encode_wide()
        .filter(|c| *c != 0)
        .chain([0])
        .collect()
}
fn put(to: &mut [u16], s: &str) {
    let w = wide(s);
    let n = (w.len() - 1).min(to.len() - 1);
    to[..n].copy_from_slice(&w[..n]);
    to[n] = 0;
}

pub fn data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(NAME))
}
pub fn make_folder(p: &Path) -> std::io::Result<()> {
    fs::create_dir_all(p)
}
pub fn write_private(p: &Path, b: &[u8]) -> std::io::Result<()> {
    fs::File::create(p)?.write_all(b)
}
pub fn service() -> Option<String> {
    None
}
/// No black window for the media server
pub fn hide(c: &mut Command) {
    c.creation_flags(CREATE_NO_WINDOW);
}
pub fn kill(process: u32) {
    // SAFETY: The handle is only used if the system gave one, and it is closed once, here.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, process);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

/// What the media server encrypts saved keys with. Windows itself locks it, so that only this
/// person on this computer can read it. A copy of the folder on another computer gets a new one,
/// and the key for posters has to be entered again there.
pub fn secret(data: &Path, random: fn() -> [u8; 32]) -> Option<[u8; 32]> {
    let f = data.join("secret");
    if let Some(s) = fs::read(&f)
        .ok()
        .and_then(|b| protect(&b, false))
        .and_then(|b| b.try_into().ok())
    {
        return Some(s);
    }
    let s = random();
    write_private(&f, &protect(&s, true)?).ok()?;
    Some(s)
}
fn protect(b: &[u8], lock: bool) -> Option<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB {
        cbData: b.len() as u32,
        pbData: b.as_ptr() as *mut u8,
    };
    let mut to = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: `from` points at `b`, which lives during the call and is only read. When a call
    // succeeds, `to` points at `cbData` bytes that Windows allocated: they are copied first and
    // then freed once with `LocalFree`.
    unsafe {
        let ok = if lock {
            CryptProtectData(
                &from,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut to,
            )
        } else {
            CryptUnprotectData(
                &from,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut to,
            )
        };
        if ok == 0 {
            return None;
        }
        let v = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(to.pbData as _);
        Some(v)
    }
}
fn shell(what: impl AsRef<OsStr>) {
    let w = wide(what);
    // SAFETY: Both texts end in a zero and live until the call returns. The other arguments may be
    // null.
    unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            w.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}
pub fn open(address: &str) {
    shell(address)
}
pub fn tell(text: &str) {
    let (t, n) = (wide(text), wide(NAME));
    // SAFETY: Both texts end in a zero and live until the call returns. No parent window is needed.
    unsafe {
        MessageBoxW(
            null_mut(),
            t.as_ptr(),
            n.as_ptr(),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}
/// The window of the first start. Its title is the folder with the settings, so that two copies are
/// told apart.
fn window(data: &Path) -> Option<HWND> {
    let t = wide(data);
    // SAFETY: `CLASS` and `t` are wide texts that end in a zero and live until the call returns.
    let h = unsafe { FindWindowW(CLASS, t.as_ptr()) };
    (!h.is_null()).then_some(h)
}
pub fn ask_to_stop(data: &Path, _: Option<&Running>) {
    if let Some(h) = window(data) {
        // SAFETY: Only numbers are sent. If the window has closed in the meantime, the call just
        // fails.
        unsafe {
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
    }
}
pub fn show(data: &Path) {
    if let Some(h) = window(data) {
        // SAFETY: Only numbers are sent. If the window has closed in the meantime, the call just
        // fails.
        unsafe {
            PostMessageW(h, SHOW, 0, 0);
        }
    }
}
pub fn add_user(_: &str) -> Result<(), String> {
    Err("On Windows, use program\\media-server.exe --data <folder> --add-user <username>".into())
}

fn icon(h: HWND, what: u32, says: Option<&str>) {
    let Some(s) = STATE.get() else { return };
    // SAFETY: A struct of numbers, handles and arrays, for which all zeros is a valid value.
    let mut n: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    n.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = h;
    n.uID = 1;
    n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = ICON;
    // SAFETY: The program's own module handle, and the number of an icon inside it. If there is no
    // such icon the call returns null, which is allowed.
    n.hIcon = unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            1 as _,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
    };
    put(
        &mut n.szTip,
        &if s.address.lock().unwrap().is_some() {
            format!("{NAME}: {}", elsewhere(*s.port.lock().unwrap()))
        } else {
            format!("{NAME} is starting")
        },
    );
    if let Some(t) = says {
        n.uFlags |= NIF_INFO;
        n.dwInfoFlags = NIIF_USER;
        put(&mut n.szInfoTitle, "Crabaret Server is running");
        put(&mut n.szInfo, t);
    }
    // SAFETY: `n` is filled in above, with its size in `cbSize`, and lives until the call returns.
    unsafe {
        Shell_NotifyIconW(what, &n);
    }
}
fn how() -> String {
    let p = *STATE.get().unwrap().port.lock().unwrap();
    format!(
        "Click its icon near the clock to open it, right-click the icon to stop it. Other \
        devices at home open {}",
        elsewhere(p)
    )
}
fn menu(h: HWND) {
    // SAFETY: The menu is made, shown and destroyed here. Its texts are constants, and `p` is ours
    // to write to.
    unsafe {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, OPEN, w!("Open in browser"));
        AppendMenuW(m, MF_STRING, LOG, w!("Show the log"));
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, STOP, w!("Stop the server"));
        SetMenuDefaultItem(m, OPEN as u32, 0);
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        // Without this the menu stays when somebody clicks elsewhere
        SetForegroundWindow(h);
        TrackPopupMenu(m, TPM_RIGHTBUTTON, p.x, p.y, 0, h, null());
        PostMessageW(h, WM_NULL, 0, 0);
        DestroyMenu(m);
    }
}
// SAFETY: Windows calls this function, with the window it belongs to, on the thread that made that
// window. Inside it, only that handle and numbers go back to Windows.
unsafe extern "system" fn hear(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(s) = STATE.get() else {
        return DefWindowProcW(h, m, w, l);
    };
    let open_it = || {
        if let Some(a) = s.address.lock().unwrap().as_ref() {
            open(a)
        }
    };
    match m {
        ICON => match l as u32 {
            WM_LBUTTONUP => open_it(),
            WM_RBUTTONUP | WM_CONTEXTMENU => menu(h),
            _ => {}
        },
        WM_COMMAND => match w & 0xFFFF {
            OPEN => open_it(),
            LOG => shell(&s.log),
            STOP => s.server.stop(),
            _ => {}
        },
        SHOW => icon(h, NIM_MODIFY, Some(&how())),
        READY => {
            let first = w == 1 && !s.quiet;
            icon(h, NIM_MODIFY, first.then(how).as_deref());
            if first {
                open_it()
            }
        }
        WM_CLOSE => s.server.stop(),
        WM_QUERYENDSESSION => return 1,
        // Windows waits a few seconds for what is still being written
        WM_ENDSESSION if w != 0 => {
            s.server.stop();
            for _ in 0..40 {
                if s.result.lock().unwrap().is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100))
            }
        }
        ENDED => {
            DestroyWindow(h);
        }
        WM_DESTROY => {
            icon(h, NIM_DELETE, None);
            PostQuitMessage(0)
        }
        // Explorer was started again and has lost its icons
        m if m == s.taskbar && m != 0 => icon(h, NIM_ADD, None),
        _ => return DefWindowProcW(h, m, w, l),
    }
    0
}
pub fn run(p: &Places, quiet: bool) -> Result<(), String> {
    let server = Arc::new(Server::new());
    // SAFETY: The text is a constant that ends in a zero.
    let taskbar = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let _ = STATE.set(State {
        server: server.clone(),
        address: Mutex::new(None),
        port: Mutex::new(0),
        log: p.data.join("server.log"),
        quiet,
        result: Mutex::new(None),
        taskbar,
    });
    let s = STATE.get().unwrap();
    let title = wide(&p.data);
    // SAFETY: `c` is zero except for the fields set here, which is valid for this struct. `hear`
    // has the signature Windows expects. `CLASS` and `title` end in a zero and live long enough.
    let h = unsafe {
        let own = GetModuleHandleW(null());
        let c = WNDCLASSW {
            lpfnWndProc: Some(hear),
            hInstance: own,
            lpszClassName: CLASS,
            ..std::mem::zeroed()
        };
        RegisterClassW(&c);
        CreateWindowExW(
            0,
            CLASS,
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            own,
            null(),
        )
    };
    if h.is_null() {
        return Err(format!(
            "{NAME} cannot show its icon: {}",
            std::io::Error::last_os_error()
        ));
    }
    icon(h, NIM_ADD, None);
    let to = h as usize;
    std::thread::scope(|t| {
        t.spawn(move || {
            let first = std::cell::Cell::new(1);
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                server.run(p, false, &|r| {
                    *s.address.lock().unwrap() = Some(r.address());
                    *s.port.lock().unwrap() = r.port;
                    // SAFETY: Only numbers are sent, and sending a message to a window of another
                    // thread is allowed.
                    unsafe {
                        PostMessageW(to as HWND, READY, first.replace(0), 0);
                    }
                })
            }))
            .unwrap_or_else(|_| Err("Crabaret Server stopped because of a mistake in it.".into()));
            *s.result.lock().unwrap() = Some(r);
            // SAFETY: Only numbers are sent, and sending a message to a window of another thread is
            // allowed.
            unsafe {
                PostMessageW(to as HWND, ENDED, 0, 0);
            }
        });
        // SAFETY: `m` starts as zeros, which is valid for this struct, and is written by
        // `GetMessageW` before it is read. This is the thread that made the window.
        unsafe {
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    });
    let r = s.result.lock().unwrap().take();
    r.unwrap_or(Ok(()))
}
