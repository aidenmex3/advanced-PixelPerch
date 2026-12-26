//! The quick settings Windows has no one switch for: spatial sound, dark
//! mode and which way up the screen is.

use windows::Media::Audio::{SetDefaultSpatialAudioFormatStatus, SpatialAudioDeviceConfiguration, SpatialAudioFormatSubtype};
use windows::Media::Devices::{AudioDeviceRole, MediaDevice};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{CDS_TYPE, ChangeDisplaySettingsW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYORIENTATION, DM_PELSHEIGHT, DM_PELSWIDTH, DMDO_90, DMDO_DEFAULT, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
use windows::core::{HSTRING, PCWSTR, w};

use super::registry;
use crate::i18n::tr;

const PERSONALIZE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

fn speakers() -> Option<SpatialAudioDeviceConfiguration> {
    let id = MediaDevice::GetDefaultAudioRenderId(AudioDeviceRole::Default).ok()?;
    SpatialAudioDeviceConfiguration::GetForDeviceId(&id).ok()
}

/// Whether the default speakers take Dolby Atmos.
pub fn atmos_supported() -> bool {
    let check = || speakers()?.IsSpatialAudioFormatSupported(&SpatialAudioFormatSubtype::DolbyAtmosForHeadphones().ok()?).ok();
    check() == Some(true)
}

/// Turns spatial sound on, as Dolby Atmos where the device takes it and else
/// Windows Sonic, or off.
pub fn set_spatial(on: bool) -> Result<(), String> {
    let refused = || tr("Windows didn't change the spatial sound").to_string();
    let device = speakers().ok_or_else(refused)?;
    let format = if !on {
        HSTRING::new()
    } else if atmos_supported() {
        SpatialAudioFormatSubtype::DolbyAtmosForHeadphones().map_err(|_| refused())?
    } else {
        SpatialAudioFormatSubtype::WindowsSonic().map_err(|_| refused())?
    };
    let status = device.SetDefaultSpatialAudioFormatAsync(&format).and_then(|op| op.join()).and_then(|r| r.Status()).map_err(|_| refused())?;
    if status == SetDefaultSpatialAudioFormatStatus::Succeeded { Ok(()) } else { Err(refused()) }
}

/// Whether apps are dark.
pub fn dark_mode() -> Option<bool> {
    registry::read_number(PERSONALIZE, w!("AppsUseLightTheme")).map(|light| light == 0)
}

/// Windows' mode for its own parts and for apps, as Settings sets both.
pub fn set_dark_mode(dark: bool) -> Result<(), String> {
    let light = u32::from(!dark);
    registry::write_number(PERSONALIZE, w!("AppsUseLightTheme"), light)?;
    registry::write_number(PERSONALIZE, w!("SystemUsesLightTheme"), light)?;
    // Open windows are told, so they change at once.
    let what = w!("ImmersiveColorSet");
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    }
    Ok(())
}

fn screen() -> Option<DEVMODEW> {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool().then_some(mode)
}

/// Whether the main screen stands upright.
pub fn portrait() -> Option<bool> {
    screen().map(|m| m.dmPelsHeight > m.dmPelsWidth)
}

/// The orientation to turn to from `now`, and whether width and height swap.
/// A quarter turn and back; anything else goes back to the usual one.
pub fn next_orientation(now: u32) -> (u32, bool) {
    let next = if now == DMDO_DEFAULT.0 { DMDO_90.0 } else { DMDO_DEFAULT.0 };
    (next, (now + next) % 2 == 1)
}

/// Turns the main screen; until sign-out, so a wrong turn can't stick.
pub fn set_portrait(on: bool) -> Result<(), String> {
    let refused = || tr("This screen can't be turned").to_string();
    if portrait() == Some(on) {
        return Ok(());
    }
    let mut mode = screen().ok_or_else(refused)?;
    unsafe {
        let now = mode.Anonymous1.Anonymous2.dmDisplayOrientation.0;
        let (next, swap) = next_orientation(now);
        mode.Anonymous1.Anonymous2.dmDisplayOrientation.0 = next;
        if swap {
            std::mem::swap(&mut mode.dmPelsWidth, &mut mode.dmPelsHeight);
        }
        mode.dmFields = DM_DISPLAYORIENTATION | DM_PELSWIDTH | DM_PELSHEIGHT;
        if ChangeDisplaySettingsW(Some(&mode), CDS_TYPE(0)) != DISP_CHANGE_SUCCESSFUL {
            return Err(refused());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_turns_a_quarter_and_back() {
        assert_eq!(next_orientation(0), (1, true));
        assert_eq!(next_orientation(1), (0, true));
        assert_eq!(next_orientation(2), (0, false));
        assert_eq!(next_orientation(3), (0, true));
    }
}
