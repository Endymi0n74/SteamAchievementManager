//! Low-level access to the local Steam client (`steamclient.dll`, 32-bit).
//!
//! The vtable indexes below mirror the field order of the C# interface structs
//! (including `ISteamUserStats013`, whose Get/Set Stat order is the one verified
//! live against Steam). Do not reorder an index without checking a live client.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;
use std::sync::OnceLock;

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, SetDllDirectoryW};

use crate::win;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientInitializeFailure {
    Unknown = 0,
    GetInstallPath,
    Load,
    CreateSteamClient,
    CreateSteamPipe,
    ConnectToGlobalUser,
    AppIdMismatch,
    GetInterfaces,
}

#[derive(Debug, Clone)]
pub struct ClientInitializeError {
    pub failure: ClientInitializeFailure,
    pub message: String,
}

impl ClientInitializeError {
    fn new(failure: ClientInitializeFailure, message: &str) -> Self {
        Self {
            failure,
            message: message.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackEvent {
    AppDataChanged {
        id: u32,
        success: bool,
    },
    UserStatsReceived {
        game_id: u64,
        result: i32,
        steam_id_user: u64,
    },
    UserStatsStored {
        game_id: u64,
        result: i32,
    },
}

const CALLBACK_APP_DATA_CHANGED: i32 = 1001;
const CALLBACK_USER_STATS_RECEIVED: i32 = 1101;
const CALLBACK_USER_STATS_STORED: i32 = 1102;

const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 8;

type FnCreateInterface = unsafe extern "C" fn(*const c_char, *mut c_int) -> *mut c_void;
type FnGetCallback = unsafe extern "C" fn(c_int, *mut CallbackMessage, *mut c_int) -> u8;
type FnFreeLastCallback = unsafe extern "C" fn(c_int) -> u8;

#[repr(C)]
#[derive(Clone, Copy)]
struct CallbackMessage {
    user: i32,
    id: i32,
    param_pointer: *mut c_void,
    param_size: i32,
}

struct SteamApi {
    _handle: *mut c_void,
    create_interface: FnCreateInterface,
    get_callback: FnGetCallback,
    free_last_callback: FnFreeLastCallback,
}

// The client is loaded once per process; these entry points are plain functions.
unsafe impl Send for SteamApi {}
unsafe impl Sync for SteamApi {}

static API: OnceLock<Option<SteamApi>> = OnceLock::new();

fn api() -> Option<&'static SteamApi> {
    API.get_or_init(load_api).as_ref()
}

fn cstring(text: &str) -> CString {
    match CString::new(text) {
        Ok(value) => value,
        Err(_) => CString::new(text.replace('\0', "")).unwrap_or_default(),
    }
}

fn load_api() -> Option<SteamApi> {
    let install = win::steam_install_path()?;
    let search_dirs = win::wide(&format!("{install};{install}\\bin"));
    let dll_path = win::wide(&format!("{install}\\steamclient.dll"));

    unsafe {
        SetDllDirectoryW(search_dirs.as_ptr());
        let module = LoadLibraryExW(
            dll_path.as_ptr(),
            ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        );
        if module.is_null() {
            return None;
        }

        let create = resolve_export(module, "CreateInterface")?;
        let get_callback = resolve_export(module, "Steam_BGetCallback")?;
        let free_last_callback = resolve_export(module, "Steam_FreeLastCallback")?;

        Some(SteamApi {
            _handle: module,
            create_interface: std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                FnCreateInterface,
            >(create),
            get_callback: std::mem::transmute::<unsafe extern "system" fn() -> isize, FnGetCallback>(
                get_callback,
            ),
            free_last_callback: std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                FnFreeLastCallback,
            >(free_last_callback),
        })
    }
}

fn resolve_export(module: *mut c_void, name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    let name = CString::new(name).ok()?;
    let proc = unsafe { GetProcAddress(module, name.as_ptr() as *const u8) }?;
    Some(proc)
}

/// Reads vtable slot `index` of the COM-like object at `object` and views it as
/// a function pointer of type `F`.
unsafe fn vtable_slot<F: Copy>(object: *mut c_void, index: usize) -> F {
    let vtable = *(object as *const *const *const c_void);
    let slot = *vtable.add(index);
    debug_assert_eq!(
        std::mem::size_of::<F>(),
        std::mem::size_of::<*const c_void>()
    );
    std::mem::transmute_copy(&slot)
}

// ---------------------------------------------------------------------------
// ISteamClient018
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct SteamClient018 {
    ptr: *mut c_void,
}

type FnCreateSteamPipe = unsafe extern "thiscall" fn(*mut c_void) -> i32;
type FnReleaseSteamPipe = unsafe extern "thiscall" fn(*mut c_void, i32) -> u8;
type FnConnectToGlobalUser = unsafe extern "thiscall" fn(*mut c_void, i32) -> i32;
type FnReleaseUser = unsafe extern "thiscall" fn(*mut c_void, i32, i32);
type FnGetUserInterface =
    unsafe extern "thiscall" fn(*mut c_void, i32, i32, *const c_char) -> *mut c_void;
type FnGetSteamUtils = unsafe extern "thiscall" fn(*mut c_void, i32, *const c_char) -> *mut c_void;

impl SteamClient018 {
    pub fn create_steam_pipe(&self) -> i32 {
        unsafe { vtable_slot::<FnCreateSteamPipe>(self.ptr, 0)(self.ptr) }
    }

    pub fn release_steam_pipe(&self, pipe: i32) -> bool {
        unsafe { vtable_slot::<FnReleaseSteamPipe>(self.ptr, 1)(self.ptr, pipe) != 0 }
    }

    pub fn connect_to_global_user(&self, pipe: i32) -> i32 {
        unsafe { vtable_slot::<FnConnectToGlobalUser>(self.ptr, 2)(self.ptr, pipe) }
    }

    pub fn release_user(&self, pipe: i32, user: i32) {
        unsafe { vtable_slot::<FnReleaseUser>(self.ptr, 4)(self.ptr, pipe, user) }
    }

    fn get_user_interface(&self, index: usize, user: i32, pipe: i32, version: &str) -> *mut c_void {
        let version = cstring(version);
        unsafe {
            vtable_slot::<FnGetUserInterface>(self.ptr, index)(
                self.ptr,
                user,
                pipe,
                version.as_ptr(),
            )
        }
    }

    pub fn get_steam_user(&self, user: i32, pipe: i32) -> Option<SteamUser012> {
        let ptr = self.get_user_interface(5, user, pipe, "SteamUser012");
        (!ptr.is_null()).then_some(SteamUser012 { ptr })
    }

    pub fn get_steam_utils(&self, pipe: i32) -> Option<SteamUtils005> {
        let version = cstring("SteamUtils005");
        let ptr = unsafe {
            vtable_slot::<FnGetSteamUtils>(self.ptr, 9)(self.ptr, pipe, version.as_ptr())
        };
        (!ptr.is_null()).then_some(SteamUtils005 { ptr })
    }

    pub fn get_steam_user_stats(&self, user: i32, pipe: i32) -> Option<SteamUserStats013> {
        let ptr = self.get_user_interface(13, user, pipe, "STEAMUSERSTATS_INTERFACE_VERSION013");
        (!ptr.is_null()).then_some(SteamUserStats013 { ptr })
    }

    pub fn get_steam_apps001(&self, user: i32, pipe: i32) -> Option<SteamApps001> {
        let ptr = self.get_user_interface(15, user, pipe, "STEAMAPPS_INTERFACE_VERSION001");
        (!ptr.is_null()).then_some(SteamApps001 { ptr })
    }

    pub fn get_steam_apps008(&self, user: i32, pipe: i32) -> Option<SteamApps008> {
        let ptr = self.get_user_interface(15, user, pipe, "STEAMAPPS_INTERFACE_VERSION008");
        (!ptr.is_null()).then_some(SteamApps008 { ptr })
    }
}

// ---------------------------------------------------------------------------
// ISteamUtils005
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct SteamUtils005 {
    ptr: *mut c_void,
}

type FnGetAppId = unsafe extern "thiscall" fn(*mut c_void) -> u32;

impl SteamUtils005 {
    pub fn get_app_id(&self) -> u32 {
        unsafe { vtable_slot::<FnGetAppId>(self.ptr, 9)(self.ptr) }
    }
}

// ---------------------------------------------------------------------------
// ISteamUser012
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct SteamUser012 {
    ptr: *mut c_void,
}

type FnGetSteamId = unsafe extern "thiscall" fn(*mut c_void, *mut u64);

impl SteamUser012 {
    pub fn get_steam_id(&self) -> u64 {
        let mut steam_id = 0u64;
        unsafe { vtable_slot::<FnGetSteamId>(self.ptr, 2)(self.ptr, &mut steam_id) };
        steam_id
    }
}

// ---------------------------------------------------------------------------
// ISteamUserStats013
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct SteamUserStats013 {
    ptr: *mut c_void,
}

type FnGetStatInt = unsafe extern "thiscall" fn(*mut c_void, *const c_char, *mut i32) -> u8;
type FnGetStatFloat = unsafe extern "thiscall" fn(*mut c_void, *const c_char, *mut f32) -> u8;
type FnSetStatInt = unsafe extern "thiscall" fn(*mut c_void, *const c_char, i32) -> u8;
type FnSetStatFloat = unsafe extern "thiscall" fn(*mut c_void, *const c_char, f32) -> u8;
type FnAchievementByName = unsafe extern "thiscall" fn(*mut c_void, *const c_char) -> u8;
type FnGetAchievementAndUnlockTime =
    unsafe extern "thiscall" fn(*mut c_void, *const c_char, *mut u8, *mut u32) -> u8;
type FnStoreStats = unsafe extern "thiscall" fn(*mut c_void) -> u8;
type FnRequestUserStats = unsafe extern "thiscall" fn(*mut c_void, u64) -> u64;
type FnResetAllStats = unsafe extern "thiscall" fn(*mut c_void, u8) -> u8;

impl SteamUserStats013 {
    pub fn get_stat_int(&self, name: &str) -> Option<i32> {
        let name = cstring(name);
        let mut value = 0i32;
        let ok = unsafe {
            vtable_slot::<FnGetStatInt>(self.ptr, 1)(self.ptr, name.as_ptr(), &mut value)
        };
        (ok != 0).then_some(value)
    }

    pub fn get_stat_float(&self, name: &str) -> Option<f32> {
        let name = cstring(name);
        let mut value = 0.0f32;
        let ok = unsafe {
            vtable_slot::<FnGetStatFloat>(self.ptr, 0)(self.ptr, name.as_ptr(), &mut value)
        };
        (ok != 0).then_some(value)
    }

    pub fn set_stat_int(&self, name: &str, value: i32) -> bool {
        let name = cstring(name);
        unsafe { vtable_slot::<FnSetStatInt>(self.ptr, 3)(self.ptr, name.as_ptr(), value) != 0 }
    }

    pub fn set_stat_float(&self, name: &str, value: f32) -> bool {
        let name = cstring(name);
        unsafe { vtable_slot::<FnSetStatFloat>(self.ptr, 2)(self.ptr, name.as_ptr(), value) != 0 }
    }

    pub fn set_achievement(&self, name: &str, achieved: bool) -> bool {
        let name = cstring(name);
        let index = if achieved { 6 } else { 7 };
        unsafe { vtable_slot::<FnAchievementByName>(self.ptr, index)(self.ptr, name.as_ptr()) != 0 }
    }

    pub fn get_achievement_and_unlock_time(&self, name: &str) -> Option<(bool, u32)> {
        let name = cstring(name);
        let mut achieved = 0u8;
        let mut unlock_time = 0u32;
        let ok = unsafe {
            vtable_slot::<FnGetAchievementAndUnlockTime>(self.ptr, 8)(
                self.ptr,
                name.as_ptr(),
                &mut achieved,
                &mut unlock_time,
            )
        };
        (ok != 0).then_some((achieved != 0, unlock_time))
    }

    pub fn store_stats(&self) -> bool {
        unsafe { vtable_slot::<FnStoreStats>(self.ptr, 9)(self.ptr) != 0 }
    }

    pub fn request_user_stats(&self, steam_id: u64) -> u64 {
        unsafe { vtable_slot::<FnRequestUserStats>(self.ptr, 15)(self.ptr, steam_id) }
    }

    pub fn reset_all_stats(&self, achievements_too: bool) -> bool {
        unsafe {
            vtable_slot::<FnResetAllStats>(self.ptr, 20)(self.ptr, achievements_too as u8) != 0
        }
    }
}

// ---------------------------------------------------------------------------
// ISteamApps001
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct SteamApps001 {
    ptr: *mut c_void,
}

type FnGetAppData =
    unsafe extern "thiscall" fn(*mut c_void, u32, *const c_char, *mut c_char, i32) -> i32;

impl SteamApps001 {
    pub fn get_app_data(&self, app_id: u32, key: &str) -> Option<String> {
        let key = cstring(key);
        let mut buffer = vec![0u8; 1024];
        let length = unsafe {
            vtable_slot::<FnGetAppData>(self.ptr, 0)(
                self.ptr,
                app_id,
                key.as_ptr(),
                buffer.as_mut_ptr() as *mut c_char,
                buffer.len() as i32,
            )
        };
        if length == 0 {
            return None;
        }
        // Guarantee a terminator even if the native side filled the buffer.
        if let Some(last) = buffer.last_mut() {
            *last = 0;
        }
        Some(
            unsafe { CStr::from_ptr(buffer.as_ptr() as *const c_char) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}

// ---------------------------------------------------------------------------
// ISteamApps008
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct SteamApps008 {
    ptr: *mut c_void,
}

type FnIsSubscribedApp = unsafe extern "thiscall" fn(*mut c_void, u32) -> u8;
type FnGetCurrentGameLanguage = unsafe extern "thiscall" fn(*mut c_void) -> *const c_char;

impl SteamApps008 {
    pub fn is_subscribed_app(&self, app_id: u32) -> bool {
        unsafe { vtable_slot::<FnIsSubscribedApp>(self.ptr, 6)(self.ptr, app_id) != 0 }
    }

    pub fn get_current_game_language(&self) -> Option<String> {
        let pointer = unsafe { vtable_slot::<FnGetCurrentGameLanguage>(self.ptr, 4)(self.ptr) };
        if pointer.is_null() {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(pointer) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// Owns a pipe and a user connection to the running Steam client.
#[derive(Default)]
pub struct Client {
    steam_client: Option<SteamClient018>,
    steam_user: Option<SteamUser012>,
    steam_user_stats: Option<SteamUserStats013>,
    steam_utils: Option<SteamUtils005>,
    steam_apps001: Option<SteamApps001>,
    steam_apps008: Option<SteamApps008>,
    pipe: i32,
    user: i32,
}

impl Client {
    pub fn initialize(&mut self, app_id: u64) -> Result<(), ClientInitializeError> {
        if win::steam_install_path().is_none() {
            return Err(ClientInitializeError::new(
                ClientInitializeFailure::GetInstallPath,
                "failed to get Steam install path",
            ));
        }

        if app_id != 0 {
            std::env::set_var("SteamAppId", app_id.to_string());
        }

        let api = api().ok_or_else(|| {
            ClientInitializeError::new(ClientInitializeFailure::Load, "failed to load SteamClient")
        })?;

        let client_version = cstring("SteamClient018");
        let client_ptr =
            unsafe { (api.create_interface)(client_version.as_ptr(), ptr::null_mut()) };
        if client_ptr.is_null() {
            return Err(ClientInitializeError::new(
                ClientInitializeFailure::CreateSteamClient,
                "failed to create ISteamClient018",
            ));
        }

        let steam_client = SteamClient018 { ptr: client_ptr };
        self.steam_client = Some(steam_client);

        self.pipe = steam_client.create_steam_pipe();
        if self.pipe == 0 {
            return Err(ClientInitializeError::new(
                ClientInitializeFailure::CreateSteamPipe,
                "failed to create pipe",
            ));
        }

        self.user = steam_client.connect_to_global_user(self.pipe);
        if self.user == 0 {
            return Err(ClientInitializeError::new(
                ClientInitializeFailure::ConnectToGlobalUser,
                "failed to connect to global user",
            ));
        }

        let steam_utils = steam_client.get_steam_utils(self.pipe).ok_or_else(|| {
            ClientInitializeError::new(
                ClientInitializeFailure::GetInterfaces,
                "failed to get ISteamUtils005",
            )
        })?;
        self.steam_utils = Some(steam_utils);

        if app_id > 0 && steam_utils.get_app_id() != app_id as u32 {
            return Err(ClientInitializeError::new(
                ClientInitializeFailure::AppIdMismatch,
                "appID mismatch",
            ));
        }

        // A missing interface used to reach a null pointer and kill the process
        // without any message (#491/#435/#424).
        self.steam_user = Some(
            steam_client
                .get_steam_user(self.user, self.pipe)
                .ok_or_else(|| {
                    ClientInitializeError::new(
                        ClientInitializeFailure::GetInterfaces,
                        "failed to get ISteamUser012",
                    )
                })?,
        );
        self.steam_user_stats = Some(
            steam_client
                .get_steam_user_stats(self.user, self.pipe)
                .ok_or_else(|| {
                    ClientInitializeError::new(
                        ClientInitializeFailure::GetInterfaces,
                        "failed to get ISteamUserStats013",
                    )
                })?,
        );
        self.steam_apps001 = Some(
            steam_client
                .get_steam_apps001(self.user, self.pipe)
                .ok_or_else(|| {
                    ClientInitializeError::new(
                        ClientInitializeFailure::GetInterfaces,
                        "failed to get ISteamApps001",
                    )
                })?,
        );
        self.steam_apps008 = Some(
            steam_client
                .get_steam_apps008(self.user, self.pipe)
                .ok_or_else(|| {
                    ClientInitializeError::new(
                        ClientInitializeFailure::GetInterfaces,
                        "failed to get ISteamApps008",
                    )
                })?,
        );

        Ok(())
    }

    /// Drains Steam's callback queue and decodes the events the apps care about.
    pub fn pump_callbacks(&self) -> Vec<CallbackEvent> {
        let mut events = Vec::new();
        let Some(api) = api() else {
            return events;
        };
        if self.pipe == 0 {
            return events;
        }

        loop {
            let mut message = CallbackMessage {
                user: 0,
                id: 0,
                param_pointer: ptr::null_mut(),
                param_size: 0,
            };
            let mut call: c_int = 0;
            let received = unsafe { (api.get_callback)(self.pipe, &mut message, &mut call) };
            if received == 0 {
                break;
            }

            if let Some(event) = decode_callback(message.id, message.param_pointer) {
                events.push(event);
            }

            // Always release the native buffer, even for ignored messages.
            unsafe {
                (api.free_last_callback)(self.pipe);
            }
        }
        events
    }

    pub fn get_app_data(&self, app_id: u32, key: &str) -> Option<String> {
        self.steam_apps001?.get_app_data(app_id, key)
    }

    pub fn owns_app(&self, app_id: u32) -> bool {
        self.steam_apps008
            .map(|apps| apps.is_subscribed_app(app_id))
            .unwrap_or(false)
    }

    pub fn current_game_language(&self) -> Option<String> {
        self.steam_apps008?.get_current_game_language()
    }

    pub fn steam_id(&self) -> u64 {
        self.steam_user.map(|user| user.get_steam_id()).unwrap_or(0)
    }

    pub fn request_user_stats(&self, steam_id: u64) -> u64 {
        self.steam_user_stats
            .map(|stats| stats.request_user_stats(steam_id))
            .unwrap_or(0)
    }

    pub fn get_achievement_and_unlock_time(&self, id: &str) -> Option<(bool, u32)> {
        self.steam_user_stats?.get_achievement_and_unlock_time(id)
    }

    pub fn get_stat_int(&self, id: &str) -> Option<i32> {
        self.steam_user_stats?.get_stat_int(id)
    }

    pub fn get_stat_float(&self, id: &str) -> Option<f32> {
        self.steam_user_stats?.get_stat_float(id)
    }

    pub fn set_achievement(&self, id: &str, achieved: bool) -> bool {
        self.steam_user_stats
            .map(|stats| stats.set_achievement(id, achieved))
            .unwrap_or(false)
    }

    pub fn set_stat_int(&self, id: &str, value: i32) -> bool {
        self.steam_user_stats
            .map(|stats| stats.set_stat_int(id, value))
            .unwrap_or(false)
    }

    pub fn set_stat_float(&self, id: &str, value: f32) -> bool {
        self.steam_user_stats
            .map(|stats| stats.set_stat_float(id, value))
            .unwrap_or(false)
    }

    pub fn store_stats(&self) -> bool {
        self.steam_user_stats
            .map(|stats| stats.store_stats())
            .unwrap_or(false)
    }

    pub fn reset_all_stats(&self, achievements_too: bool) -> bool {
        self.steam_user_stats
            .map(|stats| stats.reset_all_stats(achievements_too))
            .unwrap_or(false)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(steam_client) = self.steam_client {
            if self.pipe > 0 {
                if self.user > 0 {
                    steam_client.release_user(self.pipe, self.user);
                    self.user = 0;
                }
                steam_client.release_steam_pipe(self.pipe);
                self.pipe = 0;
            }
        }
    }
}

unsafe fn read_u8(base: *const u8, offset: usize) -> u8 {
    ptr::read_unaligned(base.add(offset))
}

unsafe fn read_i32(base: *const u8, offset: usize) -> i32 {
    ptr::read_unaligned(base.add(offset) as *const i32)
}

unsafe fn read_u32(base: *const u8, offset: usize) -> u32 {
    ptr::read_unaligned(base.add(offset) as *const u32)
}

unsafe fn read_u64(base: *const u8, offset: usize) -> u64 {
    ptr::read_unaligned(base.add(offset) as *const u64)
}

/// Decodes the packed callback payloads (`#pragma pack(1)` in the Steam SDK).
fn decode_callback(id: i32, param: *mut c_void) -> Option<CallbackEvent> {
    if param.is_null() {
        return None;
    }
    let base = param as *const u8;
    unsafe {
        match id {
            CALLBACK_APP_DATA_CHANGED => Some(CallbackEvent::AppDataChanged {
                id: read_u32(base, 0),
                success: read_u8(base, 4) != 0,
            }),
            CALLBACK_USER_STATS_RECEIVED => Some(CallbackEvent::UserStatsReceived {
                game_id: read_u64(base, 0),
                result: read_i32(base, 8),
                steam_id_user: read_u64(base, 12),
            }),
            CALLBACK_USER_STATS_STORED => Some(CallbackEvent::UserStatsStored {
                game_id: read_u64(base, 0),
                result: read_i32(base, 8),
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_user_stats_stored() {
        let mut bytes = [0u8; 12];
        bytes[0..8].copy_from_slice(&480u64.to_le_bytes());
        bytes[8..12].copy_from_slice(&1i32.to_le_bytes());
        let event = decode_callback(
            CALLBACK_USER_STATS_STORED,
            bytes.as_mut_ptr() as *mut c_void,
        )
        .unwrap();
        assert_eq!(
            event,
            CallbackEvent::UserStatsStored {
                game_id: 480,
                result: 1
            }
        );
    }

    #[test]
    fn decodes_user_stats_received() {
        let mut bytes = [0u8; 20];
        bytes[0..8].copy_from_slice(&730u64.to_le_bytes());
        bytes[8..12].copy_from_slice(&2i32.to_le_bytes());
        bytes[12..20].copy_from_slice(&76561198000000000u64.to_le_bytes());
        let event = decode_callback(
            CALLBACK_USER_STATS_RECEIVED,
            bytes.as_mut_ptr() as *mut c_void,
        )
        .unwrap();
        assert_eq!(
            event,
            CallbackEvent::UserStatsReceived {
                game_id: 730,
                result: 2,
                steam_id_user: 76561198000000000
            }
        );
    }

    #[test]
    fn decodes_app_data_changed() {
        let mut bytes = [0u8; 8];
        bytes[0..4].copy_from_slice(&440u32.to_le_bytes());
        bytes[4] = 1;
        let event =
            decode_callback(CALLBACK_APP_DATA_CHANGED, bytes.as_mut_ptr() as *mut c_void).unwrap();
        assert_eq!(
            event,
            CallbackEvent::AppDataChanged {
                id: 440,
                success: true
            }
        );
    }

    #[test]
    fn ignores_null_and_unknown_callbacks() {
        assert!(decode_callback(CALLBACK_USER_STATS_STORED, ptr::null_mut()).is_none());
        let mut bytes = [0u8; 16];
        assert!(decode_callback(999, bytes.as_mut_ptr() as *mut c_void).is_none());
    }
}
