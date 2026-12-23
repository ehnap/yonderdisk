//! 彼盘窗口用到的本机能力：WebView2、提权、剪贴板，以及查询路由器公网地址。

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, HANDLE, HWND, WAIT_OBJECT_0,
};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::Security::WinTrust::{
    WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE,
    WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, WaitForSingleObject, PROCESS_CREATION_FLAGS,
    PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONQUESTION, MB_ICONWARNING, MB_YESNO, MESSAGEBOX_RESULT,
    MESSAGEBOX_STYLE, SW_SHOWNORMAL,
};

const WEBVIEW_CLIENT: &str =
    "SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const WEBVIEW_CLIENT_WOW: &str =
    "SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const WEBVIEW_PAGE: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";
const WEBVIEW_BOOTSTRAP_HOST: &str = "go.microsoft.com";
const WEBVIEW_BOOTSTRAP_PATH: &str = "/fwlink/p/?LinkId=2124703";
const WEBVIEW_BOOTSTRAP_MIN: usize = 200 * 1024;
const WEBVIEW_BOOTSTRAP_MAX: usize = 8 * 1024 * 1024;
const WINFSP_PAGE: &str = "https://winfsp.dev/rel/";

pub fn webview_present() -> bool {
    registry_has_webview() || webview_files_present()
}

pub fn install_webview() -> bool {
    if webview_present() {
        return true;
    }
    let answer = message_box(
        "这台电脑还没有 WebView2 运行库，窗口开不了。\n\n现在从微软下载并安装吗？装好后会继续打开彼盘。",
        MB_YESNO | MB_ICONQUESTION,
    );
    if answer != IDYES {
        return false;
    }
    match download_and_install_webview() {
        Ok(()) if webview_present() => true,
        Ok(()) => {
            offer_webview_page("安装程序已经结束，但这台电脑上还是没有检测到 WebView2。");
            webview_present()
        }
        Err(err) => {
            offer_webview_page(&err);
            webview_present()
        }
    }
}

pub fn open_url(url: &str) -> Result<(), String> {
    if url != WINFSP_PAGE && url != WEBVIEW_PAGE {
        return Err("这个链接不在彼盘会打开的范围内。".into());
    }
    let wide = wide(url);
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (code.0 as isize) <= 32 {
        return Err("没有打开链接。".into());
    }
    Ok(())
}

pub fn elevate_self() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|err| format!("找不到程序：{err}"))?;
    let wide = wide_path(&exe);
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(wide.as_ptr()),
            w!(""),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (code.0 as isize) <= 32 {
        return Err("没有获得管理员权限。".into());
    }
    Ok(())
}

pub fn copy_text(text: &str) -> Result<(), String> {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    let mem =
        unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }.map_err(|err| format!("复制失败：{err}"))?;
    let ptr = unsafe { GlobalLock(mem) };
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(mem));
        }
        return Err("复制失败。".into());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast(), wide.len());
        let _ = GlobalUnlock(mem);
    }
    let opened = unsafe { OpenClipboard(None) };
    if opened.is_err() {
        unsafe {
            let _ = GlobalFree(Some(mem));
        }
        return Err("剪贴板正被占用。".into());
    }
    let placed = unsafe {
        let _ = EmptyClipboard();
        SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(mem.0)))
    };
    unsafe {
        let _ = CloseClipboard();
    }
    if placed.is_err() {
        return Err("复制失败。".into());
    }
    Ok(())
}

pub fn generate_token() -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    };

    let mut bytes = [0u8; 32];
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_err() {
        return Err("没有生成密钥。".into());
    }
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(43);
    let mut index = 0;
    while index + 3 <= bytes.len() {
        let n = ((bytes[index] as u32) << 16)
            | ((bytes[index + 1] as u32) << 8)
            | bytes[index + 2] as u32;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        index += 3;
    }
    if index < bytes.len() {
        let mut n = (bytes[index] as u32) << 16;
        if index + 1 < bytes.len() {
            n |= (bytes[index + 1] as u32) << 8;
        }
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if index + 1 < bytes.len() {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
    }
    Ok(out)
}

pub fn local_clock() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;

    let time = unsafe { GetLocalTime() };
    format!("{:02}:{:02}:{:02}", time.wHour, time.wMinute, time.wSecond)
}

pub fn lookup_router_ip() -> Option<String> {
    let body = winhttp_get("api.ipify.org", "/")?;
    let text = body.trim();
    let ip: std::net::IpAddr = text.parse().ok()?;
    match crate::addr::classify(ip) {
        Some(crate::addr::Class::Public) => Some(text.to_string()),
        _ => None,
    }
}

fn winhttp_get(host: &str, path: &str) -> Option<String> {
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    };

    let host = wide(host);
    let path = wide(path);
    unsafe {
        let session = WinHttpOpen(
            w!("YonderDisk"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return None;
        }
        let connect = WinHttpConnect(session, PCWSTR(host.as_ptr()), 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return None;
        }
        let request = WinHttpOpenRequest(
            connect,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return None;
        }
        let _ = WinHttpSetTimeouts(request, 4000, 4000, 4000, 4000);
        let sent = WinHttpSendRequest(request, None, None, 0, 0, 0);
        let received =
            sent.is_ok() && WinHttpReceiveResponse(request, std::ptr::null_mut()).is_ok();
        let mut body = Vec::new();
        if received {
            let mut chunk = [0u8; 256];
            loop {
                let mut read = 0u32;
                if WinHttpReadData(
                    request,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut read,
                )
                .is_err()
                {
                    break;
                }
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..read as usize]);
                if body.len() > 128 {
                    break;
                }
            }
        }
        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);
        if body.is_empty() {
            None
        } else {
            Some(String::from_utf8_lossy(&body).trim().to_string())
        }
    }
}

fn download_and_install_webview() -> Result<(), String> {
    let dest = std::env::temp_dir().join("YonderDisk-MicrosoftEdgeWebview2Setup.exe");
    let _ = std::fs::remove_file(&dest);
    download_bootstrapper(&dest)?;
    let _ = std::fs::remove_file(format!("{}:Zone.Identifier", dest.display()));
    if !bootstrapper_looks_ok(&dest) {
        let _ = std::fs::remove_file(&dest);
        return Err("下载到的文件不完整，没有运行安装程序。".into());
    }
    if !file_trusted(&dest) {
        let _ = std::fs::remove_file(&dest);
        return Err("下载到的文件没有通过微软签名校验，没有运行安装程序。".into());
    }
    let started = run_bootstrapper(&dest);
    wait_for_webview();
    let _ = std::fs::remove_file(&dest);
    if webview_present() {
        return Ok(());
    }
    let code = started?;
    if code == 3010 {
        return Err("WebView2 已安装，但需要重新启动电脑后再打开彼盘。".into());
    }
    Err(format!("WebView2 没有装好（安装程序退出码 {code}）。"))
}

fn download_bootstrapper(dest: &Path) -> Result<(), String> {
    let host = wide(WEBVIEW_BOOTSTRAP_HOST);
    let path = wide(WEBVIEW_BOOTSTRAP_PATH);
    unsafe {
        let session = WinHttpOpen(
            w!("YonderDisk"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("没有连上微软的下载服务器。请检查网络后再打开彼盘。".into());
        }
        let connect = WinHttpConnect(
            session,
            PCWSTR(host.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        );
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("没有连上微软的下载服务器。请检查网络后再打开彼盘。".into());
        }
        let request = WinHttpOpenRequest(
            connect,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("没有连上微软的下载服务器。请检查网络后再打开彼盘。".into());
        }
        let _ = WinHttpSetTimeouts(request, 10000, 15000, 15000, 60000);
        let sent = WinHttpSendRequest(request, None, None, 0, 0, 0);
        let received =
            sent.is_ok() && WinHttpReceiveResponse(request, std::ptr::null_mut()).is_ok();
        let status = if received {
            http_status(request)
        } else {
            None
        };
        let result = if status == Some(200) {
            write_response(request, dest)
        } else {
            Err("没有下载到 WebView2 安装程序。请检查网络后再打开彼盘。".into())
        };
        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);
        result
    }
}

fn http_status(request: *mut core::ffi::c_void) -> Option<u32> {
    let mut status = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut index = 0u32;
    let queried = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            &mut index,
        )
    };
    queried.ok().map(|_| status)
}

fn write_response(request: *mut core::ffi::c_void, dest: &Path) -> Result<(), String> {
    let mut file = File::create(dest).map_err(|_| "没有把安装程序写到临时目录。".to_string())?;
    let mut total = 0usize;
    let mut chunk = [0u8; 8192];
    loop {
        let mut read = 0u32;
        let ok = unsafe {
            WinHttpReadData(
                request,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        };
        if ok.is_err() {
            let _ = std::fs::remove_file(dest);
            return Err("下载 WebView2 安装程序时中断了。请检查网络后再打开彼盘。".into());
        }
        if read == 0 {
            break;
        }
        total += read as usize;
        if total > WEBVIEW_BOOTSTRAP_MAX {
            let _ = std::fs::remove_file(dest);
            return Err("下载到的文件不完整，没有运行安装程序。".into());
        }
        file.write_all(&chunk[..read as usize])
            .map_err(|_| "没有把安装程序写到临时目录。".to_string())?;
    }
    file.flush()
        .map_err(|_| "没有把安装程序写到临时目录。".to_string())?;
    if total < WEBVIEW_BOOTSTRAP_MIN {
        let _ = std::fs::remove_file(dest);
        return Err("下载到的文件不完整，没有运行安装程序。".into());
    }
    Ok(())
}

fn bootstrapper_looks_ok(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    bytes.len() >= WEBVIEW_BOOTSTRAP_MIN
        && bytes.len() <= WEBVIEW_BOOTSTRAP_MAX
        && bytes.starts_with(b"MZ")
}

fn file_trusted(path: &Path) -> bool {
    let wide = wide_path(path);
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        hFile: HANDLE::default(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_NONE | WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let status = unsafe {
        WinVerifyTrust(
            HWND::default(),
            &mut action as *mut _,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        let _ = WinVerifyTrust(
            HWND::default(),
            &mut action as *mut _,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
    }
    status == 0
}

fn run_bootstrapper(path: &Path) -> Result<u32, String> {
    let exe = wide_path(path);
    let mut command = wide(&format!("\"{}\" /install", path.display()));
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    let started = unsafe {
        CreateProcessW(
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(0),
            None,
            PCWSTR::null(),
            &startup as *const STARTUPINFOW,
            &mut info as *mut PROCESS_INFORMATION,
        )
    };
    if started.is_err() {
        return Err("没有启动 WebView2 安装程序。".into());
    }
    let waited = unsafe { WaitForSingleObject(info.hProcess, 15 * 60 * 1000) };
    let mut code = 1u32;
    if waited == WAIT_OBJECT_0 {
        let _ = unsafe { GetExitCodeProcess(info.hProcess, &mut code) };
    }
    unsafe {
        let _ = CloseHandle(info.hThread);
        let _ = CloseHandle(info.hProcess);
    }
    if waited != WAIT_OBJECT_0 {
        return Err("安装还没有结束。".into());
    }
    Ok(code)
}

fn wait_for_webview() {
    for _ in 0..120 {
        if webview_present() {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn offer_webview_page(reason: &str) {
    let text = format!("{reason}\n\n要打开微软的下载页吗？");
    if message_box(&text, MB_YESNO | MB_ICONWARNING) == IDYES {
        let _ = open_url(WEBVIEW_PAGE);
    }
}

fn message_box(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let wide = wide(text);
    unsafe { MessageBoxW(None, PCWSTR(wide.as_ptr()), w!("彼盘"), style) }
}

fn registry_has_webview() -> bool {
    let keys = [WEBVIEW_CLIENT, WEBVIEW_CLIENT_WOW];
    keys.iter()
        .any(|key| version_present(HKEY_LOCAL_MACHINE, key))
        || keys
            .iter()
            .any(|key| version_present(HKEY_CURRENT_USER, key))
}

fn version_present(root: HKEY, subkey: &str) -> bool {
    match reg_sz(root, subkey, "pv") {
        Some(version) if !version.is_empty() && version != "0.0.0.0" => true,
        _ => false,
    }
}

fn webview_files_present() -> bool {
    let mut roots = vec![
        PathBuf::from(r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application"),
        PathBuf::from(r"C:\Program Files\Microsoft\EdgeWebView\Application"),
    ];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join(r"Microsoft\EdgeWebView\Application"));
    }
    roots.iter().any(|root| {
        std::fs::read_dir(root).ok().is_some_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.path().join("msedgewebview2.exe").is_file())
        })
    })
}

fn reg_sz(root: HKEY, subkey: &str, value: &str) -> Option<String> {
    let subkey = wide(subkey);
    let value = wide(value);
    let mut buf = vec![0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let chars = (size as usize) / 2;
    let end = buf[..chars.min(buf.len())]
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(chars.min(buf.len()));
    Some(String::from_utf16_lossy(&buf[..end]).trim().to_string())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
