use std::env;
use windows::core::w;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_ALL_ACCESS,
    REG_SZ,
};

pub fn set_autostart(enable: bool) -> bool {
    unsafe {
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let app_name = w!("LiveWallpaper");
        let mut hkey = Default::default();

        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_ALL_ACCESS, &mut hkey).is_ok() {
            if enable {
                if let Ok(exe_path) = env::current_exe() {
                    let path_str = format!("\"{}\"", exe_path.display());
                    let u16_path: Vec<u16> =
                        path_str.encode_utf16().chain(std::iter::once(0)).collect();
                    let bytes = std::slice::from_raw_parts(
                        u16_path.as_ptr() as *const u8,
                        u16_path.len() * 2,
                    );
                    let _ = RegSetValueExW(hkey, app_name, 0, REG_SZ, Some(bytes));
                }
            } else {
                let _ = RegDeleteValueW(hkey, app_name);
            }
            let _ = RegCloseKey(hkey);
            true
        } else {
            false
        }
    }
}
