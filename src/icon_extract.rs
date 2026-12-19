use eframe::egui::{Color32, ColorImage};
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

const LOAD_LIBRARY_AS_DATAFILE: u32 = 0x0000_0002;
const RT_ICON: usize = 3;
const RT_GROUP_ICON: usize = 14;
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

type EnumResNameProcW =
    unsafe extern "system" fn(h_module: *mut c_void, lp_type: *const u16, lp_name: *mut u16, l_param: isize) -> i32;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(
        lp_lib_file_name: *const u16,
        h_file: *mut c_void,
        dw_flags: u32,
    ) -> *mut c_void;
    fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
    fn EnumResourceNamesW(
        h_module: *mut c_void,
        lp_type: *const u16,
        lp_enum_func: Option<EnumResNameProcW>,
        l_param: isize,
    ) -> i32;
    fn FindResourceW(
        h_module: *mut c_void,
        lp_name: *const u16,
        lp_type: *const u16,
    ) -> *mut c_void;
    fn SizeofResource(h_module: *mut c_void, h_res_info: *mut c_void) -> u32;
    fn LoadResource(h_module: *mut c_void, h_res_info: *mut c_void) -> *mut c_void;
    fn LockResource(h_res_data: *mut c_void) -> *mut c_void;
}

struct ModuleGuard(*mut c_void);

impl Drop for ModuleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                FreeLibrary(self.0);
            }
        }
    }
}

enum ResName {
    Id(u16),
    Str(Vec<u16>),
}

impl ResName {
    fn as_ptr(&self) -> *const u16 {
        match self {
            Self::Id(id) => (*id as usize) as *const u16,
            Self::Str(buf) => buf.as_ptr(),
        }
    }
}

unsafe extern "system" fn pick_first_group_icon(
    _h_module: *mut c_void,
    _lp_type: *const u16,
    lp_name: *mut u16,
    l_param: isize,
) -> i32 {
    let slot = &mut *(l_param as *mut Option<ResName>);
    let val = lp_name as usize;
    if val <= 0xFFFF {
        *slot = Some(ResName::Id(val as u16));
    } else if !lp_name.is_null() {
        let mut len = 0usize;
        while *lp_name.add(len) != 0 {
            len += 1;
        }
        let mut buf = std::slice::from_raw_parts(lp_name, len).to_vec();
        buf.push(0);
        *slot = Some(ResName::Str(buf));
    }
    0 // stop after first group icon
}

pub struct ExtractedLogo {
    pub image: ColorImage,
    pub width: u32,
    pub height: u32,
    pub tint: Option<Color32>,
    pub is_light_bg: bool,
}

/// Extracts the highest-resolution embedded icon from a Windows executable
/// (up to 256×256 PNG or classic BMP/DIB ICO) using only kernel32 PE APIs.
pub fn extract_best_logo(candidates: &[&str]) -> Option<ExtractedLogo> {
    let mut best: Option<(u32, u32, Vec<u8>)> = None;

    for exe in candidates {
        if exe.is_empty() || !Path::new(exe).is_file() {
            continue;
        }
        if let Some((w, h, bytes)) = extract_icon_bytes_from_exe(exe) {
            let area = w.saturating_mul(h);
            let better = match &best {
                None => true,
                Some((bw, bh, _)) => area > bw.saturating_mul(*bh),
            };
            if better {
                best = Some((w, h, bytes));
            }
            if w >= 256 && h >= 256 {
                break; // already found crisp 256px logo
            }
        }
    }

    let (_w, _h, bytes) = best?;
    let dyn_img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let width = dyn_img.width();
    let height = dyn_img.height();
    let (tint, is_light_bg) = compute_banner_tint(dyn_img.as_raw())
        .map(|(c, light)| (Some(c), light))
        .unwrap_or((None, false));
    let color_image =
        ColorImage::from_rgba_unmultiplied([width as usize, height as usize], dyn_img.as_raw());

    Some(ExtractedLogo {
        image: color_image,
        width,
        height,
        tint,
        is_light_bg,
    })
}

fn extract_icon_bytes_from_exe(exe_path: &str) -> Option<(u32, u32, Vec<u8>)> {
    let wide: Vec<u16> = Path::new(exe_path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let raw_mod = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_AS_DATAFILE) };
    if raw_mod.is_null() {
        return None;
    }
    let _guard = ModuleGuard(raw_mod);

    let mut group_name: Option<ResName> = None;
    unsafe {
        EnumResourceNamesW(
            raw_mod,
            RT_GROUP_ICON as *const u16,
            Some(pick_first_group_icon),
            &mut group_name as *mut _ as isize,
        );
    }
    let group_name = group_name?;

    let group_bytes = unsafe { read_resource(raw_mod, group_name.as_ptr(), RT_GROUP_ICON as *const u16)? };
    if group_bytes.len() < 6 {
        return None;
    }

    let res_type = u16::from_le_bytes([group_bytes[2], group_bytes[3]]);
    let count = u16::from_le_bytes([group_bytes[4], group_bytes[5]]) as usize;
    if res_type != 1 || count == 0 {
        return None;
    }

    // GRPICONDIRENTRY is 14 bytes each
    let mut best_entry: Option<(u32, u32, u16, u32, [u8; 4], u16, u16, u16)> = None;
    for i in 0..count {
        let off = 6 + i * 14;
        if off + 14 > group_bytes.len() {
            break;
        }
        let w_raw = group_bytes[off];
        let h_raw = group_bytes[off + 1];
        let color_count = group_bytes[off + 2];
        let reserved = group_bytes[off + 3];
        let planes = u16::from_le_bytes([group_bytes[off + 4], group_bytes[off + 5]]);
        let bit_count = u16::from_le_bytes([group_bytes[off + 6], group_bytes[off + 7]]);
        let bytes_in_res = u32::from_le_bytes([
            group_bytes[off + 8],
            group_bytes[off + 9],
            group_bytes[off + 10],
            group_bytes[off + 11],
        ]);
        let icon_id = u16::from_le_bytes([group_bytes[off + 12], group_bytes[off + 13]]);

        let eff_w = if w_raw == 0 { 256u32 } else { w_raw as u32 };
        let eff_h = if h_raw == 0 { 256u32 } else { h_raw as u32 };
        let score = (eff_w.saturating_mul(eff_h), bit_count, bytes_in_res);

        let take = match &best_entry {
            None => true,
            Some((bw, bh, bbits, bbytes, _, _, _, _)) => score > (bw.saturating_mul(*bh), *bbits, *bbytes),
        };
        if take {
            best_entry = Some((
                eff_w,
                eff_h,
                bit_count,
                bytes_in_res,
                [w_raw, h_raw, color_count, reserved],
                planes,
                bit_count,
                icon_id,
            ));
        }
    }

    let (eff_w, eff_h, _score_bits, _bytes_in_res, raw4, planes, bit_count, icon_id) = best_entry?;
    let icon_data = unsafe {
        read_resource(raw_mod, (icon_id as usize) as *const u16, RT_ICON as *const u16)?
    };
    if icon_data.is_empty() {
        return None;
    }

    // Modern 256×256 icons are embedded directly as PNG bytes
    if icon_data.starts_with(PNG_MAGIC) {
        return Some((eff_w, eff_h, icon_data.to_vec()));
    }

    // Classic DIB icon: wrap in a minimal 1-entry .ico container
    let data_len = icon_data.len() as u32;
    let mut ico = Vec::with_capacity(22 + icon_data.len());
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = icon
    ico.extend_from_slice(&1u16.to_le_bytes()); // count = 1
    ico.extend_from_slice(&raw4); // width, height, color_count, reserved
    ico.extend_from_slice(&planes.to_le_bytes());
    ico.extend_from_slice(&bit_count.to_le_bytes());
    ico.extend_from_slice(&data_len.to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes()); // offset to image data
    ico.extend_from_slice(icon_data);

    Some((eff_w, eff_h, ico))
}

unsafe fn read_resource<'a>(
    h_module: *mut c_void,
    lp_name: *const u16,
    lp_type: *const u16,
) -> Option<&'a [u8]> {
    let h_res = FindResourceW(h_module, lp_name, lp_type);
    if h_res.is_null() {
        return None;
    }
    let size = SizeofResource(h_module, h_res) as usize;
    if size == 0 {
        return None;
    }
    let h_global = LoadResource(h_module, h_res);
    if h_global.is_null() {
        return None;
    }
    let ptr = LockResource(h_global) as *const u8;
    if ptr.is_null() {
        return None;
    }
    Some(std::slice::from_raw_parts(ptr, size))
}

/// Computes a card backdrop tint from the logo's visible pixels.
/// Transparent dark icons (like black monochrome crests) get a soft light stone
/// backdrop so they never disappear into a dark card.
fn compute_banner_tint(rgba: &[u8]) -> Option<(Color32, bool)> {
    let mut r_sum: u64 = 0;
    let mut g_sum: u64 = 0;
    let mut b_sum: u64 = 0;
    let mut lum_sum: f64 = 0.0;
    let mut sat_sum: f64 = 0.0;
    let mut opaque_count: u64 = 0;
    let mut total_count: u64 = 0;
    let mut weight_sum: u64 = 0;

    for px in rgba.chunks_exact(4) {
        total_count += 1;
        let a = px[3] as u64;
        if a < 64 {
            continue;
        }
        opaque_count += 1;
        let r = px[0] as u64;
        let g = px[1] as u64;
        let b = px[2] as u64;
        lum_sum += 0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let sat = max_c - min_c;
        sat_sum += sat as f64;
        // Favor vibrant pixels slightly so gray/white borders don't wash out the tint
        let w = a * (1 + sat / 16);
        r_sum += r * w;
        g_sum += g * w;
        b_sum += b * w;
        weight_sum += w;
    }

    if weight_sum == 0 || opaque_count == 0 || total_count == 0 {
        return None;
    }

    let avg_lum = lum_sum / opaque_count as f64;
    let avg_sat = sat_sum / opaque_count as f64;
    let transparent_frac = 1.0 - (opaque_count as f64 / total_count as f64);

    // Dark monochrome icon with transparent background (e.g., Ghost of Tsushima Sakai crest)
    if avg_lum < 60.0 && avg_sat < 25.0 && transparent_frac > 0.25 {
        return Some((Color32::from_rgb(208, 203, 194), true));
    }

    let avg_r = (r_sum / weight_sum) as f32;
    let avg_g = (g_sum / weight_sum) as f32;
    let avg_b = (b_sum / weight_sum) as f32;

    // Blend with dark slate so white text & icon edges always pop cleanly
    let base_r = 22.0_f32;
    let base_g = 29.0_f32;
    let base_b = 44.0_f32;
    let mix = 0.48_f32;

    let r = (base_r * (1.0 - mix) + avg_r * mix).clamp(18.0, 140.0) as u8;
    let g = (base_g * (1.0 - mix) + avg_g * mix).clamp(22.0, 140.0) as u8;
    let b = (base_b * (1.0 - mix) + avg_b * mix).clamp(28.0, 150.0) as u8;

    Some((Color32::from_rgb(r, g, b), false))
}
