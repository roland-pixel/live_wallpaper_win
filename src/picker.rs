use std::path::PathBuf;
use windows::Win32::Foundation::HWND;

#[repr(C)]
struct OPENFILENAMEW {
    l_struct_size: u32,
    hwnd_owner: HWND,
    h_instance: usize,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: usize,
    lpfn_hook: usize,
    lp_template_name: *const u16,
}

type GetOpenFileNameWFn = unsafe extern "system" fn(*mut OPENFILENAMEW) -> i32;

pub fn pick_video_file(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let lib = libloading::Library::new("comdlg32.dll").ok()?;
        let get_open_file: libloading::Symbol<GetOpenFileNameWFn> =
            lib.get(b"GetOpenFileNameW\0").ok()?;

        let mut file_buf = [0u16; 1024];
        let filter = "Video Files (*.mp4;*.mkv;*.webm;*.avi;*.mov)\0*.mp4;*.mkv;*.webm;*.avi;*.mov\0All Files (*.*)\0*.*\0\0";
        let filter_u16: Vec<u16> = filter.encode_utf16().collect();
        let title_u16: Vec<u16> = "Pilih Video Live Wallpaper\0".encode_utf16().collect();

        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.l_struct_size = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwnd_owner = owner;
        ofn.lpstr_filter = filter_u16.as_ptr();
        ofn.lpstr_file = file_buf.as_mut_ptr();
        ofn.n_max_file = file_buf.len() as u32;
        ofn.lpstr_title = title_u16.as_ptr();
        ofn.flags = 0x00000800 | 0x00000008; // OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST

        if get_open_file(&mut ofn) != 0 {
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            let path_str = String::from_utf16_lossy(&file_buf[..len]);
            if !path_str.trim().is_empty() {
                return Some(PathBuf::from(path_str));
            }
        }
    }
    None
}
