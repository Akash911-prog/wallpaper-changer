use std::ffi::c_void;

use windows::{
    Win32::UI::WindowsAndMessaging::{
        SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
    },
    core::HSTRING,
};

pub fn set_wallpaper(path: &str) -> Result<(), windows::core::Error> {
    let wide_path = HSTRING::from(path);

    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide_path.as_ptr() as *mut c_void),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }
}
