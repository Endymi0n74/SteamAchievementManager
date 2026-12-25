//! GitHub release check, verified download and helper-process install.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

pub const RELEASE_REPOSITORY: &str = "Endymi0n74/SteamAchievementManager";
const USER_AGENT: &str = "SteamAchievementManager-Updater";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Version of this build, taken from `Cargo.toml`.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u32; 4]);

impl Version {
    /// `major.minor.build` – the form shown in titles and dialogs.
    pub fn display3(&self) -> String {
        format!("{}.{}.{}", self.0[0], self.0[1], self.0[2])
    }
}

/// Extracts the first version-like number from a release tag ("v7.1.0" → 7.1.0.0).
/// Like .NET's `Version.Parse`, 2 to 4 components are required.
pub fn parse_version(tag: &str) -> Option<Version> {
    let text = tag.trim();
    let text = text
        .strip_prefix('v')
        .or_else(|| text.strip_prefix('V'))
        .unwrap_or(text);

    let bytes = text.as_bytes();
    let start = bytes.iter().position(|b| b.is_ascii_digit())?;
    let mut end = start;
    while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
        end += 1;
    }
    let candidate = text[start..end].trim_end_matches('.');
    let parts: Vec<&str> = candidate.split('.').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return None;
    }

    let mut version = [0u32; 4];
    for (index, part) in parts.iter().enumerate() {
        let value: i32 = part.parse().ok()?;
        version[index] = value as u32;
    }
    Some(Version(version))
}

pub fn current_version() -> Version {
    parse_version(CURRENT_VERSION).unwrap_or(Version([0, 0, 0, 0]))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub tag: String,
    pub version: Option<Version>,
    pub zip_url: Option<String>,
    pub checksum_url: Option<String>,
    pub release_notes: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateCheckResult {
    pub update: Option<UpdateInfo>,
    pub error: Option<String>,
}

fn get_json_string<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(|field| field.as_str())
}

pub fn parse_release(json: &str) -> Option<UpdateInfo> {
    let payload: serde_json::Value = serde_json::from_str(json).ok()?;
    payload.as_object()?;

    let tag = get_json_string(&payload, "tag_name")?;
    if tag.is_empty() {
        return None;
    }

    let mut info = UpdateInfo {
        tag: tag.to_string(),
        version: parse_version(tag),
        zip_url: None,
        checksum_url: None,
        release_notes: get_json_string(&payload, "body").map(str::to_string),
    };

    if let Some(assets) = payload.get("assets").and_then(|value| value.as_array()) {
        for asset in assets {
            let Some(name) = get_json_string(asset, "name") else {
                continue;
            };
            let Some(url) = get_json_string(asset, "browser_download_url") else {
                continue;
            };
            if name.is_empty() || url.is_empty() {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".zip.sha256") {
                if info.checksum_url.is_none() {
                    info.checksum_url = Some(url.to_string());
                }
            } else if lower.ends_with(".zip") && info.zip_url.is_none() {
                info.zip_url = Some(url.to_string());
            }
        }
    }

    Some(info)
}

/// First standalone 64-digit hex token in `text` (the `\b[0-9a-fA-F]{64}\b` rule).
pub fn extract_checksum(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut index = 0;
    while index < bytes.len() {
        if !is_word(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_word(bytes[index]) {
            index += 1;
        }
        let run = &bytes[start..index];
        if run.len() == 64 && run.iter().all(|b| b.is_ascii_hexdigit()) {
            return Some(String::from_utf8_lossy(run).into_owned());
        }
    }
    None
}

/// A release without a published checksum is refused instead of installed unverified.
pub fn resolve_checksum(
    checksum_url: Option<&str>,
    published_text: Option<&str>,
) -> Result<String, String> {
    if checksum_url.map(|url| url.is_empty()).unwrap_or(true) {
        return Err(
            "The release does not publish a checksum; the update was not applied.".to_string(),
        );
    }

    extract_checksum(published_text.unwrap_or("")).ok_or_else(|| {
        "The published checksum is missing or malformed; the update was not applied.".to_string()
    })
}

fn sha256_upper(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut text = String::with_capacity(64);
    for byte in digest {
        text.push_str(&format!("{byte:02X}"));
    }
    text
}

/// Checks that a ZIP archive is well formed at the top level and holds at least
/// one file, using the End Of Central Directory record (no zip crate needed).
fn zip_entry_count(data: &[u8]) -> Result<u16, String> {
    const EOCD_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
    const EOCD_MIN_SIZE: usize = 22;
    if data.len() < EOCD_MIN_SIZE {
        return Err("End of Central Directory record could not be found.".to_string());
    }
    let last = data.len() - EOCD_MIN_SIZE;
    let first = data.len().saturating_sub(EOCD_MIN_SIZE + 65_535);
    let mut found = None;
    let mut position = last;
    loop {
        if data[position..position + 4] == EOCD_SIGNATURE {
            found = Some(position);
            break;
        }
        if position == first {
            break;
        }
        position -= 1;
    }
    let position =
        found.ok_or_else(|| "End of Central Directory record could not be found.".to_string())?;
    let entries = u16::from_le_bytes([data[position + 10], data[position + 11]]);
    Ok(entries)
}

/// Queries the latest release. Never fails hard: errors land in `error`.
pub fn check() -> UpdateCheckResult {
    let url = format!("https://api.github.com/repos/{RELEASE_REPOSITORY}/releases/latest");
    let json = match crate::http::get_string(
        &url,
        &[
            ("User-Agent", USER_AGENT),
            ("Accept", "application/vnd.github+json"),
        ],
    ) {
        Ok(json) => json,
        Err(error) => {
            return UpdateCheckResult {
                update: None,
                error: Some(error),
            }
        }
    };

    let Some(info) = parse_release(&json) else {
        return UpdateCheckResult {
            update: None,
            error: Some("The update service returned an unexpected response.".to_string()),
        };
    };

    let Some(version) = info.version else {
        return UpdateCheckResult {
            update: None,
            error: Some(format!(
                "The latest release tag ({}) does not look like a version number.",
                info.tag
            )),
        };
    };

    if info.zip_url.is_none() {
        return UpdateCheckResult {
            update: None,
            error: Some(format!(
                "The latest release ({}) does not contain a downloadable archive.",
                info.tag
            )),
        };
    }

    if version > current_version() {
        UpdateCheckResult {
            update: Some(info),
            error: None,
        }
    } else {
        UpdateCheckResult::default()
    }
}

fn temp_folder() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("sam-update-{:x}{:x}", stamp, std::process::id()))
}

/// Downloads the archive and its checksum, verifies both, then starts the
/// helper script that replaces the files once this process has exited.
pub fn download_and_apply(info: &UpdateInfo, report: &dyn Fn(&str)) -> Result<(), String> {
    let folder = temp_folder();
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    match install_into(&folder, info, report) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&folder);
            Err(error)
        }
    }
}

fn install_into(folder: &Path, info: &UpdateInfo, report: &dyn Fn(&str)) -> Result<(), String> {
    let zip_url = info
        .zip_url
        .as_deref()
        .ok_or_else(|| "The release does not contain a downloadable archive.".to_string())?;
    let zip_path = folder.join("update.zip");

    report(&format!("Downloading version {}...", info.tag));
    let mut last_percent = u64::MAX;
    let mut progress = |received: u64, total: Option<u64>| {
        if let Some(total) = total.filter(|total| *total > 0) {
            let percent = received.saturating_mul(100) / total;
            if percent != last_percent {
                last_percent = percent;
                report(&format!(
                    "Downloading update... {percent}% ({} KiB)",
                    received / 1024
                ));
            }
        }
    };
    let data = crate::http::get(zip_url, &[("User-Agent", USER_AGENT)], Some(&mut progress))?;

    let published = match info.checksum_url.as_deref().filter(|url| !url.is_empty()) {
        Some(url) => Some(crate::http::get_string(url, &[("User-Agent", USER_AGENT)])?),
        None => None,
    };
    let checksum = resolve_checksum(info.checksum_url.as_deref(), published.as_deref())?;

    let actual = sha256_upper(&data);
    if !actual.eq_ignore_ascii_case(&checksum) {
        return Err(format!(
            "Checksum mismatch ({actual} != {checksum}): the download was corrupted and the update was not applied."
        ));
    }

    // Cheap structural check so a truncated or HTML-failure download never
    // reaches the helper process.
    if zip_entry_count(&data)? == 0 {
        return Err("The downloaded archive is empty.".to_string());
    }

    let mut file = std::fs::File::create(&zip_path).map_err(|e| e.to_string())?;
    file.write_all(&data).map_err(|e| e.to_string())?;
    drop(file);

    report("Installing update...");
    start_updater(folder, &zip_path, &checksum)
}

fn start_updater(folder: &Path, zip_path: &Path, checksum: &str) -> Result<(), String> {
    let script_path = folder.join("apply-update.ps1");
    std::fs::write(&script_path, UPDATER_SCRIPT).map_err(|e| e.to_string())?;

    let target = crate::win::exe_dir()
        .ok_or_else(|| "Could not locate the application folder.".to_string())?;
    let executable = std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .ok_or_else(|| "Could not locate the running executable.".to_string())?;

    let quote = |path: &Path| path.display().to_string();
    let arguments = format!(
        "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{}\" -Zip \"{}\" -Target \"{}\" -Executable \"{}\" -Hash \"{}\"",
        quote(&script_path),
        quote(zip_path),
        quote(&target),
        executable,
        checksum
    );

    use std::os::windows::process::CommandExt;
    Command::new("powershell.exe")
        .raw_arg(&arguments)
        .current_dir(&target)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ASCII only: PowerShell reads scripts as-is, without a byte order mark.
const UPDATER_SCRIPT: &str = r#"
param(
    [Parameter(Mandatory = $true)][string]$Zip,
    [Parameter(Mandatory = $true)][string]$Target,
    [Parameter(Mandatory = $true)][string]$Executable,
    [string]$Hash
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Fail([string]$Message) {
    [System.Windows.Forms.MessageBox]::Show(
        $Message,
        'Steam Achievement Manager - update failed',
        [System.Windows.Forms.MessageBoxButtons]::OK,
        [System.Windows.Forms.MessageBoxIcon]::Error) | Out-Null
    exit 1
}

# The launcher starts us and quits right away; SAM.Game may also be open.
$deadline = (Get-Date).AddMinutes(3)
while ($true) {
    $running = @(Get-Process -Name 'SAM.Picker','SAM.Game' -ErrorAction SilentlyContinue)
    if ($running.Count -eq 0) { break }
    if ((Get-Date) -gt $deadline) {
        Fail 'SAM is still running, so the update was not applied. Close it and try again.'
    }
    Start-Sleep -Milliseconds 500
}

# Verify the payload before touching a single installed file. A missing hash is a
# failure, never a reason to skip the check.
if (-not $Hash) {
    Fail 'No checksum was provided for the downloaded archive. The installed files were left untouched.'
}
$stream = [System.IO.File]::OpenRead($Zip)
$sha = [System.Security.Cryptography.SHA256]::Create()
try {
    $actual = ([System.BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '')
} finally {
    $stream.Dispose()
    $sha.Dispose()
}
if ($actual -ne $Hash.ToUpperInvariant()) {
    Fail ('Checksum mismatch for the downloaded archive (got ' + $actual +
          ', expected ' + $Hash + '). The installed files were left untouched.')
}

# Extract over the application directory, and never outside of it.
try {
    $root = [System.IO.Path]::GetFullPath($Target) + [System.IO.Path]::DirectorySeparatorChar
    $archive = [System.IO.Compression.ZipFile]::OpenRead($Zip)
    try {
        foreach ($entry in $archive.Entries) {
            $name = $entry.FullName -replace '/', '\'
            $destination = [System.IO.Path]::GetFullPath((Join-Path $Target $name))
            if (-not $destination.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) {
                Fail ('The archive contains an unexpected path: ' + $entry.FullName)
            }
            if ($entry.Name -eq '') {
                if (-not (Test-Path -LiteralPath $destination)) {
                    New-Item -ItemType Directory -Force -Path $destination | Out-Null
                }
                continue
            }
            $folder = [System.IO.Path]::GetDirectoryName($destination)
            if (-not (Test-Path -LiteralPath $folder)) {
                New-Item -ItemType Directory -Force -Path $folder | Out-Null
            }
            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $destination, $true)
        }
    } finally {
        $archive.Dispose()
    }
} catch {
    Fail ('Could not update the files in ' + $Target + ': ' + $_.Exception.Message +
          ' You can apply the archive manually instead.')
}

# The archive and this script live in a %TEMP% folder: drop the whole folder so
# successive updates do not pile up there.
Remove-Item -LiteralPath (Split-Path -Parent $Zip) -Recurse -Force -ErrorAction SilentlyContinue

# Restart the tool.
$started = Join-Path $Target $Executable
if (Test-Path -LiteralPath $started) {
    Start-Process -FilePath $started
}
exit 0
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_tags() {
        assert_eq!(parse_version("v7.1.0"), Some(Version([7, 1, 0, 0])));
        assert_eq!(parse_version("8.0"), Some(Version([8, 0, 0, 0])));
        assert_eq!(
            parse_version("release-1.2.3.4"),
            Some(Version([1, 2, 3, 4]))
        );
        assert_eq!(parse_version("V2.0.1-beta"), Some(Version([2, 0, 1, 0])));
        assert_eq!(parse_version("7.1.0.1.2"), None);
        assert_eq!(parse_version("1"), None);
        assert_eq!(parse_version("nightly"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn current_version_is_sane() {
        assert_eq!(current_version().display3(), "8.0.0");
    }

    #[test]
    fn version_ordering_matches_numeric_order() {
        assert!(parse_version("v0.10.0") > parse_version("v0.9.0"));
        assert!(parse_version("8.0.0") == parse_version("v8.0"));
        assert!(parse_version("7.9.9") < parse_version("8.0.0"));
    }

    #[test]
    fn extracts_checksum_between_separators() {
        let hex = "a".repeat(64);
        let text = format!("{hex}  SteamAchievementManager-8.0.zip\n");
        assert_eq!(extract_checksum(&text), Some(hex.clone()));
        assert_eq!(
            extract_checksum(&format!("SHA256 ({hex}) = {hex}")),
            Some(hex)
        );
    }

    #[test]
    fn rejects_short_embedded_or_non_hex_digests() {
        assert_eq!(extract_checksum(""), None);
        assert_eq!(extract_checksum(&"a".repeat(63)), None);
        assert_eq!(extract_checksum(&"a".repeat(65)), None);
        assert_eq!(extract_checksum(&format!("x{}", "a".repeat(64))), None);
        assert_eq!(extract_checksum(&"g".repeat(64)), None);
    }

    #[test]
    fn resolve_checksum_requires_a_published_checksum() {
        let missing = resolve_checksum(None, Some(&"a".repeat(64))).unwrap_err();
        assert!(missing.contains("does not publish a checksum"));
        let empty = resolve_checksum(Some(""), Some(&"a".repeat(64))).unwrap_err();
        assert!(empty.contains("does not publish a checksum"));

        let malformed =
            resolve_checksum(Some("https://x/y.sha256"), Some("nothing here")).unwrap_err();
        assert!(malformed.contains("missing or malformed"));
        let none = resolve_checksum(Some("https://x/y.sha256"), None).unwrap_err();
        assert!(none.contains("missing or malformed"));

        let hex = "ABCDEF".repeat(10) + "ABCD";
        assert_eq!(
            resolve_checksum(
                Some("https://x/y.sha256"),
                Some(&format!("{hex}  file.zip"))
            )
            .unwrap(),
            hex
        );
    }

    #[test]
    fn parses_release_json() {
        let json = r#"{
            "tag_name": "v8.1.0",
            "body": "Changes",
            "assets": [
                {"name": "SAM-8.1.zip.sha256", "browser_download_url": "https://x/SAM-8.1.zip.sha256"},
                {"name": "SAM-8.1.zip", "browser_download_url": "https://x/SAM-8.1.zip"},
                {"name": "other.txt", "browser_download_url": "https://x/other.txt"}
            ]
        }"#;
        let info = parse_release(json).unwrap();
        assert_eq!(info.tag, "v8.1.0");
        assert_eq!(info.version, Some(Version([8, 1, 0, 0])));
        assert_eq!(info.zip_url.as_deref(), Some("https://x/SAM-8.1.zip"));
        assert_eq!(
            info.checksum_url.as_deref(),
            Some("https://x/SAM-8.1.zip.sha256")
        );
        assert_eq!(info.release_notes.as_deref(), Some("Changes"));
    }

    #[test]
    fn release_without_checksum_or_assets_is_still_parsed() {
        let info = parse_release(r#"{"tag_name": "8.1.0"}"#).unwrap();
        assert!(info.zip_url.is_none());
        assert!(info.checksum_url.is_none());
        assert!(info.release_notes.is_none());

        assert!(parse_release("{}").is_none());
        assert!(parse_release(r#"{"tag_name": ""}"#).is_none());
        assert!(parse_release(r#"{"tag_name": 12}"#).is_none());
        assert!(parse_release("not json").is_none());
        assert!(parse_release("null").is_none());
        assert!(parse_release("[]").is_none());
    }

    #[test]
    fn zip_check_counts_entries() {
        // Minimal empty archive: EOCD with zero entries.
        let mut empty = vec![0u8; 22];
        empty[0..4].copy_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        assert_eq!(zip_entry_count(&empty), Ok(0));
        empty[10] = 1;
        assert_eq!(zip_entry_count(&empty), Ok(1));

        assert!(zip_entry_count(b"not a zip").is_err());
        assert!(zip_entry_count(&[]).is_err());
    }

    #[test]
    fn updater_script_keeps_its_safety_checks() {
        assert!(UPDATER_SCRIPT.contains("Checksum mismatch for the downloaded archive"));
        assert!(UPDATER_SCRIPT.contains("StartsWith($root"));
        assert!(UPDATER_SCRIPT.contains("Get-Process -Name 'SAM.Picker','SAM.Game'"));
        assert!(UPDATER_SCRIPT.is_ascii());
    }
}
