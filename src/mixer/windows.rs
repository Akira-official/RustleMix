//! Devices and volumes through Windows audio sessions.

use super::{AppSession, Device, Fader, MixPlan, SYSTEM_SOUNDS};
use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use ::windows::Win32::Foundation::CloseHandle;
use ::windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use ::windows::Win32::Media::Audio::*;
use ::windows::Win32::System::Com::*;
use ::windows::Win32::System::Threading::*;
use ::windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY};
use ::windows::Win32::UI::WindowsAndMessaging::*;
use ::windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use ::windows::Win32::System::Variant::VT_LPWSTR;
use ::windows::core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, PWSTR, Result};

/// App name, process id and the Windows object that controls its sound.
type Sounding = (String, u32, IAudioSessionControl2);

/// COM must be ready on the calling thread; `Mixer::new` takes care of that.
pub struct Mixer {
    devices: IMMDeviceEnumerator,
    /// Sessions that already had the user's remembered level applied.
    greeted: RefCell<HashSet<String>>,
    /// Listing every output takes a while, so the result is kept for a moment.
    known: RefCell<(Option<Instant>, Vec<Sounding>)>,
}

const FRIENDLY_NAME: PROPERTYKEY =
    PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

impl Mixer {
    pub fn new() -> Result<Self> {
        unsafe {
            // An error here means the thread already has COM in another mode, which is fine.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            Ok(Mixer { devices: CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?, greeted: RefCell::default(), known: RefCell::default() })
        }
    }

    /// Windows needs a driver for virtual devices, so there are none to make.
    pub fn make_cables(&self) {}

    pub fn drop_cables(&self) {}

    pub fn drop_cables_of(&self, _pid: u32) -> bool {
        true
    }

    /// Whether a virtual output's own volume also turns down what is captured from it.
    pub fn carrier_fades(&self) -> bool {
        true
    }

    fn active(&self, flow: EDataFlow) -> Result<Vec<IMMDevice>> {
        unsafe {
            let list = self.devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            (0..list.GetCount()?).map(|i| list.Item(i)).collect()
        }
    }

    pub fn list(&self, input: bool) -> Vec<Device> {
        let read = |d: IMMDevice| unsafe {
            let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&FRIENDLY_NAME)?.to_string();
            Ok::<_, ::windows::core::Error>(Device { id: id_of(&d)?, name })
        };
        let all = self.active(if input { eCapture } else { eRender }).unwrap_or_default();
        all.into_iter().filter_map(|d| read(d).ok()).collect()
    }

    pub fn default_id(&self, input: bool, calls: bool) -> Option<String> {
        let role = if calls { eCommunications } else { eMultimedia };
        unsafe { id_of(&self.devices.GetDefaultAudioEndpoint(if input { eCapture } else { eRender }, role).ok()?).ok() }
    }

    /// Make a device the Windows default. Windows has no documented call for
    /// this, so it uses the one its own sound settings have used since Vista.
    pub fn set_default(&self, id: &str, calls: bool) -> Result<()> {
        type SetDefault = unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT;
        let id = HSTRING::from(id);
        let roles = if calls { &[eCommunications][..] } else { &[eConsole, eMultimedia][..] };
        unsafe {
            // Three IUnknown slots, then ten methods, then SetDefaultEndpoint.
            let (policy, table) = policy()?;
            let set: SetDefault = std::mem::transmute(*table.add(13));
            roles.iter().try_for_each(|role| set(policy.as_raw(), PCWSTR(id.as_ptr()), *role).ok())
        }
    }

    /// Change the first part of a device's name, as the Windows sound panel does.
    pub fn rename(&self, id: &str, name: &str) -> Result<()> {
        type SetValue = unsafe extern "system" fn(*mut c_void, PCWSTR, BOOL, *const PROPERTYKEY, *mut PROPVARIANT) -> HRESULT;
        const DESCRIPTION: PROPERTYKEY = PROPERTYKEY { fmtid: FRIENDLY_NAME.fmtid, pid: 2 };
        let id = HSTRING::from(id);
        let mut text: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // Names must be stored as LPWSTR; the easy conversion makes a BSTR,
        // which Windows cannot read back. The text stays ours, so never drop
        // the value, as that would free it.
        let mut value = ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    Anonymous: PROPVARIANT_0_0_0 { pwszVal: PWSTR(text.as_mut_ptr()) },
                    ..Default::default()
                }),
            },
        });
        unsafe {
            let (policy, table) = policy()?;
            let set: SetValue = std::mem::transmute(*table.add(12));
            set(policy.as_raw(), PCWSTR(id.as_ptr()), BOOL(0), &DESCRIPTION, &mut *value).ok()
        }
    }

    fn volume_of(&self, id: &str) -> Result<IAudioEndpointVolume> {
        unsafe { self.devices.GetDevice(&HSTRING::from(id))?.Activate(CLSCTX_ALL, None) }
    }

    pub fn device_level(&self, id: &str) -> Result<Fader> {
        let v = self.volume_of(id)?;
        unsafe { Ok(Fader { volume: v.GetMasterVolumeLevelScalar()?, muted: v.GetMute()?.as_bool() }) }
    }

    /// How far a device's volume turns its sound down, in dB (0 is full).
    pub fn device_db(&self, id: &str) -> Result<f32> {
        unsafe { self.volume_of(id)?.GetMasterVolumeLevel() }
    }

    pub fn set_device_level(&self, id: &str, fader: Fader) -> Result<()> {
        let v = self.volume_of(id)?;
        unsafe {
            v.SetMasterVolumeLevelScalar(fader.volume.clamp(0.0, 1.0), std::ptr::null())?;
            v.SetMute(fader.muted, std::ptr::null())
        }
    }

    fn output(&self) -> Result<IMMDevice> {
        unsafe { self.devices.GetDefaultAudioEndpoint(eRender, eMultimedia) }
    }

    pub fn master(&self) -> Result<Fader> {
        unsafe {
            let v: IAudioEndpointVolume = self.output()?.Activate(CLSCTX_ALL, None)?;
            Ok(Fader { volume: v.GetMasterVolumeLevelScalar()?, muted: v.GetMute()?.as_bool() })
        }
    }

    pub fn set_master(&self, fader: Fader) -> Result<()> {
        unsafe {
            let v: IAudioEndpointVolume = self.output()?.Activate(CLSCTX_ALL, None)?;
            v.SetMasterVolumeLevelScalar(fader.volume.clamp(0.0, 1.0), std::ptr::null())?;
            v.SetMute(fader.muted, std::ptr::null())
        }
    }

    fn mic_volume(&self) -> Result<IAudioEndpointVolume> {
        unsafe { self.devices.GetDefaultAudioEndpoint(eCapture, eCommunications)?.Activate(CLSCTX_ALL, None) }
    }

    pub fn mic(&self) -> Result<Fader> {
        let v = self.mic_volume()?;
        unsafe { Ok(Fader { volume: v.GetMasterVolumeLevelScalar()?, muted: v.GetMute()?.as_bool() }) }
    }

    pub fn set_mic(&self, fader: Fader) -> Result<()> {
        let v = self.mic_volume()?;
        unsafe {
            v.SetMasterVolumeLevelScalar(fader.volume.clamp(0.0, 1.0), std::ptr::null())?;
            v.SetMute(fader.muted, std::ptr::null())
        }
    }

    /// Flip the default microphone's mute and return the new state.
    pub fn toggle_mic(&self) -> Result<bool> {
        unsafe {
            let v = self.mic_volume()?;
            let muted = !v.GetMute()?.as_bool();
            v.SetMute(muted, std::ptr::null())?;
            Ok(muted)
        }
    }

    /// Apps recording from this microphone right now, except RustleMix itself.
    pub fn listeners(&self, id: &str) -> Vec<String> {
        let read = || unsafe {
            let manager: IAudioSessionManager2 = self.devices.GetDevice(&HSTRING::from(id))?.Activate(CLSCTX_ALL, None)?;
            let list = manager.GetSessionEnumerator()?;
            let mut found = vec![];
            for i in 0..list.GetCount()? {
                let control: IAudioSessionControl2 = list.GetSession(i)?.cast()?;
                let pid = control.GetProcessId().unwrap_or(0);
                if pid != 0 && pid != std::process::id() && control.GetState()? == AudioSessionStateActive {
                    found.extend(exe_name(pid).map(|n| n.trim_end_matches(".exe").to_owned()));
                }
            }
            found.sort();
            found.dedup();
            Ok::<_, ::windows::core::Error>(found)
        };
        read().unwrap_or_default()
    }

    /// Every app's sound on every output, except RustleMix itself.
    fn find_sessions(&self) -> Result<Vec<Sounding>> {
        let mut found = vec![];
        for device in self.active(eRender)? {
            unsafe {
                let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let list = manager.GetSessionEnumerator()?;
                for i in 0..list.GetCount()? {
                    let Ok(control) = list.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else {
                        continue;
                    };
                    let pid = control.GetProcessId().unwrap_or(0);
                    if pid == std::process::id() || control.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                        continue;
                    }
                    let exe = if pid == 0 { Some(SYSTEM_SOUNDS.to_owned()) } else { exe_name(pid) };
                    // Part of Windows, not an app.
                    let exe = exe.filter(|e| !e.eq_ignore_ascii_case("audiodg.exe"));
                    found.extend(exe.map(|exe| (exe, pid, control)));
                }
            }
        }
        Ok(found)
    }

    fn each(&self, mut visit: impl FnMut(&str, u32, &IAudioSessionControl2) -> Result<()>) -> Result<()> {
        let mut known = self.known.borrow_mut();
        if known.0.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            *known = (Some(Instant::now()), self.find_sessions()?);
        }
        for (exe, pid, control) in &known.1 {
            // An app can close between listing and use, so skip it rather than fail.
            let _ = visit(exe, *pid, control);
        }
        Ok(())
    }

    pub fn sessions(&self) -> Result<Vec<AppSession>> {
        let mut found = Vec::new();
        self.each(|exe, pid, control| unsafe {
            let v: ISimpleAudioVolume = control.cast()?;
            let peak = control.cast::<IAudioMeterInformation>().and_then(|m| m.GetPeakValue()).unwrap_or(0.0);
            found.push(AppSession {
                exe: exe.to_owned(),
                pid,
                volume: v.GetMasterVolume()?,
                muted: v.GetMute()?.as_bool(),
                peak,
            });
            Ok(())
        })?;
        found.sort_by_key(|s| (s.exe.to_lowercase(), s.pid));
        Ok(found)
    }

    pub fn set_app(&self, pid: u32, fader: Fader) -> Result<()> {
        self.each(|_, id, control| if id == pid { write(control, fader) } else { Ok(()) })
    }

    /// Push group levels, and the user's own app levels, to every app. With the
    /// group mix off, each app is set only once, when its sound first appears,
    /// so changes made in Windows or in the app itself are left alone.
    pub fn apply(&self, plan: &MixPlan) -> Result<()> {
        if !plan.on && plan.levels.is_empty() {
            return Ok(());
        }
        let mut greeted = self.greeted.borrow_mut();
        self.each(|exe, _, control| {
            let own = plan.app_level(exe);
            if plan.on {
                let (group, own) = (plan.level(plan.group_of(exe)), own.unwrap_or_default());
                return write(control, Fader { volume: group.volume * own.volume, muted: group.muted || own.muted });
            }
            let id = unsafe { take_text(control.GetSessionInstanceIdentifier()?) };
            match own {
                Some(own) if greeted.insert(id) => write(control, own),
                _ => Ok(()),
            }
        })
    }
}

/// The object behind Windows' own sound settings, and its method table.
unsafe fn policy() -> Result<(IUnknown, *const *const c_void)> {
    const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const POLICY: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    unsafe {
        let client: IUnknown = CoCreateInstance(&CLIENT, None, CLSCTX_ALL)?;
        let mut raw = std::ptr::null_mut();
        client.query(&POLICY, &mut raw).ok()?;
        // Owns the reference, so it is released on every path out.
        let policy = IUnknown::from_raw(raw);
        let table = *policy.as_raw().cast::<*const *const c_void>();
        Ok((policy, table))
    }
}

unsafe fn take_text(text: PWSTR) -> String {
    unsafe {
        let out = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        out
    }
}

fn id_of(device: &IMMDevice) -> Result<String> {
    unsafe { Ok(take_text(device.GetId()?)) }
}

/// Names of apps with a window open, whether or not they play sound.
pub fn open_apps() -> Vec<String> {
    unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> BOOL {
        unsafe {
            let pids = &mut *(found.0 as *mut HashSet<u32>);
            let tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            if IsWindowVisible(window).as_bool() && GetWindowTextLengthW(window) > 0 && !tool {
                let mut pid = 0;
                GetWindowThreadProcessId(window, Some(&mut pid));
                pids.insert(pid);
            }
        }
        BOOL(1)
    }
    let mut pids = HashSet::<u32>::new();
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&raw mut pids as isize));
    }
    pids.remove(&std::process::id());
    let shell = ["explorer.exe", "applicationframehost.exe", "textinputhost.exe", "systemsettings.exe", "shellexperiencehost.exe", "searchhost.exe"];
    let mut names: Vec<String> = pids.into_iter().filter_map(exe_name).filter(|n| !shell.contains(&n.to_lowercase().as_str())).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by_key(|n| n.to_lowercase());
    names
}

fn write(control: &IAudioSessionControl2, fader: Fader) -> Result<()> {
    unsafe {
        let v: ISimpleAudioVolume = control.cast()?;
        v.SetMasterVolume(fader.volume.clamp(0.0, 1.0), std::ptr::null())?;
        v.SetMute(fader.muted, std::ptr::null())
    }
}

pub fn exe_name(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        read.ok()?;
        String::from_utf16_lossy(&path[..len as usize]).rsplit('\\').next().map(str::to_owned)
    }
}
