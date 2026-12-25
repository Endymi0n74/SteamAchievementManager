//! HTTPS downloads through WinHTTP, the Windows HTTP stack.
//!
//! The C# build used `WebClient` with `WebRequest.DefaultWebProxy` and
//! `CredentialCache.DefaultNetworkCredentials`. WinHTTP gives the same behavior
//! on Windows:
//!
//! - With no proxy environment variable set, the Windows proxy settings of the
//!   current user apply (fixed proxy, PAC script, WPAD auto-detection).
//! - A proxy that asks for authentication (HTTP 407) is answered with the
//!   logged-on Windows user's network credentials, through Negotiate (Kerberos
//!   or NTLM) or NTLM. No password is stored or typed by the tool. These
//!   credentials only go to a proxy challenge: a server (HTTP 401) never
//!   receives them, like `WebClient` with proxy-only credentials.
//! - `HTTPS_PROXY`, `HTTP_PROXY` or `ALL_PROXY` override the Windows settings.
//!   A proxy URL may carry credentials (`http://user:password@host:port`,
//!   percent-encoded); they are used only for Basic authentication.
//! - TLS runs through schannel with the Windows certificate store. Redirects
//!   are followed, but never from https to http, so a redirect cannot downgrade
//!   an update download to plain HTTP.
//!
//! Limits: a proxy that only offers Basic authentication and expects the
//! Windows account without an explicit password cannot work (neither could
//! .NET's default network credentials), and SOCKS proxies are not supported.
//! When a proxy offers both Negotiate/NTLM and Basic, the Windows credentials
//! are tried first and the credentials of the proxy URL are not used as a
//! fallback. `NO_PROXY` is not honoured for an environment proxy; WinHTTP's own
//! bypass list applies to the Windows proxy settings.

use std::ffi::c_void;
use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryAuthSchemes,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetCredentials, WinHttpSetOption, WinHttpSetTimeouts,
    ERROR_WINHTTP_CANNOT_CONNECT, ERROR_WINHTTP_CONNECTION_ERROR, ERROR_WINHTTP_INVALID_URL,
    ERROR_WINHTTP_LOGIN_FAILURE, ERROR_WINHTTP_NAME_NOT_RESOLVED, ERROR_WINHTTP_SECURE_FAILURE,
    ERROR_WINHTTP_SECURE_FAILURE_PROXY, ERROR_WINHTTP_TIMEOUT, ERROR_WINHTTP_UNRECOGNIZED_SCHEME,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTH_SCHEME_BASIC,
    WINHTTP_AUTH_SCHEME_NEGOTIATE, WINHTTP_AUTH_SCHEME_NTLM, WINHTTP_AUTH_TARGET_PROXY,
    WINHTTP_AUTOLOGON_SECURITY_LEVEL_LOW, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_AUTOLOGON_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WINHTTP_QUERY_STATUS_TEXT,
};

/// User-Agent sent when the caller does not provide one (GitHub refuses requests without one).
const DEFAULT_AGENT: &str = concat!("SteamAchievementManager/", env!("CARGO_PKG_VERSION"));

const CONNECT_TIMEOUT_MS: i32 = 15_000;
const SEND_TIMEOUT_MS: i32 = 30_000;
const RECEIVE_TIMEOUT_MS: i32 = 30_000;
const READ_CHUNK: usize = 32 * 1024;

/// Maximum send/receive rounds for authentication: a proxy may ask once more
/// after a server challenge or a redirect, and a bad password must stop.
const AUTH_ATTEMPT_LIMIT: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProxyConfig {
    /// Proxy address as WinHTTP expects it: `host` or `host:port`.
    address: String,
    username: Option<String>,
    password: Option<String>,
}

enum ProxyChoice {
    /// Windows automatic proxy resolution: fixed proxy, PAC script and WPAD.
    System,
    /// Explicit proxy, usually from an environment variable.
    Named(ProxyConfig),
    /// No proxy at all: lets the tests ignore the machine's proxy settings.
    #[cfg_attr(not(test), allow(dead_code))]
    Direct,
}

#[derive(Debug, PartialEq, Eq)]
struct Url {
    secure: bool,
    host: String,
    port: u16,
    path: String,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// WinHTTP error codes live in winhttp.dll's message table, not the system
/// one, so `io::Error` often reduces them to "unknown error". The common ones
/// are spelled out here because they end up in dialogs.
fn describe_winhttp_error(code: u32) -> Option<&'static str> {
    match code {
        ERROR_WINHTTP_TIMEOUT => Some("the request timed out"),
        ERROR_WINHTTP_INVALID_URL => Some("the URL is invalid"),
        ERROR_WINHTTP_UNRECOGNIZED_SCHEME => Some("the URL scheme is not supported"),
        ERROR_WINHTTP_NAME_NOT_RESOLVED => Some("the server name could not be resolved"),
        ERROR_WINHTTP_LOGIN_FAILURE => Some("authentication failed"),
        ERROR_WINHTTP_CANNOT_CONNECT => Some("could not connect to the server"),
        ERROR_WINHTTP_CONNECTION_ERROR => Some("the connection was aborted"),
        ERROR_WINHTTP_SECURE_FAILURE => Some("the TLS handshake or certificate check failed"),
        ERROR_WINHTTP_SECURE_FAILURE_PROXY => Some("the TLS handshake with the proxy failed"),
        _ => None,
    }
}

fn last_error_message(context: &str) -> String {
    let code = unsafe { GetLastError() };
    match describe_winhttp_error(code) {
        Some(text) => format!("{context}: {text} (WinHTTP error {code})"),
        None => format!(
            "{context}: {} (WinHTTP error {code})",
            io::Error::from_raw_os_error(code as i32)
        ),
    }
}

/// Owns a WinHTTP handle and closes it on drop.
struct Handle(*mut c_void);

impl Handle {
    fn new(pointer: *mut c_void) -> Option<Self> {
        (!pointer.is_null()).then_some(Self(pointer))
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

// ---------------------------------------------------------------------------
// URL and proxy parsing
// ---------------------------------------------------------------------------

fn default_port(secure: bool) -> u16 {
    if secure {
        443
    } else {
        80
    }
}

fn parse_url(url: &str) -> Result<Url, String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("Unsupported URL: {url}"))?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return Err(format!("Unsupported URL scheme: {scheme}")),
    };

    let (authority, mut path) = match rest.find('/') {
        Some(index) => (&rest[..index], rest[index..].to_string()),
        None => (rest, "/".to_string()),
    };
    if let Some(fragment) = path.find('#') {
        path.truncate(fragment);
    }

    // User info in the target URL is not used (no request needs it).
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        // IPv6 literal: [::1] or [::1]:8443.
        let end = stripped
            .find(']')
            .ok_or_else(|| format!("Invalid URL: {url}"))?;
        let port = match stripped[end + 1..].strip_prefix(':') {
            Some(port) => parse_port(port, url)?,
            None => default_port(secure),
        };
        (stripped[..end].to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), parse_port(port, url)?),
            None => (authority.to_string(), default_port(secure)),
        }
    };

    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err(format!("Invalid URL: {url}"));
    }
    Ok(Url {
        secure,
        host,
        port,
        path,
    })
}

fn parse_port(text: &str, url: &str) -> Result<u16, String> {
    text.parse::<u16>()
        .map_err(|_| format!("Invalid port in URL: {url}"))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                decoded.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Parses an `HTTPS_PROXY`-style value: `host:port`, `http://host:port` or
/// `http://user:password@host:port`. SOCKS and other schemes are refused.
fn parse_proxy(value: &str) -> Option<ProxyConfig> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (scheme, rest) = match trimmed.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("http".to_string(), trimmed),
    };
    if scheme != "http" && scheme != "https" {
        return None;
    }

    let authority = rest.split('/').next().unwrap_or(rest);
    let (userinfo, address) = match authority.rsplit_once('@') {
        Some((userinfo, address)) => (Some(userinfo), address),
        None => (None, authority),
    };
    if address.is_empty() {
        return None;
    }

    let (username, password) = match userinfo {
        Some(info) => {
            let (user, pass) = info.split_once(':').unwrap_or((info, ""));
            (Some(percent_decode(user)), Some(percent_decode(pass)))
        }
        None => (None, None),
    };

    Some(ProxyConfig {
        address: address.to_string(),
        username,
        password,
    })
}

fn proxy_from_env() -> Option<ProxyConfig> {
    for name in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        if let Ok(value) = std::env::var(name) {
            if let Some(proxy) = parse_proxy(&value) {
                return Some(proxy);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Request headers
// ---------------------------------------------------------------------------

fn build_headers(headers: &[(&str, &str)]) -> Result<Vec<u16>, String> {
    let mut block = String::new();
    let mut has_agent = false;

    for (name, value) in headers {
        if name.is_empty() || name.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
            return Err("Invalid HTTP header.".to_string());
        }
        if name.eq_ignore_ascii_case("user-agent") {
            has_agent = true;
        }
        block.push_str(name);
        block.push_str(": ");
        block.push_str(value);
        block.push_str("\r\n");
    }

    if !has_agent {
        block.push_str("User-Agent: ");
        block.push_str(DEFAULT_AGENT);
        block.push_str("\r\n");
    }

    Ok(wide(&block))
}

// ---------------------------------------------------------------------------
// Session, authentication, response
// ---------------------------------------------------------------------------

fn open_session(proxy: &ProxyChoice) -> Result<Handle, String> {
    let session = match proxy {
        ProxyChoice::System => {
            // Automatic proxy: system and per-user settings, PAC and WPAD.
            let handle = unsafe {
                WinHttpOpen(
                    ptr::null(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            };
            if let Some(handle) = Handle::new(handle) {
                handle
            } else {
                // Windows before 8.1 has no automatic proxy resolution.
                let handle = unsafe {
                    WinHttpOpen(
                        ptr::null(),
                        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                        ptr::null(),
                        ptr::null(),
                        0,
                    )
                };
                Handle::new(handle).ok_or_else(|| last_error_message("WinHttpOpen"))?
            }
        }
        ProxyChoice::Direct => Handle::new(unsafe {
            WinHttpOpen(
                ptr::null(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        })
        .ok_or_else(|| last_error_message("WinHttpOpen"))?,
        ProxyChoice::Named(config) => {
            let address = wide(&config.address);
            Handle::new(unsafe {
                WinHttpOpen(
                    ptr::null(),
                    WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                    address.as_ptr(),
                    ptr::null(),
                    0,
                )
            })
            .ok_or_else(|| last_error_message("WinHttpOpen"))?
        }
    };

    unsafe {
        WinHttpSetTimeouts(
            session.raw(),
            CONNECT_TIMEOUT_MS,
            CONNECT_TIMEOUT_MS,
            SEND_TIMEOUT_MS,
            RECEIVE_TIMEOUT_MS,
        );
    }

    // Follow redirects (GitHub release assets redirect to another host), but
    // never from https to http: a redirect must not downgrade an update.
    let redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
    unsafe {
        WinHttpSetOption(
            session.raw(),
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }

    Ok(session)
}

/// Chooses an authentication scheme for a 401/407 challenge.
///
/// Negotiate and NTLM come first: they work with the logged-on Windows user's
/// network credentials, like .NET's default network credentials. Basic is only
/// possible when the proxy URL carried an explicit user name and password, and
/// only for a proxy challenge (never send them to a server).
fn choose_auth_scheme(supported: u32, auth_target: u32, proxy: &ProxyChoice) -> Option<u32> {
    // Windows credentials are for the proxy only, like WebClient proxy credentials.
    if auth_target != WINHTTP_AUTH_TARGET_PROXY {
        return None;
    }
    if supported & WINHTTP_AUTH_SCHEME_NEGOTIATE != 0 {
        return Some(WINHTTP_AUTH_SCHEME_NEGOTIATE);
    }
    if supported & WINHTTP_AUTH_SCHEME_NTLM != 0 {
        return Some(WINHTTP_AUTH_SCHEME_NTLM);
    }
    if supported & WINHTTP_AUTH_SCHEME_BASIC != 0
        && matches!(proxy, ProxyChoice::Named(config) if config.username.is_some())
    {
        return Some(WINHTTP_AUTH_SCHEME_BASIC);
    }
    None
}

/// User name and password carried by the proxy URL, as UTF-16.
fn basic_credentials(proxy: &ProxyChoice) -> Option<(Vec<u16>, Vec<u16>)> {
    let ProxyChoice::Named(config) = proxy else {
        return None;
    };
    let user = config.username.as_ref()?;
    Some((wide(user), wide(config.password.as_deref().unwrap_or(""))))
}

fn apply_credentials(
    request: &Handle,
    scheme: u32,
    auth_target: u32,
    proxy: &ProxyChoice,
) -> Result<(), String> {
    let (username, password) = if scheme == WINHTTP_AUTH_SCHEME_BASIC {
        let Some(credentials) = basic_credentials(proxy) else {
            return Err(
                "The proxy requires Basic authentication but no credentials were provided."
                    .to_string(),
            );
        };
        (Some(credentials.0), Some(credentials.1))
    } else {
        // Negotiate / NTLM: allow the default credentials on this request, then
        // pass NULL user and password so WinHTTP uses the logged-on Windows user.
        let policy: u32 = WINHTTP_AUTOLOGON_SECURITY_LEVEL_LOW;
        unsafe {
            WinHttpSetOption(
                request.raw(),
                WINHTTP_OPTION_AUTOLOGON_POLICY,
                (&policy as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
        (None, None)
    };

    let username_ptr = username
        .as_ref()
        .map(|text| text.as_ptr())
        .unwrap_or(ptr::null());
    let password_ptr = password
        .as_ref()
        .map(|text| text.as_ptr())
        .unwrap_or(ptr::null());
    let ok = unsafe {
        WinHttpSetCredentials(
            request.raw(),
            auth_target,
            scheme,
            username_ptr,
            password_ptr,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(last_error_message("WinHttpSetCredentials"));
    }
    Ok(())
}

fn query_status(request: &Handle) -> Result<u32, String> {
    let mut status: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(last_error_message("WinHttpQueryHeaders"));
    }
    Ok(status)
}

fn query_status_text(request: &Handle) -> String {
    let mut buffer = [0u16; 256];
    let mut size = (buffer.len() * std::mem::size_of::<u16>()) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_STATUS_TEXT,
            ptr::null(),
            buffer.as_mut_ptr().cast(),
            &mut size,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return String::new();
    }
    let chars = (size as usize / std::mem::size_of::<u16>()).min(buffer.len());
    let end = buffer[..chars]
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(chars);
    String::from_utf16_lossy(&buffer[..end]).trim().to_string()
}

fn status_error(request: &Handle, status: u32) -> String {
    let text = query_status_text(request);
    if text.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status} {text}")
    }
}

fn query_content_length(request: &Handle) -> Option<u64> {
    let mut length: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut length as *mut u32).cast(),
            &mut size,
            ptr::null_mut(),
        )
    };
    (ok != 0 && length > 0).then_some(length as u64)
}

fn read_body(
    request: &Handle,
    mut progress: Option<&mut dyn FnMut(u64, Option<u64>)>,
) -> Result<Vec<u8>, String> {
    let total = query_content_length(request);
    let mut data = Vec::new();
    let mut chunk = vec![0u8; READ_CHUNK];

    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.raw(), &mut available) } == 0 {
            return Err(last_error_message("WinHttpQueryDataAvailable"));
        }
        if available == 0 {
            break;
        }

        let to_read = (available as usize).min(chunk.len());
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request.raw(),
                chunk.as_mut_ptr().cast(),
                to_read as u32,
                &mut read,
            )
        } == 0
        {
            return Err(last_error_message("WinHttpReadData"));
        }
        if read == 0 {
            break;
        }

        data.extend_from_slice(&chunk[..read as usize]);
        if let Some(callback) = progress.as_mut() {
            (**callback)(data.len() as u64, total);
        }
    }

    Ok(data)
}

fn get_with_proxy(
    url: &str,
    headers: &[(&str, &str)],
    progress: Option<&mut dyn FnMut(u64, Option<u64>)>,
    proxy: &ProxyChoice,
) -> Result<Vec<u8>, String> {
    let target = parse_url(url)?;
    let header_block = build_headers(headers)?;
    let session = open_session(proxy)?;

    let host = wide(&target.host);
    let connect =
        Handle::new(unsafe { WinHttpConnect(session.raw(), host.as_ptr(), target.port, 0) })
            .ok_or_else(|| last_error_message("WinHttpConnect"))?;

    let verb = wide("GET");
    let path = wide(&target.path);
    let flags = if target.secure {
        WINHTTP_FLAG_SECURE
    } else {
        0
    };
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(
            connect.raw(),
            verb.as_ptr(),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    })
    .ok_or_else(|| last_error_message("WinHttpOpenRequest"))?;

    let mut auth_scheme: Option<u32> = None;
    let mut auth_target: u32 = 0;
    let mut attempts: u32 = 0;

    loop {
        // The proxy may ask again after a server challenge or a redirect, so
        // its credentials are set again before every send.
        if let Some(scheme) = auth_scheme {
            apply_credentials(&request, scheme, auth_target, proxy)?;
        }

        let sent = unsafe {
            WinHttpSendRequest(
                request.raw(),
                header_block.as_ptr(),
                u32::MAX,
                ptr::null(),
                0,
                0,
                0,
            )
        };
        if sent == 0 {
            return Err(last_error_message("WinHttpSendRequest"));
        }

        let received = unsafe { WinHttpReceiveResponse(request.raw(), ptr::null_mut()) };
        if received == 0 {
            return Err(last_error_message("WinHttpReceiveResponse"));
        }

        let status = query_status(&request)?;
        if (200..300).contains(&status) {
            break;
        }
        if status != 401 && status != 407 {
            return Err(status_error(&request, status));
        }

        attempts += 1;
        if attempts > AUTH_ATTEMPT_LIMIT {
            return Err(status_error(&request, status));
        }

        let mut supported: u32 = 0;
        let mut first: u32 = 0;
        let mut target: u32 = 0;
        let queried = unsafe {
            WinHttpQueryAuthSchemes(request.raw(), &mut supported, &mut first, &mut target)
        };
        if queried == 0 {
            return Err(status_error(&request, status));
        }

        let Some(scheme) = choose_auth_scheme(supported, target, proxy) else {
            return Err(status_error(&request, status));
        };
        auth_scheme = Some(scheme);
        auth_target = target;
    }

    read_body(&request, progress)
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// GET a URL into memory. `progress` receives (bytes received, total bytes when known).
pub fn get(
    url: &str,
    headers: &[(&str, &str)],
    progress: Option<&mut dyn FnMut(u64, Option<u64>)>,
) -> Result<Vec<u8>, String> {
    let proxy = proxy_from_env()
        .map(ProxyChoice::Named)
        .unwrap_or(ProxyChoice::System);
    get_with_proxy(url, headers, progress, &proxy)
}

pub fn get_string(url: &str, headers: &[(&str, &str)]) -> Result<String, String> {
    let bytes = get(url, headers, None)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    fn spawn_server(responses: Vec<String>) -> (u16, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                loop {
                    let Ok(read) = stream.read(&mut buffer) else {
                        break;
                    };
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                let _ = sender.send(String::from_utf8_lossy(&request).into_owned());
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        (port, receiver)
    }

    fn http_response(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn parses_urls() {
        let url = parse_url("https://api.github.com/repos/x/releases/latest").unwrap();
        assert_eq!(
            url,
            Url {
                secure: true,
                host: "api.github.com".to_string(),
                port: 443,
                path: "/repos/x/releases/latest".to_string(),
            }
        );

        let url = parse_url("http://127.0.0.1:8080/a/b?q=1").unwrap();
        assert_eq!(url.port, 8080);
        assert_eq!(url.path, "/a/b?q=1");
        assert!(!url.secure);

        let url = parse_url("https://example.com").unwrap();
        assert_eq!(url.path, "/");
        assert_eq!(url.port, 443);

        let url = parse_url("https://example.com/file#fragment").unwrap();
        assert_eq!(url.path, "/file");

        assert!(parse_url("ftp://example.com/file").is_err());
        assert!(parse_url("https:///nohost").is_err());
        assert!(parse_url("not a url").is_err());
        assert!(parse_url("https://example.com:99999/").is_err());
    }

    #[test]
    fn parses_proxy_values() {
        let proxy = parse_proxy("http://user:pa%40ss@proxy.local:8080").unwrap();
        assert_eq!(proxy.address, "proxy.local:8080");
        assert_eq!(proxy.username.as_deref(), Some("user"));
        assert_eq!(proxy.password.as_deref(), Some("pa@ss"));

        let proxy = parse_proxy("proxy.local:3128").unwrap();
        assert_eq!(proxy.address, "proxy.local:3128");
        assert!(proxy.username.is_none());

        let proxy = parse_proxy("http://proxy.local:3128/").unwrap();
        assert_eq!(proxy.address, "proxy.local:3128");

        assert!(parse_proxy("").is_none());
        assert!(parse_proxy("socks5://proxy.local:1080").is_none());
        assert!(parse_proxy("http://user@").is_none());
    }

    #[test]
    fn describes_common_winhttp_errors_in_plain_words() {
        assert_eq!(
            describe_winhttp_error(ERROR_WINHTTP_CANNOT_CONNECT),
            Some("could not connect to the server")
        );
        assert_eq!(
            describe_winhttp_error(ERROR_WINHTTP_NAME_NOT_RESOLVED),
            Some("the server name could not be resolved")
        );
        assert_eq!(
            describe_winhttp_error(ERROR_WINHTTP_TIMEOUT),
            Some("the request timed out")
        );
        assert_eq!(
            describe_winhttp_error(ERROR_WINHTTP_LOGIN_FAILURE),
            Some("authentication failed")
        );
        assert_eq!(describe_winhttp_error(0), None);
    }

    #[test]
    fn headers_always_carry_a_user_agent() {
        let text = |block: &[u16]| String::from_utf16_lossy(&block[..block.len() - 1]);
        let block = build_headers(&[]).unwrap();
        assert!(text(&block).starts_with("User-Agent: SteamAchievementManager/"));

        let block =
            build_headers(&[("Accept", "application/json"), ("User-Agent", "Updater")]).unwrap();
        let block = text(&block);
        assert!(block.contains("Accept: application/json\r\n"));
        assert!(block.contains("User-Agent: Updater\r\n"));
        assert!(!block.contains(DEFAULT_AGENT));

        assert!(build_headers(&[("Bad\r\nName", "x")]).is_err());
        assert!(build_headers(&[("X-Test", "a\r\nInjected: 1")]).is_err());
    }

    #[test]
    fn chooses_windows_credentials_when_the_proxy_offers_them() {
        let system = ProxyChoice::System;
        let all =
            WINHTTP_AUTH_SCHEME_NEGOTIATE | WINHTTP_AUTH_SCHEME_NTLM | WINHTTP_AUTH_SCHEME_BASIC;
        assert_eq!(
            choose_auth_scheme(all, WINHTTP_AUTH_TARGET_PROXY, &system),
            Some(WINHTTP_AUTH_SCHEME_NEGOTIATE)
        );
        let ntlm_basic = WINHTTP_AUTH_SCHEME_NTLM | WINHTTP_AUTH_SCHEME_BASIC;
        assert_eq!(
            choose_auth_scheme(ntlm_basic, WINHTTP_AUTH_TARGET_PROXY, &system),
            Some(WINHTTP_AUTH_SCHEME_NTLM)
        );
        // With nothing but Basic on offer, default credentials cannot answer.
        assert_eq!(
            choose_auth_scheme(
                WINHTTP_AUTH_SCHEME_BASIC,
                WINHTTP_AUTH_TARGET_PROXY,
                &system
            ),
            None
        );
    }

    #[test]
    fn basic_credentials_need_an_explicit_user_and_are_proxy_only() {
        let named = ProxyChoice::Named(ProxyConfig {
            address: "proxy.local:8080".to_string(),
            username: Some("user".to_string()),
            password: Some("secret".to_string()),
        });
        assert_eq!(
            choose_auth_scheme(WINHTTP_AUTH_SCHEME_BASIC, WINHTTP_AUTH_TARGET_PROXY, &named),
            Some(WINHTTP_AUTH_SCHEME_BASIC)
        );
        // Never send the proxy password to a server challenge.
        assert_eq!(
            choose_auth_scheme(WINHTTP_AUTH_SCHEME_BASIC, 0, &named),
            None
        );
        // Windows credentials are proxy-only too.
        let system = ProxyChoice::System;
        let windows_schemes = WINHTTP_AUTH_SCHEME_NEGOTIATE | WINHTTP_AUTH_SCHEME_NTLM;
        assert_eq!(choose_auth_scheme(windows_schemes, 0, &system), None);
        assert_eq!(
            choose_auth_scheme(windows_schemes, WINHTTP_AUTH_TARGET_PROXY, &system),
            Some(WINHTTP_AUTH_SCHEME_NEGOTIATE)
        );
        // Without credentials, Basic is refused too.
        let named_without_user = ProxyChoice::Named(ProxyConfig {
            address: "proxy.local:8080".to_string(),
            username: None,
            password: None,
        });
        assert_eq!(
            choose_auth_scheme(
                WINHTTP_AUTH_SCHEME_BASIC,
                WINHTTP_AUTH_TARGET_PROXY,
                &named_without_user
            ),
            None
        );
    }

    #[test]
    fn downloads_over_direct_http_with_progress() {
        let (port, requests) = spawn_server(vec![http_response("200 OK", "", "hello world")]);
        let url = format!("http://127.0.0.1:{port}/data?x=1");
        let mut seen: Vec<(u64, Option<u64>)> = Vec::new();
        let mut progress = |received: u64, total: Option<u64>| seen.push((received, total));
        let body = get_with_proxy(
            &url,
            &[("X-Test", "yes")],
            Some(&mut progress),
            &ProxyChoice::Direct,
        )
        .unwrap();
        assert_eq!(body, b"hello world");
        assert_eq!(seen.last(), Some(&(11, Some(11))));

        let request = requests.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            request.starts_with("GET /data?x=1 HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request.contains("X-Test: yes\r\n"), "{request}");
        assert!(
            request.contains("User-Agent: SteamAchievementManager/"),
            "{request}"
        );
    }

    #[test]
    fn reports_http_errors_with_status_text() {
        let (port, _requests) = spawn_server(vec![http_response("404 Not Found", "", "missing")]);
        let url = format!("http://127.0.0.1:{port}/nope");
        let error = get_with_proxy(&url, &[], None, &ProxyChoice::Direct).unwrap_err();
        assert_eq!(error, "HTTP 404 Not Found");
    }

    #[test]
    fn retries_through_a_proxy_with_basic_credentials() {
        let challenge = http_response(
            "407 Proxy Authentication Required",
            "Proxy-Authenticate: Basic realm=\"test\"\r\n",
            "",
        );
        let (port, requests) =
            spawn_server(vec![challenge, http_response("200 OK", "", "proxied")]);
        let proxy = ProxyChoice::Named(ProxyConfig {
            address: format!("127.0.0.1:{port}"),
            username: Some("user".to_string()),
            password: Some("secret".to_string()),
        });
        let body = get_with_proxy("http://proxy-target.invalid/file", &[], None, &proxy).unwrap();
        assert_eq!(body, b"proxied");

        let first = requests.recv_timeout(Duration::from_secs(5)).unwrap();
        let second = requests.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            first.starts_with("GET http://proxy-target.invalid/file HTTP/1.1\r\n"),
            "{first}"
        );
        assert!(!first.contains("Proxy-Authorization"), "{first}");
        // Base64("user:secret")
        assert!(
            second.contains("Proxy-Authorization: Basic dXNlcjpzZWNyZXQ="),
            "{second}"
        );
    }

    #[test]
    fn gives_up_when_a_basic_only_proxy_gets_no_usable_credentials() {
        let challenge = http_response(
            "407 Proxy Authentication Required",
            "Proxy-Authenticate: Basic realm=\"test\"\r\n",
            "",
        );
        let (port, _requests) = spawn_server(vec![challenge]);
        let proxy = ProxyChoice::Named(ProxyConfig {
            address: format!("127.0.0.1:{port}"),
            username: None,
            password: None,
        });
        let error =
            get_with_proxy("http://proxy-target.invalid/file", &[], None, &proxy).unwrap_err();
        assert_eq!(error, "HTTP 407 Proxy Authentication Required");
    }

    #[test]
    #[ignore = "requires network access"]
    fn live_https_requests() {
        // Plain TLS download without extra header.
        let xml = get_string("https://gib.me/sam/games.xml", &[]).expect("games.xml");
        assert!(xml.contains("<game"), "unexpected games.xml body");

        // GitHub API requires a User-Agent; the updater sends its own.
        let api = "https://api.github.com/repos/Endymi0n74/SteamAchievementManager/releases/latest";
        let json = get_string(
            api,
            &[
                ("User-Agent", "SteamAchievementManager-Updater"),
                ("Accept", "application/vnd.github+json"),
            ],
        )
        .expect("latest release");
        let release: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(release.get("tag_name").is_some());

        // Release archive download follows GitHub's redirect to its file host.
        let zip_url = release["assets"]
            .as_array()
            .and_then(|assets| {
                assets.iter().find_map(|asset| {
                    let name = asset["name"].as_str()?;
                    name.ends_with(".zip")
                        .then(|| asset["browser_download_url"].as_str())
                        .flatten()
                })
            })
            .expect("zip asset");
        let zip = get(
            zip_url,
            &[("User-Agent", "SteamAchievementManager-Updater")],
            None,
        )
        .expect("release archive");
        assert!(zip.len() > 1000);
        assert_eq!(&zip[..2], b"PK", "downloaded archive is not a zip");
    }
}
