//! System status for the menu bar: the network, the output volume, and the
//! buttons the user has turned on for the Windows taskbar.
//!
//! Nothing here polls. Windows reports network and volume changes through
//! callbacks on its own threads; they only post `message` to the bar's window,
//! which then reads the new state on its UI thread.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use windows::{
    Networking::Connectivity::{
        NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
    },
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, PROPERTYKEY, S_OK, WPARAM},
        Media::Audio::{
            AUDIO_VOLUME_NOTIFICATION_DATA, AudioSessionStateActive, AudioSessionStateInactive,
            DEVICE_STATE, EDataFlow, ERole,
            Endpoints::{
                IAudioEndpointVolume, IAudioEndpointVolumeCallback,
                IAudioEndpointVolumeCallback_Impl,
            },
            IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionManager2,
            IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
            ISimpleAudioVolume, MMDeviceEnumerator, eConsole, eRender,
        },
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
            Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW},
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{HSTRING, Interface, PCWSTR, PWSTR, Result, implement, w},
};

pub(crate) fn notify(window: isize, message: u32) {
    // SAFETY: Only posts a message; a window that no longer exists ignores it.
    unsafe {
        let _ = PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(0));
    }
}

/* ---------------------------------------------------------------- Network */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    Offline,
    /// Offline because airplane mode is on. Turning Wi-Fi back on while in
    /// airplane mode connects as usual, and that connection is shown instead.
    Airplane,
    Ethernet,
    /// Signal strength from 1 to 4 bars, and whether connected to internet.
    Wifi {
        bars: u8,
        has_internet: bool,
    },
}

/// The connection Windows uses to reach the internet.
#[must_use]
pub fn network() -> Network {
    let offline = || {
        if airplane_mode() {
            Network::Airplane
        } else {
            Network::Offline
        }
    };
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        return offline();
    };
    let level = profile
        .GetNetworkConnectivityLevel()
        .unwrap_or(NetworkConnectivityLevel::None);
    if level == NetworkConnectivityLevel::None {
        return offline();
    }
    let has_internet = level == NetworkConnectivityLevel::InternetAccess;
    if profile.IsWlanConnectionProfile().unwrap_or(false) {
        // Windows reports 0 to 5 bars; the glyphs have 4 steps.
        let reported = profile
            .GetSignalBars()
            .and_then(|bars| bars.Value())
            .unwrap_or(5);
        let bars = (u32::from(reported.min(5)) * 4).div_ceil(5).max(1) as u8;
        Network::Wifi { bars, has_internet }
    } else {
        Network::Ethernet
    }
}

/// Posts `message` to `window` whenever the network changes.
pub struct NetworkWatch {
    token: i64,
}

impl NetworkWatch {
    #[must_use]
    pub fn new(window: isize, message: u32) -> Option<Self> {
        let handler = NetworkStatusChangedEventHandler::new(move |_| {
            notify(window, message);
            Ok(())
        });
        NetworkInformation::NetworkStatusChanged(&handler)
            .ok()
            .map(|token| Self { token })
    }
}

impl Drop for NetworkWatch {
    fn drop(&mut self) {
        let _ = NetworkInformation::RemoveNetworkStatusChanged(self.token);
    }
}

/// Where Windows' radio management service records airplane mode, the same
/// on Windows 10 and 11. The key's default value is 1 while it is on. Any
/// user may read and watch it; a missing key reads as off.
const RADIO_STATE: PCWSTR =
    w!(r"SYSTEM\CurrentControlSet\Control\RadioManagement\SystemRadioState");

fn airplane_mode() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: Reads one DWORD into a local buffer of the given size.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            RADIO_STATE,
            PCWSTR::null(),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && value == 1
}

/// Posts `message` when airplane mode is turned on or off. Turning it on
/// while already offline changes no connection, so the network watch alone
/// would miss it.
#[must_use]
pub fn watch_airplane_mode(hwnd: isize, message: u32) -> Option<crate::watch::RegistryWatch> {
    crate::watch::RegistryWatch::new_in(HKEY_LOCAL_MACHINE, RADIO_STATE, false, hwnd, message)
}

/* ----------------------------------------------------------------- Volume */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub muted: bool,
    /// 0 (silent) to 3 (loud): the steps the speaker glyph has.
    pub level: u8,
    /// Precise endpoint reading, retained for the music popup slider.
    pub percent: u8,
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeChanged {
    window: isize,
    message: u32,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeChanged_Impl {
    fn OnNotify(&self, _data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        notify(self.window, self.message);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceChanged {
    window: isize,
    message: u32,
    default_changed: Arc<AtomicBool>,
}

impl IMMNotificationClient_Impl for DeviceChanged_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            self.default_changed.store(true, Ordering::Release);
            notify(self.window, self.message);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// The default speakers' volume, followed across device changes.
pub struct AudioWatch {
    default_changed: Arc<AtomicBool>,
    enumerator: IMMDeviceEnumerator,
    devices: IMMNotificationClient,
    /// Current default device, its volume control and our callback on it.
    endpoint: Option<(String, IAudioEndpointVolume, IAudioEndpointVolumeCallback)>,
    window: isize,
    message: u32,
}

impl AudioWatch {
    /// Must be created on a thread with COM initialized (the UI thread).
    #[must_use]
    pub fn new(window: isize, message: u32) -> Option<Self> {
        // SAFETY: COM is initialized on this thread; the enumerator and the
        // registered client are released in `Drop`.
        let default_changed = Arc::new(AtomicBool::new(false));
        let (enumerator, devices) = unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let devices: IMMNotificationClient = DeviceChanged {
                window,
                message,
                default_changed: default_changed.clone(),
            }
            .into();
            enumerator
                .RegisterEndpointNotificationCallback(&devices)
                .ok()?;
            (enumerator, devices)
        };
        Some(Self {
            default_changed,
            enumerator,
            devices,
            endpoint: None,
            window,
            message,
        })
    }

    pub fn take_default_changed(&self) -> bool {
        self.default_changed.swap(false, Ordering::AcqRel)
    }

    /// Current volume of the default speakers, or `None` without any.
    pub fn volume(&mut self) -> Option<Volume> {
        self.follow_default();
        let (_, endpoint, _) = self.endpoint.as_ref()?;
        // SAFETY: Plain queries on a live COM object.
        let (level, muted) = unsafe {
            (
                endpoint.GetMasterVolumeLevelScalar().ok()?,
                endpoint.GetMute().ok()?.as_bool(),
            )
        };
        let percent = (level.clamp(0.0, 1.0) * 100.0).round() as u8;
        let level = match level {
            l if l < 0.01 => 0,
            l if l < 0.34 => 1,
            l if l < 0.67 => 2,
            _ => 3,
        };
        Some(Volume {
            muted,
            level,
            percent,
        })
    }

    /// Uses the watched default output; the existing callback updates all UI.
    pub fn set_percent(&mut self, percent: u8) -> Result<()> {
        self.follow_default();
        let (_, endpoint, _) = self.endpoint.as_ref().ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        // SAFETY: The endpoint belongs to this COM-initialized thread. The
        // event context is optional. No waits, enumeration or new watcher.
        unsafe {
            endpoint.SetMasterVolumeLevelScalar(
                f32::from(percent.min(100)) / 100.0,
                std::ptr::null(),
            )?;
            if percent > 0 && endpoint.GetMute()?.as_bool() {
                endpoint.SetMute(false, std::ptr::null())?;
            }
        }
        Ok(())
    }

    pub fn toggle_mute(&mut self) -> Result<()> {
        self.follow_default();
        let (_, endpoint, _) = self.endpoint.as_ref().ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        // SAFETY: Read and update our current, live endpoint on its apartment.
        unsafe { endpoint.SetMute(!endpoint.GetMute()?.as_bool(), std::ptr::null()) }
    }

    /// Moves the volume callback to the default device if it changed.
    fn follow_default(&mut self) {
        // SAFETY: COM calls on live objects; the id string is freed with
        // CoTaskMemFree as the API requires.
        unsafe {
            let Ok(device) = self.enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
                self.unbind();
                return;
            };
            let Ok(raw) = device.GetId() else {
                return;
            };
            let id = raw.to_string().unwrap_or_default();
            CoTaskMemFree(Some(raw.0.cast()));
            if self
                .endpoint
                .as_ref()
                .is_some_and(|(current, ..)| *current == id)
            {
                return;
            }
            self.unbind();
            let Ok(endpoint) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else {
                return;
            };
            let callback: IAudioEndpointVolumeCallback = VolumeChanged {
                window: self.window,
                message: self.message,
            }
            .into();
            if endpoint.RegisterControlChangeNotify(&callback).is_ok() {
                self.endpoint = Some((id, endpoint, callback));
            }
        }
    }

    fn unbind(&mut self) {
        if let Some((_, endpoint, callback)) = self.endpoint.take() {
            // SAFETY: Unregisters the callback registered on this endpoint.
            unsafe {
                let _ = endpoint.UnregisterControlChangeNotify(&callback);
            }
        }
    }
}

impl Drop for AudioWatch {
    fn drop(&mut self) {
        self.unbind();
        // SAFETY: Unregisters the client registered in `new`.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.devices);
        }
    }
}

/* ------------------------------------------------------ App audio mixer */

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppAudioSession {
    pub name: String,
    pub pids: Vec<u32>,
    pub percent: u8,
    pub muted: bool,
    pub active: bool,
    pub exe_path: Option<String>,
}

#[derive(Clone, Debug)]
struct RawAppSession {
    name: String,
    pid: u32,
    percent: u8,
    muted: bool,
    active: bool,
    exe_path: Option<String>,
}

fn aggregate_app_sessions(raw: Vec<RawAppSession>) -> Vec<AppAudioSession> {
    let mut grouped: Vec<(String, AppAudioSession)> = Vec::new();
    for entry in raw {
        let trimmed = entry.name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_ascii_lowercase();
        let percent = entry.percent.min(100);
        if let Some((_, existing)) = grouped.iter_mut().find(|(k, _)| *k == key) {
            if !existing.pids.contains(&entry.pid) {
                existing.pids.push(entry.pid);
            }
            if existing.exe_path.is_none() && entry.exe_path.is_some() {
                existing.exe_path = entry.exe_path;
            }
            if entry.active && !existing.active {
                existing.percent = percent;
                existing.muted = entry.muted;
                existing.active = true;
            }
        } else {
            grouped.push((
                key,
                AppAudioSession {
                    name: trimmed.to_owned(),
                    pids: vec![entry.pid],
                    percent,
                    muted: entry.muted,
                    active: entry.active,
                    exe_path: entry.exe_path,
                },
            ));
        }
    }
    let mut out: Vec<AppAudioSession> = grouped.into_iter().map(|(_, s)| s).collect();
    out.sort_by(|a, b| {
        b.active.cmp(&a.active).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    out
}

fn process_info(pid: u32) -> Option<(String, String)> {
    if pid == 0 {
        return None;
    }
    // SAFETY: Read-only limited query for executable path; handle is closed immediately.
    let path = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))?
    };
    let name = crate::names::display_name(&path);
    if name.trim().is_empty() {
        return None;
    }
    Some((path, name))
}

fn default_session_enumerator() -> Option<IAudioSessionEnumerator> {
    // SAFETY: CoreAudio enumeration on a COM-initialized thread.
    unsafe {
        let enumerator =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .ok()?;
        let endpoint = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let manager: IAudioSessionManager2 = endpoint.Activate(CLSCTX_ALL, None).ok()?;
        manager.GetSessionEnumerator().ok()
    }
}

/// Lists non-system application audio sessions on the default render endpoint,
/// grouped by app name and ordered active-first.
#[must_use]
pub fn list_app_audio_sessions() -> Vec<AppAudioSession> {
    let Some(sessions) = default_session_enumerator() else {
        return Vec::new();
    };
    // SAFETY: Enumerates active/inactive CoreAudio sessions and frees COM strings.
    unsafe {
        let Ok(count) = sessions.GetCount() else {
            return Vec::new();
        };
        let mut raw = Vec::new();
        for idx in 0..count {
            let Ok(ctrl) = sessions.GetSession(idx) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if ctrl2.IsSystemSoundsSession() == S_OK {
                continue;
            }
            let Ok(state) = ctrl2.GetState() else {
                continue;
            };
            let active = if state == AudioSessionStateActive {
                true
            } else if state == AudioSessionStateInactive {
                false
            } else {
                continue;
            };
            let Ok(pid) = ctrl2.GetProcessId() else {
                continue;
            };
            if pid == 0 {
                continue;
            }
            let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let scalar = vol.GetMasterVolume().unwrap_or(1.0).clamp(0.0, 1.0);
            let muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            let info = process_info(pid);
            let exe_path = info.as_ref().map(|(path, _)| path.clone());
            let name = info
                .map(|(_, name)| name)
                .or_else(|| {
                    let raw_name = ctrl2.GetDisplayName().ok()?;
                    let text = raw_name.to_string().ok();
                    CoTaskMemFree(Some(raw_name.0.cast()));
                    text.filter(|s| !s.trim().is_empty() && !s.starts_with('@'))
                })
                .unwrap_or_else(|| format!("App {pid}"));
            raw.push(RawAppSession {
                name,
                pid,
                percent: (scalar * 100.0).round() as u8,
                muted,
                active,
                exe_path,
            });
        }
        aggregate_app_sessions(raw)
    }
}

fn update_app_audio_sessions(
    pids: &[u32],
    mut apply: impl FnMut(&ISimpleAudioVolume) -> bool,
) -> bool {
    if pids.is_empty() {
        return false;
    }
    let Some(sessions) = default_session_enumerator() else {
        return false;
    };
    let mut updated = false;
    // SAFETY: Iterates live CoreAudio sessions on matching PIDs.
    unsafe {
        let Ok(count) = sessions.GetCount() else {
            return false;
        };
        for idx in 0..count {
            let Ok(ctrl) = sessions.GetSession(idx) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(pid) = ctrl2.GetProcessId() else {
                continue;
            };
            if pids.contains(&pid)
                && let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>()
                && apply(&vol)
            {
                updated = true;
            }
        }
    }
    updated
}

#[must_use]
pub fn set_app_audio_volume(pids: &[u32], percent: u8) -> bool {
    let scalar = f32::from(percent.min(100)) / 100.0;
    update_app_audio_sessions(pids, |vol| {
        // SAFETY: Valid COM pointer on the live enumerator.
        unsafe {
            let ok = vol.SetMasterVolume(scalar, core::ptr::null()).is_ok();
            if percent > 0 {
                let _ = vol.SetMute(false, core::ptr::null());
            }
            ok
        }
    })
}

#[must_use]
pub fn set_app_audio_mute(pids: &[u32], muted: bool) -> bool {
    update_app_audio_sessions(pids, |vol| {
        // SAFETY: Valid COM pointer on the live enumerator.
        unsafe { vol.SetMute(muted, core::ptr::null()).is_ok() }
    })
}

/// Resolve a media session by its Windows source identity, never by its
/// localized display name. Unknown and ambiguous applications expose no slider.
fn media_controls(source: &str) -> Vec<(String, ISimpleAudioVolume)> {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    let source = source.trim();
    let source = source.strip_prefix("shell:AppsFolder\\").unwrap_or(source);
    if source.is_empty() { return Vec::new(); }
    let Some(sessions) = default_session_enumerator() else { return Vec::new(); };
    let mut exact = Vec::new();
    let mut by_exe = Vec::new();
    // SAFETY: Called on the media MTA; only live, non-system CoreAudio
    // controls and read-only process identity queries are used.
    unsafe {
        let Ok(count) = sessions.GetCount() else { return Vec::new(); };
        for idx in 0..count {
            let Ok(ctrl) = sessions.GetSession(idx) else { continue; };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else { continue; };
            if ctrl2.IsSystemSoundsSession() == S_OK { continue; }
            let Ok(state) = ctrl2.GetState() else { continue; };
            if state != AudioSessionStateActive && state != AudioSessionStateInactive { continue; }
            let Ok(pid) = ctrl2.GetProcessId() else { continue; };
            if pid == 0 { continue; }
            let Ok(volume) = ctrl.cast::<ISimpleAudioVolume>() else { continue; };
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { continue; };
            let mut buffer = [0u16; 1024];
            let mut len = buffer.len() as u32;
            let aumid = GetApplicationUserModelId(process, &mut len, Some(PWSTR(buffer.as_mut_ptr())))
                .is_ok().then(|| String::from_utf16_lossy(&buffer[..len.saturating_sub(1) as usize]));
            len = buffer.len() as u32;
            let path = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len)
                .is_ok().then(|| String::from_utf16_lossy(&buffer[..len as usize]));
            let _ = CloseHandle(process);
            if aumid.as_ref().is_some_and(|id| source.eq_ignore_ascii_case(id))
                || path.as_ref().is_some_and(|path| source.eq_ignore_ascii_case(path)) {
                exact.push((path.unwrap_or_default().to_ascii_lowercase(), volume));
            } else if let Some(path) = path
                && !source.contains(['\\', '/', ':', '!'])
                && std::path::Path::new(&path).file_name().and_then(|name| name.to_str())
                    .is_some_and(|name| name.eq_ignore_ascii_case(source)
                        || name.strip_suffix(".exe").is_some_and(|stem| stem.eq_ignore_ascii_case(source)))
            {
                by_exe.push((path.to_ascii_lowercase(), volume));
            }
        }
    }
    if !exact.is_empty() { return exact; }
    if let Some((first, _)) = by_exe.first()
        && by_exe.iter().all(|(path, _)| path == first) {
        return by_exe;
    }
    Vec::new()
}

/// Spotify's player gain and Windows' audio-session gain are separate.
/// Use a writable, unambiguous native accessibility slider when available,
/// without keyboard injection, account tokens, or changing other sessions.
/// The audio mixer remains a fallback for unavailable app controls.
mod app_volume_slider {
    use std::{cell::RefCell, time::{Duration, Instant}};
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM},
            System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            UI::{
                Accessibility::{CUIAutomation8, IUIAutomation2, IUIAutomationRangeValuePattern,
                    TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_SliderControlTypeId,
                    UIA_RangeValuePatternId},
                WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
            },
        },
        core::BOOL,
    };

    type Slider = IUIAutomationRangeValuePattern;
    struct Cache {
        image: String,
        until: Instant,
        slider: Option<Slider>,
    }
    thread_local! { static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) }; }

    // Only a matched Spotify process; browser tabs and other arbitrary
    // sliders (seek, equalizer, video volume) must never be manipulated.
    pub(super) fn matched_image(controls: &[(String, super::ISimpleAudioVolume)]) -> Option<&str> {
        let image = controls.first()?.0.as_str();
        if !image.rsplit(['\\', '/']).next()?.eq_ignore_ascii_case("Spotify.exe")
            || !controls.iter().all(|(path, _)| path == image) { return None; }
        Some(image)
    }

    fn find(image: &str) -> Option<Slider> {
        unsafe extern "system" fn collect(hwnd: HWND, context: LPARAM) -> BOOL {
            let windows = unsafe { &mut *(context.0 as *mut Vec<HWND>) };
            if unsafe { IsWindowVisible(hwnd) }.as_bool() { windows.push(hwnd); }
            true.into()
        }
        let mut windows: Vec<HWND> = Vec::new();
        // SAFETY: UIA runs on the existing background media MTA. Queries have
        // timeouts and never transfer focus to the player's window.
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&raw mut windows as isize));
            let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
            automation.SetConnectionTimeout(150).ok()?;
            automation.SetTransactionTimeout(150).ok()?;
            automation.SetAutoSetFocus(false).ok()?;
            let condition = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &UIA_SliderControlTypeId.0.into()).ok()?;
            let mut matched = None;
            for hwnd in windows {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if !crate::tracker::process_image(pid).is_some_and(|path| path.eq_ignore_ascii_case(image)) { continue; }
                let Ok(root) = automation.ElementFromHandle(hwnd) else { continue; };
                let Ok(nodes) = root.FindAll(TreeScope_Descendants, &condition) else { continue; };
                let count = nodes.Length().ok()?;
                if count > 64 { return None; }
                for index in 0..count {
                    let node = nodes.GetElement(index).ok()?;
                    let name = node.CurrentName().ok()?.to_string();
                    if !name.trim().eq_ignore_ascii_case("Volume") { continue; }
                    if !node.CurrentIsEnabled().ok()?.as_bool() { continue; }
                    let Ok(slider) = node.GetCurrentPatternAs::<Slider>(UIA_RangeValuePatternId) else { continue; };
                    if slider.CurrentIsReadOnly().ok()?.as_bool() { continue; }
                    if matched.is_some() { return None; }
                    matched = Some(slider);
                }
            }
            matched
        }
    }

    fn invalidate() {
        CACHE.with(|cache| *cache.borrow_mut() = None);
    }

    fn slider(image: &str) -> Option<Slider> {
        CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if let Some(entry) = cache.as_ref()
                && entry.image == image && Instant::now() < entry.until
            {
                return entry.slider.clone();
            }
            let slider = find(image);
            // Avoid a cross-process tree search on every frame/drag update;
            // retry missing controls when the player window becomes available.
            *cache = Some(Cache {
                image: image.to_owned(), until: Instant::now() + Duration::from_secs(5),
                slider: slider.clone(),
            });
            slider
        })
    }

    fn range(slider: &Slider) -> Option<(f64, f64)> {
        let min = unsafe { slider.CurrentMinimum() }.ok()?;
        let max = unsafe { slider.CurrentMaximum() }.ok()?;
        (min.is_finite() && max.is_finite() && max > min).then_some((min, max))
    }

    pub(super) fn read(image: &str) -> Option<u8> {
        let slider = slider(image)?;
        let value = range(&slider).and_then(|(min, max)| {
            let value = unsafe { slider.CurrentValue() }.ok()?;
            value.is_finite().then(|| ((value - min) / (max - min) * 100.0).clamp(0.0, 100.0).round() as u8)
        });
        if value.is_none() { invalidate(); }
        value
    }

    pub(super) fn set(image: &str, percent: u8) -> bool {
        let Some(slider) = slider(image) else { return false; };
        let success = range(&slider).is_some_and(|(min, max)| {
            let value = min + (max - min) * f64::from(percent.min(100)) / 100.0;
            unsafe { slider.SetValue(value) }.is_ok()
        });
        if !success {
            CACHE.with(|cache| *cache.borrow_mut() = Some(Cache {
                image: image.to_owned(), until: Instant::now() + Duration::from_secs(5), slider: None,
            }));
        }
        success
    }
}

pub fn media_app_volume(source: &str) -> Option<Volume> {
    let controls = media_controls(source);
    let (_, volume) = controls.first()?;
    // SAFETY: The control is a live COM object on this apartment.
    unsafe {
        let percent = app_volume_slider::matched_image(&controls).and_then(app_volume_slider::read)
            .or_else(|| volume.GetMasterVolume().ok().map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as u8))?;
        let muted = volume.GetMute().ok()?.as_bool();
        Some(Volume { percent, muted, level: if muted || percent == 0 { 0 } else { 1 + (percent - 1) / 34 } })
    }
}

pub fn change_media_app_volume(source: &str, percent: Option<u8>) {
    let controls = media_controls(source);
    let native = percent.is_some_and(|percent| app_volume_slider::matched_image(&controls)
        .is_some_and(|image| app_volume_slider::set(image, percent)));
    // SAFETY: All controls were matched against the source identity above.
    unsafe {
        let muted = controls.first().and_then(|(_, v)| v.GetMute().ok()).map(|v| !v.as_bool());
        for (_, control) in controls {
            if let Some(percent) = percent {
                // Don't apply two gains when the actual app slider is writable.
                if !native {
                    let _ = control.SetMasterVolume(f32::from(percent.min(100)) / 100.0, core::ptr::null());
                }
                if percent > 0 { let _ = control.SetMute(false, core::ptr::null()); }
            } else if let Some(muted) = muted {
                let _ = control.SetMute(muted, core::ptr::null());
            }
        }
    }
}

/* ------------------------------------------------------ Taskbar buttons */

/// Cached physical container of the default output. Query from a background
/// reader with COM initialized; a source failure is not a device disconnect.
#[must_use]
pub fn default_audio_container() -> Option<String> {
    use windows::Win32::{
        Foundation::PROPERTYKEY,
        System::Com::{
            STGM_READ,
            StructuredStorage::{PropVariantClear, PropVariantToGUID},
        },
    };
    const CONTAINER: PROPERTYKEY = PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
        pid: 2,
    };
    // SAFETY: Read-only Core Audio property store. Its allocated variant is
    // cleared on both success and conversion failure before returning.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let store = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()?
            .OpenPropertyStore(STGM_READ)
            .ok()?;
        let mut value = store.GetValue(&CONTAINER).ok()?;
        let id = PropVariantToGUID(&value);
        let _ = PropVariantClear(&mut value);
        id.ok().map(|id| format!("{id:?}"))
    }
}

/// The optional buttons the user has turned on in Windows Settings →
/// Personalization → Taskbar, so the menu bar offers the same ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskbarButtons {
    pub search: bool,
    pub task_view: bool,
    pub widgets: bool,
}

const ADVANCED: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
const SEARCH: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Search");

fn search_icon_visible(mode: Option<u32>) -> bool {
    // SearchboxTaskbarMode 2 is a search box, whose magnifier is already inside it.
    matches!(mode.unwrap_or(1), 1 | 3)
}

pub(crate) fn dword(key: PCWSTR, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `data` and `size` live for the call and match the requested type.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(data)
}

/// Alt+Tab also lists Microsoft Edge tabs ("Show tabs from apps"), or the
/// windows of every virtual desktop: then its list is not the open windows
/// of this desktop in order.
#[must_use]
pub fn alt_tab_lists_more_than_windows(edge_open: bool) -> bool {
    // Absent means the default: three Edge tabs, this desktop only.
    let tabs = dword(ADVANCED, "MultiTaskingAltTabFilter").unwrap_or(2) != 3;
    let all_desktops = dword(ADVANCED, "VirtualDesktopAltTabFilter").unwrap_or(1) == 0;
    (tabs && edge_open) || all_desktops
}

/// Read at startup and when Windows reports a preference change. A value
/// Windows has never written means the button is at its default, shown.
#[must_use]
pub fn taskbar_buttons() -> TaskbarButtons {
    TaskbarButtons {
        search: search_icon_visible(dword(SEARCH, "SearchboxTaskbarMode")),
        task_view: dword(ADVANCED, "ShowTaskViewButton").unwrap_or(1) != 0,
        // Windows 10 has no Widgets (its value is never written there, so it
        // would read as shown), and Win+W opens Windows Ink instead.
        widgets: crate::system::is_windows_11() && dword(ADVANCED, "TaskbarDa").unwrap_or(1) != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RawAppSession, aggregate_app_sessions, battery_percentage_for, search_icon_visible,
    };

    #[test]
    fn aggregate_app_sessions_groups_multi_pid_apps_clamps_and_sorts_active_first() {
        let sessions = aggregate_app_sessions(vec![
            RawAppSession {
                name: "Chrome".to_owned(),
                pid: 101,
                percent: 40,
                muted: false,
                active: false,
                exe_path: None,
            },
            RawAppSession {
                name: "  ".to_owned(),
                pid: 999,
                percent: 50,
                muted: false,
                active: true,
                exe_path: None,
            },
            RawAppSession {
                name: "chrome".to_owned(),
                pid: 102,
                percent: 120,
                muted: true,
                active: true,
                exe_path: Some("C:\\Chrome\\chrome.exe".to_owned()),
            },
            RawAppSession {
                name: "Spotify".to_owned(),
                pid: 201,
                percent: 80,
                muted: false,
                active: true,
                exe_path: Some("C:\\Spotify\\Spotify.exe".to_owned()),
            },
            RawAppSession {
                name: "Discord".to_owned(),
                pid: 301,
                percent: 65,
                muted: false,
                active: false,
                exe_path: None,
            },
        ]);
        assert_eq!(sessions.len(), 3);
        assert_eq!(sessions[0].name, "Chrome");
        assert_eq!(sessions[0].pids, vec![101, 102]);
        assert_eq!(sessions[0].percent, 100);
        assert!(sessions[0].muted);
        assert!(sessions[0].active);
        assert_eq!(
            sessions[0].exe_path.as_deref(),
            Some("C:\\Chrome\\chrome.exe")
        );
        assert_eq!(sessions[1].name, "Spotify");
        assert_eq!(sessions[2].name, "Discord");
        assert!(!sessions[2].active);
        assert_eq!(sessions[2].exe_path, None);
    }

    #[test]
    fn shows_search_icon_only_when_windows_displays_a_separate_icon() {
        assert!(!search_icon_visible(Some(0)));
        assert!(search_icon_visible(Some(1)));
        assert!(!search_icon_visible(Some(2)));
        assert!(search_icon_visible(Some(3)));
        assert!(search_icon_visible(None));
    }

    #[test]
    fn windows_10_shows_battery_percentage_without_reading_an_unsupported_preference() {
        assert!(battery_percentage_for(false, || {
            panic!("Windows 10 has no native percentage visibility preference")
        }));
    }

    #[test]
    fn windows_11_preserves_the_native_battery_percentage_choice_and_default() {
        for (preference, expected) in [
            (None, false),
            (Some(0), false),
            (Some(1), true),
            (Some(2), true),
        ] {
            assert_eq!(battery_percentage_for(true, || preference), expected);
        }
    }

    #[test]
    #[ignore = "Reads this PC's airplane mode key; never changes radios"]
    fn native_airplane_mode_is_readable_and_watchable_without_elevation() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WM_APP, WS_POPUP,
        };
        // SAFETY: A hidden test-owned window, destroyed below.
        let window = unsafe {
            CreateWindowExW(
                Default::default(),
                windows::core::w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        };
        let Ok(window) = window else {
            panic!("test window");
        };
        let watch = super::watch_airplane_mode(window.0 as isize, WM_APP);
        // Off on this PC; the key exists and a normal user can watch it.
        assert!(!super::airplane_mode());
        assert!(watch.is_some());
        drop(watch);
        // SAFETY: The window created above.
        unsafe {
            let _ = DestroyWindow(window);
        }
    }
}

/// The user's native taskbar badge preference. An unset value uses Windows'
/// default (enabled); the dock never writes or overrides this preference.
#[must_use]
pub fn taskbar_badges_enabled() -> bool {
    dword(ADVANCED, "TaskbarBadges").unwrap_or(1) != 0
}

/// Windows 10 has no native percentage visibility setting: show the percentage
/// automatically. Windows 11 follows its own setting, with missing/unreadable
/// meaning off. This only controls the label; a valid battery is still required.
#[must_use]
pub fn battery_percentage_enabled() -> bool {
    battery_percentage_for(crate::system::is_windows_11(), || {
        dword(ADVANCED, "IsBatteryPercentageEnabled")
    })
}

fn battery_percentage_for(windows_11: bool, read: impl FnOnce() -> Option<u32>) -> bool {
    // Short-circuit the unsupported read. Reuse the existing battery snapshot
    // and cached OS detection; no extra power queries, watcher or timer.
    !windows_11 || read().is_some_and(|value| value != 0)
}

/// Whether the user has Windows show seconds in the taskbar clock
/// (Settings → Time & language → Date & time; Taskbar behaviors on older
/// Windows 11). The menu bar clock follows the same choice.
#[must_use]
pub fn clock_seconds_enabled() -> bool {
    dword(ADVANCED, "ShowSecondsInSystemClock").is_some_and(|value| value != 0)
}

/// Reports changes to the user's taskbar preferences, including the battery
/// percentage. Uses registry notifications rather than a polling timer.
#[must_use]
pub fn watch_taskbar_settings(hwnd: isize, message: u32) -> Option<crate::watch::RegistryWatch> {
    crate::watch::RegistryWatch::new(ADVANCED, false, hwnd, message)
}

/// Search visibility lives outside Explorer's Advanced key. Listen separately
/// so changes are reflected without waiting for a clock tick or a broadcast.
#[must_use]
pub fn watch_search_settings(hwnd: isize, message: u32) -> Option<crate::watch::RegistryWatch> {
    crate::watch::RegistryWatch::new(SEARCH, false, hwnd, message)
}

/* ---------------------------------------------------------------- Privacy */

/// Where Windows records which apps use the microphone and camera, and
/// when: the source of its own privacy icons in the tray.
pub const CONSENT_STORE: windows::core::PCWSTR = windows::core::w!(
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore"
);

/// Which sensitive devices some app is using right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Privacy {
    pub microphone: bool,
    pub camera: bool,
}

// Location is left out on purpose: Widgets keeps it "in use" all the time
// for the weather, and Windows shows no icon for that.

/// Reads [`CONSENT_STORE`]. Call it when [`watch_privacy`] reports a change,
/// not on a timer.
#[must_use]
pub fn privacy() -> Privacy {
    Privacy {
        microphone: capability_in_use("microphone"),
        camera: capability_in_use("webcam"),
    }
}

/// Tells a window, by posting it `message`, when an app starts or stops
/// using the microphone or camera.
#[must_use]
pub fn watch_privacy(hwnd: isize, message: u32) -> Option<crate::watch::RegistryWatch> {
    crate::watch::RegistryWatch::new(CONSENT_STORE, true, hwnd, message)
}

/// An app is using `capability` while its key has a start time and no stop
/// time. Store apps have a key each; desktop programs sit under `NonPackaged`.
fn capability_in_use(capability: &str) -> bool {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_QWORD, RegCloseKey, RegEnumKeyExW,
        RegGetValueW, RegOpenKeyExW,
    };
    use windows::core::{HSTRING, PCWSTR, PWSTR, w};

    let in_use = |parent: HKEY, path: &str| -> bool {
        let mut key = HKEY::default();
        // SAFETY: Read-only registry walk; every opened key is closed.
        unsafe {
            if RegOpenKeyExW(parent, &HSTRING::from(path), None, KEY_READ, &mut key).is_err() {
                return false;
            }
            let mut found = false;
            let mut index = 0;
            loop {
                let mut name = [0u16; 512];
                let mut len = name.len() as u32;
                if RegEnumKeyExW(
                    key,
                    index,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
                .is_err()
                {
                    break;
                }
                index += 1;
                let read = |value: PCWSTR| {
                    let mut time = 0u64;
                    let mut size = size_of::<u64>() as u32;
                    RegGetValueW(
                        key,
                        PCWSTR(name.as_ptr()),
                        value,
                        RRF_RT_REG_QWORD,
                        None,
                        Some((&raw mut time).cast()),
                        Some(&mut size),
                    )
                    .is_ok()
                    .then_some(time)
                };
                if read(w!("LastUsedTimeStart")).is_some_and(|start| start != 0)
                    && read(w!("LastUsedTimeStop")) == Some(0)
                {
                    found = true;
                    break;
                }
            }
            let _ = RegCloseKey(key);
            found
        }
    };
    let base = format!(
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{capability}"
    );
    in_use(HKEY_CURRENT_USER, &base) || in_use(HKEY_CURRENT_USER, &format!(r"{base}\NonPackaged"))
}
