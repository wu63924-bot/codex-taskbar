#[path = "../src/icon.rs"]
mod icon;
use std::{fs::File, io::Write, mem::zeroed, ptr::null_mut};
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};
fn main() -> std::io::Result<()> {
    let width = 448usize;
    let height = 320usize;
    let mut atlas = vec![0xffeeeeeeu32; width * height];
    for (row, size) in [16, 20, 24, 28, 32].into_iter().enumerate() {
        for (column, text) in ["0", "9", "73", "100", "--", "!", "··"]
            .into_iter()
            .enumerate()
        {
            let icon = icon::render(text, size, column == 2).unwrap();
            unsafe {
                let mut details: ICONINFO = zeroed();
                assert_ne!(GetIconInfo(icon.0, &mut details), 0);
                let dc = CreateCompatibleDC(null_mut());
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = size;
                info.bmiHeader.biHeight = -size;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                let mut pixels = vec![0u32; (size * size) as usize];
                assert_ne!(
                    GetDIBits(
                        dc,
                        details.hbmColor,
                        0,
                        size as u32,
                        pixels.as_mut_ptr() as _,
                        &mut info,
                        DIB_RGB_COLORS
                    ),
                    0
                );
                DeleteObject(details.hbmColor);
                DeleteObject(details.hbmMask);
                DeleteDC(dc);
                let offset = (64 - size as usize * 2) / 2;
                for y in 0..size as usize {
                    for x in 0..size as usize {
                        for yy in 0..2 {
                            for xx in 0..2 {
                                atlas[(row * 64 + offset + y * 2 + yy) * width
                                    + column * 64
                                    + offset
                                    + x * 2
                                    + xx] = pixels[y * size as usize + x];
                            }
                        }
                    }
                }
            }
        }
    }
    let mut file = File::create("icon-preview.bmp")?;
    let bytes = (width * height * 4) as u32;
    file.write_all(b"BM")?;
    file.write_all(&(54 + bytes).to_le_bytes())?;
    file.write_all(&[0; 4])?;
    file.write_all(&54u32.to_le_bytes())?;
    file.write_all(&40u32.to_le_bytes())?;
    file.write_all(&(width as i32).to_le_bytes())?;
    file.write_all(&(height as i32).to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&32u16.to_le_bytes())?;
    file.write_all(&[0; 4])?;
    file.write_all(&bytes.to_le_bytes())?;
    file.write_all(&[0; 16])?;
    for row in atlas.chunks(width).rev() {
        for pixel in row {
            file.write_all(&pixel.to_le_bytes())?;
        }
    }
    Ok(())
}
