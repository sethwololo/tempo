//! The NVIDIA driver's shader heap setting for this program, written by
//! the program itself.
//!
//! NVIDIA's Windows driver keeps settings per application in profiles (its
//! driver settings database, by the program's file name) and applies a
//! process's profile to it. Setting [`SETTING`] is not in NVAPI's header:
//! it is the size of the driver's heap for shaders, 512 MiB unless a
//! profile says otherwise, and once the pipelines made fill that heap the
//! device is removed (`0x887A0005`, with no TDR and no fault of the card:
//! observed 2026-12-09, after 5 to 10 minutes of play). Until now each user
//! set it by hand with NVIDIA Profile Inspector (a profile, the setting, the
//! program added to it). Those steps are made here through NVAPI's driver
//! settings calls, before the host device is made:
//!
//! - The profile is the one the driver has for this program's path
//!   (`NvAPI_DRS_FindApplicationByName`): one a user made by hand is kept
//!   and used. With none, the program's file name is put into a profile of
//!   our own ([`PROFILE`]), made if it is not there, so a renamed program
//!   gets its own entry in the same profile.
//! - A value under [`SIZE`] is raised to it (a larger one is kept), and the
//!   database is saved only when the profile or the value changed: every
//!   start after the first reads and writes nothing more.
//! - The change is the user's driver configuration: it stays when the
//!   program is gone, and is undone by deleting the profile (Profile
//!   Inspector, or the driver's own settings program).
//! - The driver takes the write only from a program run as administrator
//!   (any other gets `NVAPI_INVALID_USER_PRIVILEGE`): a start tries it and
//!   says so when refused, and `tempo nv-profile` ([`set`]), run once from
//!   an administrator prompt, makes it for every later start; [`read`]
//!   tells, without administrator, whether it is made (`tempo check`).
//!
//! Not known: whether a write takes effect in the process that made it
//! (the driver may have read the profile already), so the line of a write
//! says that the next start has it for certain. Nothing is done under Wine,
//! whose driver has no such database, nor where the driver is not NVIDIA's.

use std::ffi::c_void;

/// NVAPI's driver settings functions, by their numbers for
/// `nvapi_QueryInterface` (`nvapi_interface.h`).
const CREATE_SESSION: u32 = 0x0694_D52E;
const DESTROY_SESSION: u32 = 0xDAD9_CFF8;
const LOAD_SETTINGS: u32 = 0x375D_BD6B;
const SAVE_SETTINGS: u32 = 0xFCBC_7E14;
const CREATE_PROFILE: u32 = 0xCC17_6068;
const FIND_PROFILE_BY_NAME: u32 = 0x7E4A_9A0B;
const CREATE_APPLICATION: u32 = 0x4347_A9DE;
const FIND_APPLICATION_BY_NAME: u32 = 0xEEE5_66B2;
const SET_SETTING: u32 = 0x577D_D202;
const GET_SETTING: u32 = 0x73BF_8338;

/// The setting, and the size of the heap it is given at least: its value
/// is the heap's size in bytes (LarpCity's `apps/larp/src/nvprofile.rs`,
/// ported from Darner: 1024 or 2048 MiB in place of the driver's 512).
const SETTING: u32 = 0x001A_BC0F;
const SIZE: u32 = 1024 << 20;

/// The profile a program with none is put into.
const PROFILE: &str = "tempo";

/// `NvAPI_Status` values with a meaning here.
const SETTING_NOT_FOUND: i32 = -160;
const PROFILE_NOT_FOUND: i32 = -163;
/// A write of the driver's settings from a program not run as
/// administrator (`NVAPI_INVALID_USER_PRIVILEGE`, `nvapi.h`).
const INVALID_USER_PRIVILEGE: i32 = -137;
const EXECUTABLE_NOT_FOUND: i32 = -166;

/// `NvAPI_UnicodeString`.
type Text = [u16; 2048];

/// `NVDRS_PROFILE_V1`.
#[repr(C)]
struct Profile {
    version: u32,
    name: Text,
    gpu_support: u32,
    is_predefined: u32,
    applications: u32,
    settings: u32,
}

/// `NVDRS_APPLICATION_V1`.
#[repr(C)]
struct Application {
    version: u32,
    is_predefined: u32,
    name: Text,
    friendly_name: Text,
    launcher: Text,
}

/// A value of `NVDRS_SETTING_V1`: a union whose largest member is the
/// binary one (a length and 4096 bytes), packed to 4; a DWORD is its first
/// four bytes.
#[repr(C)]
struct Value {
    dword: u32,
    rest: [u8; 4096],
}

/// `NVDRS_SETTING_V1` (packed to 4, which these fields are without it).
#[repr(C)]
struct Setting {
    version: u32,
    name: Text,
    id: u32,
    /// `NVDRS_SETTING_TYPE`: 0 is a DWORD.
    kind: u32,
    location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    predefined: Value,
    current: Value,
}

const _: () = assert!(
    size_of::<Profile>() == 4116
        && size_of::<Application>() == 12296
        && size_of::<Setting>() == 12320
);

type Handle = *mut c_void;

/// The functions, each with its signature from NVAPI's header.
struct Api {
    create_session: unsafe extern "C" fn(*mut Handle) -> i32,
    destroy_session: unsafe extern "C" fn(Handle) -> i32,
    load_settings: unsafe extern "C" fn(Handle) -> i32,
    save_settings: unsafe extern "C" fn(Handle) -> i32,
    create_profile: unsafe extern "C" fn(Handle, *mut Profile, *mut Handle) -> i32,
    find_profile_by_name: unsafe extern "C" fn(Handle, *mut u16, *mut Handle) -> i32,
    create_application: unsafe extern "C" fn(Handle, Handle, *mut Application) -> i32,
    find_application_by_name:
        unsafe extern "C" fn(Handle, *mut u16, *mut Handle, *mut Application) -> i32,
    set_setting: unsafe extern "C" fn(Handle, Handle, *mut Setting) -> i32,
    get_setting: unsafe extern "C" fn(Handle, Handle, u32, *mut Setting) -> i32,
}

/// A session of the settings database, ended when dropped.
struct Session<'a> {
    api: &'a Api,
    handle: Handle,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // SAFETY: the session this made.
        unsafe { (self.api.destroy_session)(self.handle) };
    }
}

/// What [`write`] found or did.
struct Done {
    /// The program was in no profile and was put into [`PROFILE`].
    added: bool,
    /// The setting's value in the profile before, and now.
    before: u32,
    now: u32,
}

/// `text` as NVAPI takes a string; `None` if it does not fit.
fn text(text: &str) -> Option<Box<Text>> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out: Box<Text> = Box::new([0; 2048]);
    // One unit at least stays the terminator.
    out.get_mut(..units.len())
        .filter(|_| units.len() < 2048)?
        .copy_from_slice(&units);
    Some(out)
}

/// A structure of NVAPI's, zeroed.
fn zeroed<T>() -> Box<T> {
    // SAFETY: called for the structures above, plain integers throughout.
    Box::new(unsafe { std::mem::zeroed() })
}

/// The functions; `Err` where NVAPI or its driver is not there.
fn load() -> Result<Api, String> {
    let query = crate::reflex::interface()?;
    let find = |id: u32, name: &str| {
        // SAFETY: NVAPI's one export, which takes a function's number and
        // returns the function or null.
        let f = unsafe { query(id) };
        if f.is_null() {
            Err(format!("NVAPI has no {name}"))
        } else {
            Ok(f)
        }
    };
    // SAFETY: each is NVAPI's function of that number, with its signature
    // from NVAPI's header.
    let api = unsafe {
        Api {
            create_session: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*mut Handle) -> i32,
            >(find(CREATE_SESSION, "NvAPI_DRS_CreateSession")?),
            destroy_session: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Handle) -> i32>(
                find(DESTROY_SESSION, "NvAPI_DRS_DestroySession")?,
            ),
            load_settings: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Handle) -> i32>(
                find(LOAD_SETTINGS, "NvAPI_DRS_LoadSettings")?,
            ),
            save_settings: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Handle) -> i32>(
                find(SAVE_SETTINGS, "NvAPI_DRS_SaveSettings")?,
            ),
            create_profile: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(Handle, *mut Profile, *mut Handle) -> i32,
            >(find(CREATE_PROFILE, "NvAPI_DRS_CreateProfile")?),
            find_profile_by_name: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(Handle, *mut u16, *mut Handle) -> i32,
            >(find(
                FIND_PROFILE_BY_NAME,
                "NvAPI_DRS_FindProfileByName",
            )?),
            create_application: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(Handle, Handle, *mut Application) -> i32,
            >(find(
                CREATE_APPLICATION,
                "NvAPI_DRS_CreateApplication",
            )?),
            find_application_by_name: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(Handle, *mut u16, *mut Handle, *mut Application) -> i32,
            >(find(
                FIND_APPLICATION_BY_NAME,
                "NvAPI_DRS_FindApplicationByName",
            )?),
            set_setting: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(Handle, Handle, *mut Setting) -> i32,
            >(find(SET_SETTING, "NvAPI_DRS_SetSetting")?),
            get_setting: std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(Handle, Handle, u32, *mut Setting) -> i32,
            >(find(GET_SETTING, "NvAPI_DRS_GetSetting")?),
        }
    };
    Ok(api)
}

/// `Ok` for status 0, else the call and its status.
fn ok(status: i32, call: &str) -> Result<(), String> {
    match status {
        0 => Ok(()),
        INVALID_USER_PRIVILEGE => Err(format!(
            "{call}: status {status}, the driver takes a change of its profiles only from a program run as \
             administrator: run `tempo nv-profile` once from an administrator prompt"
        )),
        _ => Err(format!("{call}: status {status}")),
    }
}

/// This program's path and file name, as NVAPI strings.
fn this_program() -> Result<(Box<Text>, Box<Text>), String> {
    let path = std::env::current_exe().map_err(|e| format!("the program's path: {e}"))?;
    let file = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the program's file name is not text")?;
    let full = path
        .to_str()
        .and_then(text)
        .ok_or("the program's path does not fit an NVAPI string")?;
    let name = text(file).ok_or("the program's file name does not fit an NVAPI string")?;
    Ok((full, name))
}

/// A session over the driver's settings, loaded.
fn open(api: &Api) -> Result<Session<'_>, String> {
    let mut handle: Handle = std::ptr::null_mut();
    // SAFETY: an out pointer for the session's handle.
    ok(
        unsafe { (api.create_session)(&mut handle) },
        "NvAPI_DRS_CreateSession",
    )?;
    let session = Session { api, handle };
    // SAFETY: the session.
    ok(
        unsafe { (api.load_settings)(session.handle) },
        "NvAPI_DRS_LoadSettings",
    )?;
    Ok(session)
}

/// The profile the driver has for the program at `full`, if any.
fn profile_of(session: &Session, full: &mut Text) -> Result<Option<Handle>, String> {
    let mut profile: Handle = std::ptr::null_mut();
    let mut application = zeroed::<Application>();
    application.version = crate::reflex::version::<Application>();
    // SAFETY: the session, a terminated string of NVAPI's length, and out
    // pointers for the profile and the application's record.
    let found = unsafe {
        (session.api.find_application_by_name)(
            session.handle,
            full.as_mut_ptr(),
            &mut profile,
            &mut *application,
        )
    };
    if found == EXECUTABLE_NOT_FOUND {
        return Ok(None);
    }
    ok(found, "NvAPI_DRS_FindApplicationByName")?;
    Ok(Some(profile))
}

/// The setting's value in `profile`: 0 where the profile does not have it.
fn value(session: &Session, profile: Handle) -> Result<u32, String> {
    let mut setting = zeroed::<Setting>();
    setting.version = crate::reflex::version::<Setting>();
    // SAFETY: the session, the profile and an out structure.
    let status =
        unsafe { (session.api.get_setting)(session.handle, profile, SETTING, &mut *setting) };
    match status {
        0 if setting.kind == 0 => Ok(setting.current.dword),
        0 => Err(format!(
            "the setting is of type {}, not a DWORD",
            setting.kind
        )),
        SETTING_NOT_FOUND => Ok(0),
        _ => Err(format!("NvAPI_DRS_GetSetting: status {status}")),
    }
}

/// The setting's value in this program's driver profile, read only (no
/// administrator needed): 0 where the program is in no profile, or its
/// profile does not have it. An error where there are no NVIDIA driver
/// settings (no NVIDIA driver, or Wine).
pub fn read() -> Result<u32, String> {
    if crate::host::on_wine() {
        return Err("under Wine: its driver has no profiles".to_owned());
    }
    let api = load().map_err(|why| format!("no NVAPI driver settings here: {why}"))?;
    let (mut full, _) = this_program()?;
    let session = open(&api)?;
    match profile_of(&session, &mut full)? {
        Some(profile) => value(&session, profile),
        None => Ok(0),
    }
}

/// Whether a value of the setting is a heap of [`SIZE`] or more.
pub fn large_enough(value: u32) -> bool {
    value >= SIZE
}

/// Gives the setting of this program's profile a heap of [`SIZE`] at
/// least (the module's comment), through `api`.
fn write(api: &Api) -> Result<Done, String> {
    let (mut full, name) = this_program()?;
    let session = open(api)?;

    // The profile the driver has for this program, else ours with the
    // program put into it.
    let found = profile_of(&session, &mut full)?;
    let added = found.is_none();
    let profile = match found {
        Some(profile) => profile,
        None => {
            let mut profile: Handle = std::ptr::null_mut();
            let mut ours = text(PROFILE).expect("a short name");
            // SAFETY: the session, a terminated string and an out pointer.
            let status = unsafe {
                (api.find_profile_by_name)(session.handle, ours.as_mut_ptr(), &mut profile)
            };
            if status == PROFILE_NOT_FOUND {
                let mut made = zeroed::<Profile>();
                made.version = crate::reflex::version::<Profile>();
                made.name = *ours;
                // SAFETY: the session, the profile's description and an out pointer.
                ok(
                    unsafe { (api.create_profile)(session.handle, &mut *made, &mut profile) },
                    "NvAPI_DRS_CreateProfile",
                )?;
            } else {
                ok(status, "NvAPI_DRS_FindProfileByName")?;
            }
            let mut application = zeroed::<Application>();
            application.version = crate::reflex::version::<Application>();
            application.name = *name;
            // SAFETY: the session, the profile and the application's record.
            ok(
                unsafe { (api.create_application)(session.handle, profile, &mut *application) },
                "NvAPI_DRS_CreateApplication",
            )?;
            profile
        }
    };

    let before = value(&session, profile)?;
    let now = before.max(SIZE);
    if now != before {
        let mut setting = zeroed::<Setting>();
        setting.version = crate::reflex::version::<Setting>();
        setting.id = SETTING;
        setting.current.dword = now;
        // SAFETY: the session, the profile and the setting.
        ok(
            unsafe { (api.set_setting)(session.handle, profile, &mut *setting) },
            "NvAPI_DRS_SetSetting",
        )?;
    }
    if added || now != before {
        // SAFETY: the session.
        ok(
            unsafe { (api.save_settings)(session.handle) },
            "NvAPI_DRS_SaveSettings",
        )?;
    }
    Ok(Done { added, before, now })
}

/// Before the host device is made: the setting is in this program's driver
/// profile from here on (the module's comment). What was found or done is
/// said in one line; a failure leaves the steps to the user.
pub(crate) fn apply() {
    if crate::host::on_wine() {
        return;
    }
    let api = match load() {
        Ok(api) => api,
        Err(why) => {
            tracing::debug!(
                why,
                "NVIDIA driver profile: nothing set, no NVAPI driver settings here"
            );
            return;
        }
    };
    match write(&api) {
        Ok(done) => tracing::info!("NVIDIA driver profile: {}", said(&done)),
        Err(why) => tracing::warn!(
            setting = format_args!("{SETTING:#010x}"),
            size = format_args!("{SIZE:#010x}"),
            why,
            "NVIDIA driver profile: the shader heap setting could not be written, and the driver's heap for \
             shaders stays at its default size: the device is removed once the pipelines made fill it"
        ),
    }
}

/// `tempo nv-profile`: the write [`apply`] makes at each start, made once
/// on its own, so that it can be run as administrator (the driver takes a
/// change of its profiles from no other program). Says what was found or
/// done.
pub fn set() -> Result<String, String> {
    if crate::host::on_wine() {
        return Err("under Wine: its driver has no profiles".to_owned());
    }
    let api = load().map_err(|why| format!("no NVAPI driver settings here: {why}"))?;
    write(&api).map(|done| said(&done))
}

/// What a write found or did, in one sentence.
fn said(done: &Done) -> String {
    let Done { added, before, now } = *done;
    let setting = format!("{SETTING:#010x}");
    if !added && before == now {
        return format!("the shader heap setting {setting} is set ({now:#010x})");
    }
    let into = if added {
        format!(", the program put into the profile \"{PROFILE}\"")
    } else {
        String::new()
    };
    format!(
        "the shader heap setting {setting} was written for this program ({before:#010x} -> {now:#010x}{into}); \
         a start after this one has it"
    )
}
