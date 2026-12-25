//! Minimal Win32 helpers: registry lookups, message boxes, paths.

use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::WIN32_ERROR;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK,
    MB_YESNO, MESSAGEBOX_STYLE,
};

/// NUL-terminated UTF-16 copy of `text`, ready for the `W` Win32 entry points.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

fn reg_string(root: HKEY, subkey: &str, value: &str) -> Option<String> {
    let subkey = wide(subkey);
    let value = wide(value);
    let mut kind: u32 = 0;
    let mut size: u32 = 0;

    let status: WIN32_ERROR = unsafe {
        RegGetValueW(
            root,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != 0 || size == 0 {
        return None;
    }

    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    let status: WIN32_ERROR = unsafe {
        RegGetValueW(
            root,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }

    let text = from_wide(&buffer);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// `HKEY_LOCAL_MACHINE\Software\Valve\Steam\InstallPath`. A 32-bit process is
/// redirected to `Software\WOW6432Node\...`, exactly like the C# build was.
pub fn steam_install_path() -> Option<String> {
    reg_string(HKEY_LOCAL_MACHINE, "Software\\Valve\\Steam", "InstallPath")
}

fn message_box(text: &str, caption: &str, flags: MESSAGEBOX_STYLE) -> i32 {
    let text = wide(text);
    let caption = wide(caption);
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), flags) }
}

pub fn error(caption: &str, text: &str) {
    message_box(text, caption, MB_OK | MB_ICONERROR);
}

pub fn info(caption: &str, text: &str) {
    message_box(text, caption, MB_OK | MB_ICONINFORMATION);
}

pub fn warning(caption: &str, text: &str) {
    message_box(text, caption, MB_OK | MB_ICONWARNING);
}

#[derive(Clone, Copy)]
pub enum ConfirmIcon {
    Warning,
    Question,
    Error,
    Information,
}

/// Yes/No dialog. True when the user picked Yes.
pub fn confirm(caption: &str, text: &str, icon: ConfirmIcon) -> bool {
    let icon = match icon {
        ConfirmIcon::Warning => MB_ICONWARNING,
        ConfirmIcon::Question => MB_ICONQUESTION,
        ConfirmIcon::Error => MB_ICONERROR,
        ConfirmIcon::Information => MB_ICONINFORMATION,
    };
    message_box(text, caption, MB_YESNO | icon) == IDYES
}

/// Directory that holds the running executable.
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// True when both paths point at the same directory (case-insensitive on Windows).
pub fn same_directory(a: &Path, b: &Path) -> bool {
    let normalize = |path: &Path| match std::fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(_) => path.to_path_buf(),
    };
    let left = normalize(a);
    let right = normalize(b);
    let left = left.to_string_lossy();
    let right = right.to_string_lossy();
    left.trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(right.trim_end_matches(['\\', '/']))
}
