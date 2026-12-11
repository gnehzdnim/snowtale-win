//! Minimal DirectComposition red-window probe (no D2D) for debugging the
//! composition path: 600x400 click-through layered overlay, cleared via D3D11.

use std::time::Instant;

use windows::core::{w, BOOL, Interface, IUnknown, PCWSTR, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory1,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn wp(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => return LRESULT(-1),
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None::<&PCWSTR>)?.into();

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wp),
            hInstance: hinst,
            lpszClassName: w!("DCompTest"),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOOLWINDOW
                | WS_EX_NOREDIRECTIONBITMAP,
            w!("DCompTest"),
            w!("DCompTest"),
            WS_POPUP,
            200,
            200,
            600,
            400,
            None,
            None,
            Some(hinst),
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOWNA);

        let mut dev = None;
        let mut ctx = None;
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
        let dev: ID3D11Device = dev.unwrap();
        let ctx: ID3D11DeviceContext = ctx.unwrap();

        let dxgi: IDXGIDevice = dev.cast()?;
        let adapter = dxgi.GetAdapter()?;
        let factory: IDXGIFactory2 = adapter.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 600,
            Height: 400,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: BOOL(0),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let sc = factory.CreateSwapChainForComposition(&dev, &desc, None::<&IDXGIOutput>)?;

        let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
        let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
        let visual = dcomp.CreateVisual()?;
        let unk: IUnknown = sc.cast()?;
        visual.SetContent(&unk)?;
        target.SetRoot(&visual)?;
        dcomp.Commit()?;

        let use_d2d = std::env::args().any(|a| a == "d2d");

        // D3D path resources.
        let tex: ID3D11Texture2D = sc.GetBuffer(0)?;
        let mut rtv_opt: Option<ID3D11RenderTargetView> = None;
        dev.CreateRenderTargetView(&tex, None, Some(&mut rtv_opt))?;
        let rtv = rtv_opt.unwrap();

        // D2D path resources (mirrors the main app).
        let d2d: Option<(ID2D1DeviceContext, ID2D1Bitmap1)> = if use_d2d {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = factory.CreateDevice(&dxgi)?;
            let dctx = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dctx.SetDpi(96.0, 96.0);
            let surface: IDXGISurface = sc.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: core::mem::ManuallyDrop::new(None),
            };
            let bmp = dctx.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            dctx.SetTarget(&bmp);
            Some((dctx, bmp))
        } else {
            None
        };

        let red = [0.85f32, 0.05, 0.05, 1.0];
        let green = D2D1_COLOR_F {
            r: 0.05,
            g: 0.8,
            b: 0.15,
            a: 1.0,
        };

        println!(
            "dcomptest: 600x400 {} window for 10s",
            if use_d2d { "D2D green" } else { "D3D red" }
        );
        let start = Instant::now();
        while start.elapsed().as_secs() < 10 {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some((dctx, _bmp)) = &d2d {
                dctx.BeginDraw();
                dctx.Clear(Some(&green));
                dctx.EndDraw(None, None)?;
            } else {
                ctx.ClearRenderTargetView(&rtv, &red);
            }
            sc.Present(1, DXGI_PRESENT(0)).ok()?;
        }

        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}
