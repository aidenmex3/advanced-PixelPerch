//! The camera switch of Windows' privacy page, and whether spatial sound
//! (Windows Sonic, Dolby Atmos, DTS) is on.

use windows::Media::Audio::SpatialAudioDeviceConfiguration;
use windows::Media::Devices::{AudioDeviceRole, MediaDevice};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};
use windows::core::{PCWSTR, w};

const WEBCAM: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam");

/// Whether apps may use the camera; None when Windows doesn't say.
pub fn camera_allowed() -> Option<bool> {
    let mut buf = [0u16; 16];
    let mut len = size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, WEBCAM, w!("Value"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..end]).eq_ignore_ascii_case("Allow"))
}

pub fn set_camera(allowed: bool) -> Result<(), String> {
    let text: Vec<u16> = if allowed { "Allow\0" } else { "Deny\0" }.encode_utf16().collect();
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, WEBCAM, w!("Value"), REG_SZ.0, Some(text.as_ptr().cast()), (text.len() * 2) as u32) };
    r.ok().map_err(|e| e.message().to_string())
}

/// Whether a spatial format is active on the default speakers.
pub fn spatial_on() -> Option<bool> {
    let id = MediaDevice::GetDefaultAudioRenderId(AudioDeviceRole::Default).ok()?;
    let device = SpatialAudioDeviceConfiguration::GetForDeviceId(&id).ok()?;
    if !device.IsSpatialAudioSupported().ok()? {
        return None;
    }
    Some(!device.ActiveSpatialAudioFormat().ok()?.is_empty())
}
