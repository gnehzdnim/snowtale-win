//! Verification helper: capture the real composited desktop via DXGI Desktop
//! Duplication (unlike GDI CopyFromScreen, this includes DirectComposition /
//! MPO layers) and write a top-down 32bpp BMP.

use std::fs::File;
use std::io::{self, Write};
use std::time::Duration;

use windows::core::{Result, Interface};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;

unsafe fn capture(path: &str) -> Result<()> {
    let mut device = None;
    let mut context = None;
    D3D11CreateDevice(
        None::<&IDXGIAdapter>,
        windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE,
        Default::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )?;
    let device: ID3D11Device = device.expect("device");
    let context: ID3D11DeviceContext = context.expect("context");

    let dxgi_device: IDXGIDevice = device.cast()?;
    let adapter: IDXGIAdapter = dxgi_device.GetAdapter()?;
    let output: IDXGIOutput = adapter.EnumOutputs(0)?;
    let output1: IDXGIOutput1 = output.cast()?;
    let dup = output1.DuplicateOutput(&device)?;

    let mut resource: Option<IDXGIResource> = None;
    let mut acquired = None;
    for _ in 0..80 {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        match dup.AcquireNextFrame(100, &mut info, &mut res) {
            Ok(()) => {
                // The very first frame can be an empty (black) initial surface.
                // Only accept a frame that actually accumulated desktop content.
                if info.AccumulatedFrames > 0 {
                    acquired = Some(info.AccumulatedFrames);
                    resource = res;
                    break;
                }
                let _ = dup.ReleaseFrame();
            }
            Err(_) => std::thread::sleep(Duration::from_millis(30)),
        }
    }
    let Some(accumulated) = acquired else {
        eprintln!("no non-empty frame acquired (screen idle?)");
        return Err(windows::core::Error::from_thread());
    };
    println!("accumulated frames: {accumulated}");
    let resource = resource.expect("desktop resource");
    let texture: ID3D11Texture2D = resource.cast()?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    texture.GetDesc(&mut desc);

    let mut staging_desc = desc;
    staging_desc.Usage = D3D11_USAGE_STAGING;
    staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    staging_desc.BindFlags = 0;
    staging_desc.MiscFlags = 0;

    let mut staging = None;
    device.CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
    let staging: ID3D11Texture2D = staging.expect("staging");
    context.CopyResource(&staging, &texture);

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;

    let width = desc.Width as usize;
    let height = desc.Height as usize;
    let pitch = mapped.RowPitch as usize;
    let data = std::slice::from_raw_parts(mapped.pData as *const u8, pitch * height);
    let mut nonzero = 0u64;
    let mut sum = 0u64;
    let mut total = 0u64;
    for b in data.iter().step_by(997) {
        total += 1;
        if *b != 0 {
            nonzero += 1;
        }
        sum += *b as u64;
    }
    println!(
        "desc format={:?} {}x{} pitch={} sampled={} nonzero={} sum={} removed={:?}",
        desc.Format,
        width,
        height,
        pitch,
        total,
        nonzero,
        sum,
        context.GetDevice().and_then(|d| d.GetDeviceRemovedReason())
    );
    write_bmp(path, width, height, pitch, data).map_err(|e| {
        eprintln!("write bmp: {e}");
        windows::core::Error::from_thread()
    })?;

    context.Unmap(&staging, 0);
    let _ = dup.ReleaseFrame();
    println!("captured {width}x{height} -> {path}");
    Ok(())
}

fn write_bmp(path: &str, width: usize, height: usize, pitch: usize, data: &[u8]) -> io::Result<()> {
    let row = width * 4;
    let image_size = row * height;
    let file_size = 14 + 40 + image_size;
    let mut f = File::create(path)?;
    f.write_all(b"BM")?;
    f.write_all(&(file_size as u32).to_le_bytes())?;
    f.write_all(&[0u8; 4])?;
    f.write_all(&(14u32 + 40).to_le_bytes())?;
    f.write_all(&40u32.to_le_bytes())?;
    f.write_all(&(width as i32).to_le_bytes())?;
    f.write_all(&(-(height as i32)).to_le_bytes())?; // top-down
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&32u16.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?; // BI_RGB
    f.write_all(&(image_size as u32).to_le_bytes())?;
    f.write_all(&2835i32.to_le_bytes())?;
    f.write_all(&2835i32.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    for y in 0..height {
        f.write_all(&data[y * pitch..y * pitch + row])?;
    }
    Ok(())
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "capture.bmp".into());
    if let Err(e) = unsafe { capture(&path) } {
        eprintln!("capture failed: {e:?}");
        std::process::exit(1);
    }
}
