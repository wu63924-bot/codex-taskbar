use std::{mem::zeroed, ptr::null_mut};
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub struct Icon(pub HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

// A tiny fixed numeral alphabet avoids loading the system font engine.
fn glyph(c: char) -> &'static [(f64, f64)] {
    match c {
        '0' => &[
            (1., 0.),
            (0., 1.),
            (0., 6.),
            (1., 7.),
            (4., 7.),
            (5., 6.),
            (5., 1.),
            (4., 0.),
            (1., 0.),
        ],
        '1' => &[(1., 1.), (2.5, 0.), (2.5, 7.), (0., 7.), (5., 7.)],
        '2' => &[
            (0., 1.),
            (1., 0.),
            (4., 0.),
            (5., 1.),
            (5., 2.),
            (0., 7.),
            (5., 7.),
        ],
        '3' => &[
            (0., 0.),
            (4., 0.),
            (5., 1.),
            (5., 2.),
            (3., 3.5),
            (5., 5.),
            (5., 6.),
            (4., 7.),
            (0., 7.),
        ],
        '4' => &[(4., 7.), (4., 0.), (0., 5.), (5., 5.)],
        '5' => &[
            (5., 0.),
            (0., 0.),
            (0., 3.5),
            (4., 3.5),
            (5., 4.5),
            (5., 6.),
            (4., 7.),
            (0., 7.),
        ],
        '6' => &[
            (4.5, 0.),
            (1., 0.),
            (0., 1.),
            (0., 6.),
            (1., 7.),
            (4., 7.),
            (5., 6.),
            (5., 4.5),
            (4., 3.5),
            (0., 3.5),
        ],
        '7' => &[(0., 0.), (5., 0.), (1., 7.)],
        '8' => &[
            (1., 3.5),
            (0., 2.5),
            (0., 1.),
            (1., 0.),
            (4., 0.),
            (5., 1.),
            (5., 2.5),
            (4., 3.5),
            (1., 3.5),
            (0., 4.5),
            (0., 6.),
            (1., 7.),
            (4., 7.),
            (5., 6.),
            (5., 4.5),
            (4., 3.5),
        ],
        '9' => &[
            (5., 3.5),
            (1., 3.5),
            (0., 2.5),
            (0., 1.),
            (1., 0.),
            (4., 0.),
            (5., 1.),
            (5., 6.),
            (4., 7.),
            (0.5, 7.),
        ],
        '-' => &[(0.7, 3.5), (4.3, 3.5)],
        '!' => &[
            (2.5, 0.),
            (2.5, 5.),
            (f64::NAN, f64::NAN),
            (2.5, 7.),
            (2.5, 7.),
        ],
        _ => &[(2.5, 4.), (2.5, 4.)],
    }
}
fn stroke(path: &[(f64, f64)], x: f64, y: f64) -> bool {
    path.windows(2).any(|p| {
        let (ax, ay) = p[0];
        let (bx, by) = p[1];
        if !ax.is_finite() || !bx.is_finite() {
            return false;
        }
        let dx = bx - ax;
        let dy = by - ay;
        let length = dx * dx + dy * dy;
        let t = if length == 0.0 {
            0.0
        } else {
            (((x - ax) * dx + (y - ay) * dy) / length).clamp(0.0, 1.0)
        };
        (x - ax - t * dx).powi(2) + (y - ay - t * dy).powi(2) <= 0.30
    })
}
/// 一行字符的排版参数：字宽、左偏移、垂直起点与字形路径。
type Row<'a> = (f64, f64, f64, Vec<&'a [(f64, f64)]>);
fn raster(text: &str, size: usize, stale: bool) -> Vec<u32> {
    // 单行与改造前逐像素一致；多行按 `\n` 分行，垂直空间均分、每行独立居中。
    let row_count = text.split('\n').count();
    let height = (size - 4) as f64 / row_count as f64;
    let gap = (size as f64 / 16.0).max(1.0);
    let mut layouts: Vec<Row> = Vec::new();
    for (index, row) in text.split('\n').enumerate() {
        let letters: Vec<_> = row.chars().map(glyph).collect();
        if letters.is_empty() {
            continue;
        }
        let count = letters.len();
        let width = (((size - 2) as f64 - gap * (count - 1) as f64) / count as f64)
            .min(height * 5.0 / 7.0);
        let left = (size as f64 - (width * count as f64 + gap * (count - 1) as f64)) / 2.0;
        layouts.push((width, left, 2.0 + index as f64 * height, letters));
    }
    let mut pixels = vec![0xff292929; size * size];
    for y in 1..size - 1 {
        for x in 1..size - 1 {
            let mut coverage = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f64 + (sx as f64 + 0.5) / 4.0;
                    let py = y as f64 + (sy as f64 + 0.5) / 4.0;
                    let hit = layouts.iter().any(|(width, left, top, letters)| {
                        let gy = (py - top) / height * 8.2 - 0.6;
                        (-0.6..7.6).contains(&gy)
                            && letters.iter().enumerate().any(|(index, path)| {
                                let gx =
                                    (px - left - index as f64 * (width + gap)) / width * 6.2 - 0.6;
                                (-0.6..5.6).contains(&gx) && stroke(path, gx, gy)
                            })
                    });
                    if hit {
                        coverage += 1;
                    }
                }
            }
            let value = 41 + (214 * coverage + 8) / 16;
            pixels[y * size + x] = 0xff000000 | (value * 0x010101);
        }
    }
    for y in 0..size {
        for x in 0..size {
            if x == 0 || y == 0 || x == size - 1 || y == size - 1 {
                pixels[y * size + x] = 0xff9a9a9a;
            }
        }
    }
    if stale {
        for x in 2..size - 2 {
            pixels[(size - 2) * size + x] = 0xffffbd45;
        }
    }
    pixels
}
pub fn render(text: &str, size: i32, stale: bool) -> Result<Icon, String> {
    unsafe {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = size;
        info.bmiHeader.biHeight = -size;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            return Err("图标位图创建失败".into());
        }
        std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize)
            .copy_from_slice(&raster(text, size as usize, stale));
        let mask_bits = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
        let mask = CreateBitmap(size, size, 1, 1, mask_bits.as_ptr() as _);
        let details = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: bitmap,
        };
        let icon = if mask.is_null() {
            null_mut()
        } else {
            CreateIconIndirect(&details)
        };
        DeleteObject(mask);
        DeleteObject(bitmap);
        if icon.is_null() {
            Err("图标创建失败".into())
        } else {
            Ok(Icon(icon))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources,
    };
    #[test]
    fn supported_sizes_release_gdi_objects() {
        unsafe {
            drop(render("73", 16, false).unwrap());
            let before = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
            for _ in 0..20 {
                for size in [16, 20, 24, 28, 32] {
                    for text in ["0", "9", "73", "100", "--", "!", "··"] {
                        drop(render(text, size, true).unwrap());
                    }
                }
            }
            let after = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
            assert!(
                after <= before + 2,
                "GDI resources before={before} after={after}"
            );
        }
    }
    #[test]
    fn opaque_pixels_and_distinct_states() {
        assert!(raster("100", 16, false).iter().all(|p| p >> 24 == 255));
        assert_ne!(raster("73", 16, false), raster("73", 16, true));
        assert_ne!(raster("--", 16, false), raster("··", 16, false));
    }

    #[test]
    fn two_line_text_draws_in_both_halves() {
        let size = 16;
        let background = 0xff292929u32;
        let lit = |pixels: &[u32], from: usize, to: usize| {
            (from..to).any(|y| (1..size - 1).any(|x| pixels[y * size + x] != background))
        };
        let one = raster("98", size, false);
        let two = raster("98\n15", size, false);
        assert_ne!(one, two);
        // 两行各自占一半垂直空间，上半与下半都有笔画，单行则整体居中。
        assert!(lit(&two, 1, size / 2));
        assert!(lit(&two, size / 2, size - 1));
        assert_ne!(
            one[size * size / 2..].to_vec(),
            two[size * size / 2..].to_vec()
        );
        assert!(two.iter().all(|p| p >> 24 == 255));
        // 行数继续增加不应越界。
        assert!(raster("1\n2\n3", size, false).iter().all(|p| p >> 24 == 255));
    }
}
