//! Direct3D 11 + Direct2D + DirectComposition rendering for one monitor.

use std::mem::ManuallyDrop;
use std::time::Instant;

use windows::core::{w, Interface, Result, IUnknown};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1PathGeometry,
    ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGIOutput, IDXGISurface, IDXGISwapChain1,
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

use crate::balls::{Ball, Balls, Consume};
use crate::snow::SnowField;
use crate::windows::{Clump, Host, Pile, TrackedWindow, WindowTracker, COL_W};
use windows_numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

/// Device-level resources shared by all monitors.
pub struct Gfx {
    d3d: ID3D11Device,
    dxgi_device: IDXGIDevice,
    dxgi_factory: IDXGIFactory2,
}

impl Gfx {
    pub fn new() -> Result<Self> {
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[
                    D3D_FEATURE_LEVEL_11_0,
                    D3D_FEATURE_LEVEL_10_1,
                    D3D_FEATURE_LEVEL_10_0,
                ]),
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
            let d3d: ID3D11Device = d3d.expect("D3D11 device");

            let dxgi_device: IDXGIDevice = d3d.cast()?;
            let adapter: IDXGIAdapter = dxgi_device.GetAdapter()?;
            let dxgi_factory: IDXGIFactory2 = adapter.GetParent()?;

            Ok(Self {
                d3d,
                dxgi_device,
                dxgi_factory,
            })
        }
    }
}

pub struct Tree {
    x_frac: f32,
    phase: f32,
    scale: f32,
    impulse: f32,
}

struct Buddy {
    kind: u8,
    x: f32,
    y: f32,
    host: crate::windows::Host,
    host_x: f32,
    dir: f32,
    speed: f32,
    phase: f32,
    walking: bool,
    falling: bool,
    dragging: bool,
    chute: f32,
    vx: f32,
    vy: f32,
    drag_off: (f32, f32),
    drag_prev: (f32, f32),
    drag_last: std::time::Instant,
    drag_vel: (f32, f32),
}

impl Buddy {
    fn new(kind: u8, x: f32, y: f32, dir: f32) -> Self {
        Self {
            kind,
            x,
            y,
            host: crate::windows::Host::Ground,
            host_x: 0.0,
            dir,
            speed: 42.0,
            phase: 0.0,
            walking: true,
            falling: false,
            dragging: false,
            chute: 0.0,
            vx: 0.0,
            vy: 0.0,
            drag_off: (0.0, 0.0),
            drag_prev: (0.0, 0.0),
            drag_last: std::time::Instant::now(),
            drag_vel: (0.0, 0.0),
        }
    }
}

struct Plow {
    host: crate::windows::Host,
    x: f32,
    dir: f32,
    speed: f32,
    wave: f32,
}

struct Sparkle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    age: f32,
    life: f32,
}

struct Meteor {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    age: f32,
    life: f32,
}

struct Santa {
    x: f32,
    y: f32,
    speed: f32,
    gift_timer: f32,
}

/// Seconds a resting gift stays before it fades out; the last
/// `GIFT_FADE_SECS` of that are spent fading.
const GIFT_REST_LIFETIME: f32 = 45.0;
const GIFT_FADE_SECS: f32 = 3.0;

struct Gift {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    rest: bool,
    red: bool,
    host: Host,
    host_x: f32,
    rest_age: f32,
}

fn step_gifts(gifts: &mut Vec<Gift>, tracker: &WindowTracker, height: f32, dt: f32) {
    for g in gifts.iter_mut() {
        if g.rest {
            g.rest_age += dt;
            // Follow the snow surface it rests on; if the window is gone,
            // drop it so it falls to whatever is below.
            if let Some(pile) = tracker.pile(g.host) {
                let dx = pile.min_x - g.host_x;
                if dx != 0.0 {
                    g.x += dx;
                    g.host_x = pile.min_x;
                }
                g.y = pile.top_y - pile.height_at(g.x) - 4.0;
                continue;
            }
            g.rest = false;
            g.rest_age = 0.0;
            g.vx = 0.0;
            g.vy = 0.0;
        }
        g.vy += 900.0 * dt;
        let prev_y = g.y;
        g.x += g.vx * dt;
        g.y += g.vy * dt;
        // Probe from the previous position so a fast fall can't tunnel
        // through a window top in a single frame.
        if let Some((idx, top)) = tracker.surface_at(g.x, prev_y) {
            if g.y + 4.0 >= top {
                g.y = top - 4.0;
                g.rest = true;
                g.rest_age = 0.0;
                g.host = tracker.host_for_index(idx);
                g.host_x = tracker.pile(g.host).map(|p| p.min_x).unwrap_or(0.0);
                g.vx = 0.0;
                g.vy = 0.0;
            }
        }
    }
    gifts.retain(|g| g.y < height + 40.0 && g.rest_age < GIFT_REST_LIFETIME);
    while gifts.len() > 24 {
        gifts.remove(0);
    }
}

fn make_poly(factory: &ID2D1Factory1, pts: &[Vector2]) -> Result<ID2D1PathGeometry> {
    unsafe {
        let geom1 = factory.CreatePathGeometry()?;
        let geom: ID2D1PathGeometry = geom1.cast()?;
        let sink = geom.Open()?;
        sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&pts[1..]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(geom)
    }
}

fn make_tree_geometries(
    factory: &ID2D1Factory1,
) -> Result<([ID2D1PathGeometry; 3], ID2D1PathGeometry)> {
    let v = |x: f32, y: f32| Vector2 { x, y };
    let tiers = [
        make_poly(
            factory,
            &[v(0.0, -38.0), v(28.0, -11.0), v(0.0, -7.0), v(-28.0, -11.0)],
        )?,
        make_poly(
            factory,
            &[v(0.0, -56.0), v(22.0, -28.0), v(0.0, -24.0), v(-22.0, -28.0)],
        )?,
        make_poly(
            factory,
            &[v(0.0, -72.0), v(15.0, -46.0), v(0.0, -42.0), v(-15.0, -46.0)],
        )?,
    ];
    let mut star_pts = Vec::with_capacity(10);
    for i in 0..10 {
        let ang = i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
        let radius = if i % 2 == 0 { 7.2 } else { 3.2 };
        star_pts.push(v(ang.cos() * radius, -76.0 + ang.sin() * radius));
    }
    let star = make_poly(factory, &star_pts)?;
    Ok((tiers, star))
}

pub struct Surface {
    pub hwnd: HWND,
    pub rect: RECT,
    pub width: f32,
    pub height: f32,
    pub visible: bool,
    pub snow: SnowField,
    swapchain: IDXGISwapChain1,
    ctx: ID2D1DeviceContext,
    _target: ID2D1Bitmap1,
    sprite: ID2D1Bitmap1,
    text_format: IDWriteTextFormat,
    text_brush: ID2D1SolidColorBrush,
    shadow_brush: ID2D1SolidColorBrush,
    snow_brush: ID2D1SolidColorBrush,
    ink_brush: ID2D1SolidColorBrush,
    carrot_brush: ID2D1SolidColorBrush,
    red_brush: ID2D1SolidColorBrush,
    hat_brush: ID2D1SolidColorBrush,
    ball_sprite: ID2D1Bitmap1,
    garland_string_brush: ID2D1SolidColorBrush,
    bulb_brushes: [ID2D1SolidColorBrush; 4],
    glow_brushes: [ID2D1SolidColorBrush; 4],
    trees: Vec<Tree>,
    tree_tiers: [ID2D1PathGeometry; 3],
    tree_star: ID2D1PathGeometry,
    trunk_brush: ID2D1SolidColorBrush,
    tier_brushes: [ID2D1SolidColorBrush; 3],
    gift_red_brush: ID2D1SolidColorBrush,
    gift_green_brush: ID2D1SolidColorBrush,
    ribbon_brush: ID2D1SolidColorBrush,
    star_brush: ID2D1SolidColorBrush,
    meteor_core_brush: ID2D1SolidColorBrush,
    meteor_glow_brush: ID2D1SolidColorBrush,
    meteors: Vec<Meteor>,
    meteor_timer: f32,
    santa: Option<Santa>,
    santa_timer: f32,
    gifts: Vec<Gift>,
    sparkles: Vec<Sparkle>,
    plow: Option<Plow>,
    plow_timer: f32,
    plow_brush: ID2D1SolidColorBrush,
    buddies: Vec<Buddy>,
    festive_rng: crate::snow::Rng,
    time: f32,
    pub tracker: WindowTracker,
    balls: Balls,
    clumps: Vec<Clump>,
    _dcomp: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    _d2d_factory: ID2D1Factory1,
}

impl Surface {
    pub fn new(
        gfx: &Gfx,
        hwnd: HWND,
        rect: RECT,
        flake_count: usize,
        seed: u64,
    ) -> Result<Self> {
        let width = (rect.right - rect.left).max(1);
        let height = (rect.bottom - rect.top).max(1);
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width as u32,
                Height: height as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: Default::default(),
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
            let swapchain =
                gfx.dxgi_factory
                    .CreateSwapChainForComposition(&gfx.d3d, &desc, None::<&IDXGIOutput>)?;

            // --- DirectComposition (after the swap chain, probe order) ---
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&gfx.dxgi_device)?;
            let dcomp_target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual: IDCompositionVisual = dcomp.CreateVisual()?;
            let content: IUnknown = swapchain.cast()?;
            visual.SetContent(&content)?;
            dcomp_target.SetRoot(&visual)?;
            dcomp.Commit()?;

            // --- Direct2D device/context (after DComp commit, probe order) ---
            let d2d_factory: ID2D1Factory1 = windows::Win32::Graphics::Direct2D::D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                None,
            )?;
            let d2d_device: ID2D1Device = d2d_factory.CreateDevice(&gfx.dxgi_device)?;
            let ctx = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            ctx.SetDpi(96.0, 96.0);

            let backbuffer: IDXGISurface = swapchain.GetBuffer(0)?;
            let target_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            let target = ctx.CreateBitmapFromDxgiSurface(&backbuffer, Some(&target_props))?;
            ctx.SetTarget(&target);

            // --- Remaining D2D/DWrite resources (after the target is bound) ---
            let sprite = make_sprite(&ctx)?;

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let text_format = dwrite.CreateTextFormat(
                w!("Segoe UI"),
                None::<&IDWriteFontCollection>,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                14.0,
                w!("en-us"),
            )?;
            text_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            text_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;

            let white = D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.92,
            };
            let black = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.55,
            };
            let text_brush = ctx.CreateSolidColorBrush(&white, None)?;
            let shadow_brush = ctx.CreateSolidColorBrush(&black, None)?;

            let snow_white = D2D1_COLOR_F {
                r: 0.97,
                g: 0.98,
                b: 1.0,
                a: 0.96,
            };
            let snow_brush = ctx.CreateSolidColorBrush(&snow_white, None)?;
            let pile_scale = (height as f32 / 1080.0).clamp(0.8, 2.0);
            let tracker = WindowTracker::new(20.0 * pile_scale);

            let ball_sprite = make_ball_sprite(&ctx)?;
            let ink = D2D1_COLOR_F {
                r: 0.06,
                g: 0.07,
                b: 0.09,
                a: 1.0,
            };
            let carrot = D2D1_COLOR_F {
                r: 0.96,
                g: 0.52,
                b: 0.13,
                a: 1.0,
            };
            let red = D2D1_COLOR_F {
                r: 0.82,
                g: 0.16,
                b: 0.18,
                a: 1.0,
            };
            let hat = D2D1_COLOR_F {
                r: 0.14,
                g: 0.14,
                b: 0.16,
                a: 1.0,
            };
            let ink_brush = ctx.CreateSolidColorBrush(&ink, None)?;
            let carrot_brush = ctx.CreateSolidColorBrush(&carrot, None)?;
            let red_brush = ctx.CreateSolidColorBrush(&red, None)?;
            let hat_brush = ctx.CreateSolidColorBrush(&hat, None)?;
            let balls = Balls::new(pile_scale);

            let string_color = D2D1_COLOR_F {
                r: 0.09,
                g: 0.22,
                b: 0.13,
                a: 0.9,
            };
            let garland_string_brush = ctx.CreateSolidColorBrush(&string_color, None)?;
            let palette = [
                (1.0f32, 0.24f32, 0.22f32),
                (1.0, 0.78, 0.28),
                (0.24, 0.84, 0.40),
                (1.0, 0.90, 0.68),
            ];
            let mut bulb_brushes: Vec<ID2D1SolidColorBrush> = Vec::with_capacity(4);
            let mut glow_brushes: Vec<ID2D1SolidColorBrush> = Vec::with_capacity(4);
            for (r, g, b) in palette {
                let core = D2D1_COLOR_F { r, g, b, a: 1.0 };
                let glow = D2D1_COLOR_F { r, g, b, a: 0.22 };
                bulb_brushes.push(ctx.CreateSolidColorBrush(&core, None)?);
                glow_brushes.push(ctx.CreateSolidColorBrush(&glow, None)?);
            }
            let bulb_brushes: [ID2D1SolidColorBrush; 4] = bulb_brushes.try_into().unwrap();
            let glow_brushes: [ID2D1SolidColorBrush; 4] = glow_brushes.try_into().unwrap();

            let (tree_tiers, tree_star) = make_tree_geometries(&d2d_factory)?;
            let trunk_color = D2D1_COLOR_F {
                r: 0.44,
                g: 0.25,
                b: 0.13,
                a: 1.0,
            };
            let trunk_brush = ctx.CreateSolidColorBrush(&trunk_color, None)?;
            let tier_colors = [
                (0.08f32, 0.36f32, 0.20f32),
                (0.10, 0.44, 0.25),
                (0.13, 0.52, 0.29),
            ];
            let mut tier_brushes_v: Vec<ID2D1SolidColorBrush> = Vec::new();
            for (r, g, b) in tier_colors {
                tier_brushes_v.push(ctx.CreateSolidColorBrush(
                    &D2D1_COLOR_F { r, g, b, a: 1.0 },
                    None,
                )?);
            }
            let tier_brushes: [ID2D1SolidColorBrush; 3] = tier_brushes_v.try_into().unwrap();
            let gift_red_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 0.86,
                    g: 0.20,
                    b: 0.24,
                    a: 1.0,
                },
                None,
            )?;
            let gift_green_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 0.14,
                    g: 0.50,
                    b: 0.28,
                    a: 1.0,
                },
                None,
            )?;
            let ribbon_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 0.98,
                    g: 0.80,
                    b: 0.28,
                    a: 1.0,
                },
                None,
            )?;
            let star_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.84,
                    b: 0.22,
                    a: 1.0,
                },
                None,
            )?;
            let meteor_core_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.95,
                    b: 0.75,
                    a: 1.0,
                },
                None,
            )?;
            let meteor_glow_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.78,
                    b: 0.28,
                    a: 0.30,
                },
                None,
            )?;

            let plow_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.78,
                    b: 0.15,
                    a: 1.0,
                },
                None,
            )?;

            let tree_scale = (height as f32 / 1080.0).clamp(1.0, 2.0) * 0.9;
            let trees = if width >= 900 {
                vec![
                    Tree {
                        x_frac: 0.16,
                        phase: 0.0,
                        scale: tree_scale,
                        impulse: 0.0,
                    },
                    Tree {
                        x_frac: 0.84,
                        phase: 1.7,
                        scale: tree_scale,
                        impulse: 0.0,
                    },
                ]
            } else {
                vec![Tree {
                    x_frac: 0.8,
                    phase: 0.7,
                    scale: tree_scale,
                    impulse: 0.0,
                }]
            };

            let snow = SnowField::new(width as f32, height as f32, flake_count, seed);

            Ok(Self {
                hwnd,
                rect,
                width: width as f32,
                height: height as f32,
                visible: true,
                snow,
                swapchain,
                ctx,
                _target: target,
                sprite,
                text_format,
                text_brush,
                shadow_brush,
                snow_brush,
                ink_brush,
                carrot_brush,
                red_brush,
                hat_brush,
                ball_sprite,
                garland_string_brush,
                bulb_brushes,
                glow_brushes,
                trees,
                tree_tiers,
                tree_star,
                trunk_brush,
                tier_brushes,
                gift_red_brush,
                gift_green_brush,
                ribbon_brush,
                star_brush,
                meteor_core_brush,
                meteor_glow_brush,
                meteors: Vec::new(),
                meteor_timer: 4.0,
                santa: None,
                santa_timer: 35.0,
                gifts: Vec::new(),
                sparkles: Vec::new(),
                plow: None,
                plow_timer: 20.0,
                plow_brush,
                buddies: vec![
                    Buddy::new(0, width as f32 * 0.22, height as f32, 1.0),
                    Buddy::new(1, width as f32 * 0.48, height as f32, -1.0),
                    Buddy::new(2, width as f32 * 0.72, height as f32, 1.0),
                    Buddy::new(3, width as f32 * 0.90, height as f32, -1.0),
                ],
                festive_rng: crate::snow::Rng::new(0xFE57A1),
                time: 0.0,
                tracker,
                balls,
                clumps: Vec::new(),
                _dcomp: dcomp,
                _dcomp_target: dcomp_target,
                _visual: visual,
                _d2d_factory: d2d_factory,
            })
        }
    }

    pub fn flake_count(&self) -> usize {
        self.snow.len()
    }

    pub fn ball_count(&self) -> usize {
        self.balls.list.len()
    }

    pub fn snow_mass(&self) -> f32 {
        self.tracker.snow_mass()
    }

    pub fn grab_ball(&mut self, pos: (f32, f32)) -> bool {
        self.balls.grab(pos)
    }

    pub fn drag_ball(&mut self, pos: (f32, f32)) {
        self.balls.drag_to(pos);
    }

    pub fn release_ball(&mut self, pos: (f32, f32)) -> bool {
        self.balls.release(pos)
    }

    pub fn is_dragging(&self) -> bool {
        self.balls.is_dragging() || self.buddies.iter().any(|b| b.dragging)
    }

    pub fn drag_any(&mut self, pos: (f32, f32)) {
        if self.balls.is_dragging() {
            self.balls.drag_to(pos);
        } else {
            self.drag_buddy(pos);
        }
    }

    pub fn release_any(&mut self, pos: (f32, f32)) -> bool {
        if self.balls.is_dragging() {
            self.balls.release(pos)
        } else {
            self.release_buddy()
        }
    }

    pub fn grab_buddy(&mut self, pos: (f32, f32)) -> bool {
        for b in &mut self.buddies {
            if b.falling || b.dragging {
                continue;
            }
            let dx = pos.0 - b.x;
            let dy = pos.1 - (b.y - 20.0);
            if dx * dx + dy * dy <= 18.0 * 18.0 {
                b.dragging = true;
                b.walking = false;
                b.drag_off = (b.x - pos.0, b.y - pos.1);
                b.drag_prev = pos;
                b.drag_last = std::time::Instant::now();
                b.drag_vel = (0.0, 0.0);
                return true;
            }
        }
        false
    }

    fn drag_buddy(&mut self, pos: (f32, f32)) {
        for b in &mut self.buddies {
            if !b.dragging {
                continue;
            }
            let now = std::time::Instant::now();
            let dt = now.duration_since(b.drag_last).as_secs_f32().max(0.001);
            b.drag_vel = (
                (pos.0 - b.drag_prev.0) / dt,
                (pos.1 - b.drag_prev.1) / dt,
            );
            b.drag_prev = pos;
            b.drag_last = now;
            b.x = pos.0 + b.drag_off.0;
            b.y = pos.1 + b.drag_off.1;
        }
    }

    fn release_buddy(&mut self) -> bool {
        let mut any = false;
        for b in &mut self.buddies {
            if !b.dragging {
                continue;
            }
            b.dragging = false;
            // Dropped onto a window? Stand on its snowy top instead of falling
            // through it.
            if let Some(idx) = self.tracker.window_at(b.x, b.y) {
                let host = self.tracker.host_for_index(idx);
                if let Some(pile) = self.tracker.pile(host) {
                    b.host = host;
                    b.host_x = pile.min_x;
                    b.x = b.x.clamp(pile.min_x + 22.0, pile.min_x + pile.width - 22.0);
                    b.y = pile.top_y - pile.height_at(b.x);
                    b.falling = false;
                    b.walking = true;
                    b.chute = 0.0;
                    b.vx = 0.0;
                    b.vy = 0.0;
                    any = true;
                    continue;
                }
            }
            b.falling = true;
            b.chute = 0.0;
            b.vx = (b.drag_vel.0 * 0.5).clamp(-500.0, 500.0);
            b.vy = (b.drag_vel.1 * 0.5).clamp(-350.0, 350.0);
            any = true;
        }
        any
    }

    /// Screen-local clickable circles for the hook thread's hit test.
    pub fn click_targets(&self) -> Vec<(f32, f32, f32)> {
        let mut out = Vec::new();
        for b in &self.balls.list {
            if !b.falling {
                out.push((b.x, b.y, b.r));
            }
        }
        for g in &self.gifts {
            out.push((g.x, g.y, 10.0));
        }
        for t in &self.trees {
            let bx = t.x_frac * self.width;
            let by = self.height - self.tracker.ground().height_at(bx) + 1.0;
            out.push((bx, by - 45.0 * t.scale, 26.0 * t.scale));
        }
        for b in &self.buddies {
            if !b.falling {
                out.push((b.x, b.y - 20.0, 18.0));
            }
        }
        out
    }

    pub fn claim_gift(&mut self, pos: (f32, f32)) -> bool {
        let mut found = None;
        for (i, g) in self.gifts.iter().enumerate() {
            let dx = pos.0 - g.x;
            let dy = pos.1 - g.y;
            if dx * dx + dy * dy <= 12.0 * 12.0 {
                found = Some(i);
                break;
            }
        }
        let Some(i) = found else { return false };
        let gift = self.gifts.remove(i);
        for k in 0..8 {
            let ang = k as f32 * std::f32::consts::TAU / 8.0
                + self.festive_rng.unit() * 0.4;
            let speed = self.festive_rng.range(40.0, 110.0);
            self.sparkles.push(Sparkle {
                x: gift.x,
                y: gift.y,
                vx: ang.cos() * speed,
                vy: ang.sin() * speed - 40.0,
                age: 0.0,
                life: self.festive_rng.range(0.5, 0.9),
            });
        }
        true
    }

    pub fn tap_tree(&mut self, pos: (f32, f32)) -> bool {
        let mut hit = None;
        for (i, t) in self.trees.iter().enumerate() {
            let bx = t.x_frac * self.width;
            let by = self.height - self.tracker.ground().height_at(bx) + 1.0;
            let s = t.scale;
            let dx = (pos.0 - bx).abs();
            let dy = pos.1 - by;
            if dx <= 26.0 * s && dy >= -95.0 * s && dy <= 8.0 {
                hit = Some(i);
                break;
            }
        }
        let Some(i) = hit else { return false };
        self.trees[i].impulse = 1.0;
        let bx = self.trees[i].x_frac * self.width;
        let by = self.height - self.tracker.ground().height_at(bx) + 1.0
            - 76.0 * self.trees[i].scale;
        for k in 0..6 {
            let ang = k as f32 * std::f32::consts::TAU / 6.0;
            self.sparkles.push(Sparkle {
                x: bx + ang.cos() * 6.0,
                y: by + ang.sin() * 6.0,
                vx: ang.cos() * 45.0,
                vy: ang.sin() * 45.0 - 20.0,
                age: 0.0,
                life: 0.7,
            });
        }
        // Shaking the tree drops a pair of pressies.
        for _ in 0..2 {
            self.gifts.push(Gift {
                x: bx + self.festive_rng.range(-22.0, 22.0),
                y: by + self.festive_rng.range(20.0, 40.0),
                vx: self.festive_rng.range(-50.0, 50.0),
                vy: self.festive_rng.range(20.0, 60.0),
                rest: false,
                red: self.festive_rng.unit() < 0.5,
                host: Host::Ground,
                host_x: 0.0,
                rest_age: 0.0,
            });
        }
        while self.gifts.len() > 24 {
            self.gifts.remove(0);
        }
        true
    }

    /// Returns the raw Present HRESULT so the caller can log anomalies
    /// (e.g. DXGI_STATUS_OCCLUDED = 0x087A0001).
    pub fn draw(
        &mut self,
        dt: f32,
        stats_text: &str,
        draw_content: bool,
        red_debug: bool,
    ) -> Result<i32> {
        self.time += dt;
        self.step_festive(dt);
        unsafe {
            // Track windows (throttled internally) and integrate snow.
            let poll = self.tracker.poll(
                (self.rect.left, self.rect.top),
                (self.width as i32, self.height as i32),
                Instant::now(),
            );
            self.clumps.extend(poll.clumps);

            // Snowballs follow the cursor over the snow bands.
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let cursor_local = (
                (cursor.x - self.rect.left) as f32,
                (cursor.y - self.rect.top) as f32,
            );
            let mut consume: Vec<Consume> = Vec::new();
            self.balls.update(
                cursor_local,
                &self.tracker,
                dt,
                self.height,
                &mut consume,
                &poll.shaken,
            );
            for c in &consume {
                let collected = self.tracker.consume(c.host, c.x0, c.x1, c.frac);
                if collected > 0.0 {
                    self.balls.grow(c.ball, collected);
                }
            }

            let mut landings = Vec::new();
            self.snow
                .update(dt, Some(&self.tracker), &mut landings);
            for l in &landings {
                self.tracker.land(l.window, l.x, l.amount);
            }
            update_clumps(
                &mut self.clumps,
                dt,
                &self.tracker,
                self.width,
                self.height,
            );

            self.ctx.BeginDraw();
            let clear = if red_debug {
                D2D1_COLOR_F {
                    r: 0.85,
                    g: 0.05,
                    b: 0.05,
                    a: 1.0,
                }
            } else {
                D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }
            };
            self.ctx.Clear(Some(&clear));

            if draw_content {
                // Snow sitting on window tops, back-to-front so front piles
                // cover the ones behind them.
                self.draw_piles()?;
                self.draw_balls()?;
                self.draw_garlands(cursor_local)?;
                self.draw_trees()?;
                self.draw_buddies();
                self.draw_plow();
                self.draw_meteors();
                self.draw_santa();
                self.draw_gifts();
                self.draw_sparkles();

                // Snow shaken off by a dragged window.
                for c in &self.clumps {
                    let e = D2D1_ELLIPSE {
                        point: Vector2 { x: c.x, y: c.y },
                        radiusX: c.r,
                        radiusY: c.r,
                    };
                    ID2D1RenderTarget::FillEllipse(&self.ctx, &e, &self.snow_brush);
                }

                for f in self.snow.flakes() {
                    let r = f.radius * 2.2;
                    let dst = D2D_RECT_F {
                        left: f.x - r,
                        top: f.y - r,
                        right: f.x + r,
                        bottom: f.y + r,
                    };
                    self.ctx.DrawBitmap(
                        &self.sprite,
                        Some(&dst),
                        f.opacity,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }

                // PoC stats readout.
                let text: Vec<u16> = stats_text.encode_utf16().collect();
                let rect = D2D_RECT_F {
                    left: 18.0,
                    top: 14.0,
                    right: (self.width - 18.0).max(200.0),
                    bottom: 42.0,
                };
                let shadow = D2D_RECT_F {
                    left: rect.left + 1.0,
                    top: rect.top + 1.0,
                    right: rect.right + 1.0,
                    bottom: rect.bottom + 1.0,
                };
                ID2D1RenderTarget::DrawText(
                    &self.ctx,
                    &text,
                    &self.text_format,
                    &shadow,
                    &self.shadow_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                ID2D1RenderTarget::DrawText(
                    &self.ctx,
                    &text,
                    &self.text_format,
                    &rect,
                    &self.text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            self.ctx.EndDraw(None, None)?;
            let hr = self.swapchain.Present(1, DXGI_PRESENT(0));
            Ok(hr.0)
        }
    }

    fn draw_piles(&self) -> Result<()> {
        for w in self.tracker.windows.iter().rev() {
            if let Some(p) = &w.pile {
                self.draw_pile(p)?;
            }
        }
        self.draw_pile(self.tracker.ground())?;
        Ok(())
    }

    fn draw_pile(&self, p: &Pile) -> Result<()> {
        unsafe {
            if p.heights.iter().all(|h| *h < 0.4) {
                return Ok(());
            }
            let geom = self._d2d_factory.CreatePathGeometry()?;
            {
                let sink = geom.Open()?;
                let mut pts: Vec<Vector2> = Vec::with_capacity(p.heights.len());
                for (i, h) in p.heights.iter().enumerate() {
                    let vis = p.visible.get(i).copied().unwrap_or(true);
                    let h = if vis { *h } else { 0.0 };
                    pts.push(Vector2 {
                        x: p.min_x + (i as f32 + 1.0) * COL_W,
                        y: p.top_y - h,
                    });
                }
                sink.BeginFigure(
                    Vector2 {
                        x: p.min_x,
                        y: p.top_y,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                sink.AddLines(&pts);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
            }
            let _ = ID2D1RenderTarget::FillGeometry(&self.ctx, &geom, &self.snow_brush, None);
            Ok(())
        }
    }

    fn draw_balls(&self) -> Result<()> {
        unsafe {
            for b in &self.balls.list {
                let dst = D2D_RECT_F {
                    left: b.x - b.r,
                    top: b.y - b.r,
                    right: b.x + b.r,
                    bottom: b.y + b.r,
                };
                self.ctx.DrawBitmap(
                    &self.ball_sprite,
                    Some(&dst),
                    1.0,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
            for b in &self.balls.list {
                match b.decor {
                    1 => self.draw_snowman_head(b)?,
                    2 => self.draw_snowman_body(b),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn fill_circle(&self, x: f32, y: f32, r: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            let e = D2D1_ELLIPSE {
                point: Vector2 { x, y },
                radiusX: r,
                radiusY: r,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &e, brush);
        }
    }

    fn draw_snowman_head(&self, b: &Ball) -> Result<()> {
        unsafe {
            let r = b.r;
            let eye = (r * 0.10).max(1.2);
            self.fill_circle(b.x - r * 0.30, b.y - r * 0.18, eye, &self.ink_brush);
            self.fill_circle(b.x + r * 0.30, b.y - r * 0.18, eye, &self.ink_brush);

            let geom = self._d2d_factory.CreatePathGeometry()?;
            {
                let sink = geom.Open()?;
                sink.BeginFigure(
                    Vector2 {
                        x: b.x + r * 0.02,
                        y: b.y - r * 0.02,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                sink.AddLines(&[
                    Vector2 {
                        x: b.x + r * 0.72,
                        y: b.y + r * 0.04,
                    },
                    Vector2 {
                        x: b.x + r * 0.02,
                        y: b.y + r * 0.14,
                    },
                ]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
            }
            let _ = ID2D1RenderTarget::FillGeometry(&self.ctx, &geom, &self.carrot_brush, None);

            let hat = D2D_RECT_F {
                left: b.x - r * 0.55,
                top: b.y - r - r * 0.75,
                right: b.x + r * 0.55,
                bottom: b.y - r + r * 0.08,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &hat, &self.hat_brush);
            let brim = D2D_RECT_F {
                left: b.x - r * 0.85,
                top: b.y - r + r * 0.02,
                right: b.x + r * 0.85,
                bottom: b.y - r + r * 0.20,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &brim, &self.hat_brush);

            let scarf = D2D_RECT_F {
                left: b.x - r * 0.8,
                top: b.y + r * 0.72,
                right: b.x + r * 0.8,
                bottom: b.y + r * 0.96,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &scarf, &self.red_brush);
        }
        Ok(())
    }

    fn draw_snowman_body(&self, b: &Ball) {
        let r = b.r;
        let dot = (r * 0.075).max(1.0);
        for k in 0..3 {
            let y = b.y - r * 0.15 + k as f32 * r * 0.28;
            self.fill_circle(b.x, y, dot, &self.ink_brush);
        }
    }

    // --- Stage 2: string lights -------------------------------------------

    fn draw_garlands(&self, cursor: (f32, f32)) -> Result<()> {
        // One long garland under the top of the work area.
        self.draw_garland(0.0, self.width, 2.0, 16.0, cursor, &[]);

        // The front-most ordinary windows get their own string on the top edge.
        let mut drawn = 0;
        for (i, w) in self.tracker.windows.iter().enumerate() {
            if !w.collect || w.rect.top < 0 || (w.rect.right - w.rect.left) < 280 {
                continue;
            }
            if drawn >= 5 {
                break;
            }
            drawn += 1;
            let front = &self.tracker.windows[..i];
            self.draw_garland(
                w.rect.left as f32,
                (w.rect.right - w.rect.left) as f32,
                w.rect.top as f32 + 1.0,
                11.0,
                cursor,
                front,
            );
        }
        Ok(())
    }

    fn draw_trees(&self) -> Result<()> {
        unsafe {
            for tree in &self.trees {
                let base_x = tree.x_frac * self.width;
                let ground_h = self.tracker.ground().height_at(base_x);
                let base_y = self.height - ground_h + 1.0;
                let angle = (self.time * 0.55 + tree.phase).sin() * 0.018
                    + tree.impulse * (self.time * 14.0).sin() * 0.09;
                let s = tree.scale;
                let (sn, cs) = angle.sin_cos();
                let transform = Matrix3x2 {
                    m11: s * cs,
                    m12: s * sn,
                    m21: -s * sn,
                    m22: s * cs,
                    m31: base_x,
                    m32: base_y,
                };
                let _ = self.ctx.SetTransform(&transform);

                let trunk = D2D_RECT_F {
                    left: -5.5,
                    top: -14.0,
                    right: 5.5,
                    bottom: 0.0,
                };
                let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &trunk, &self.trunk_brush);

                for (i, geom) in self.tree_tiers.iter().enumerate() {
                    let _ = ID2D1RenderTarget::FillGeometry(
                        &self.ctx,
                        geom,
                        &self.tier_brushes[i],
                        None,
                    );
                }

                // Snow catching on each tier's lower edge.
                let edges = [(-28.0f32, -11.0f32), (-22.0, -28.0), (-15.0, -46.0)];
                for (hw, by) in edges {
                    let _ = ID2D1RenderTarget::DrawLine(
                        &self.ctx,
                        Vector2 {
                            x: -hw * 0.85,
                            y: by + 1.5,
                        },
                        Vector2 { x: 0.0, y: by + 5.0 },
                        &self.snow_brush,
                        2.0,
                        None,
                    );
                    let _ = ID2D1RenderTarget::DrawLine(
                        &self.ctx,
                        Vector2 { x: 0.0, y: by + 5.0 },
                        Vector2 {
                            x: hw * 0.85,
                            y: by + 1.5,
                        },
                        &self.snow_brush,
                        2.0,
                        None,
                    );
                }

                self.draw_gift(-15.0, -5.0, 11.0, &self.gift_red_brush);
                self.draw_gift(14.0, -4.5, 10.0, &self.gift_green_brush);

                let baubles = [
                    (-8.0f32, -30.0f32, 0usize),
                    (9.0, -34.0, 1),
                    (-4.0, -52.0, 2),
                    (6.0, -50.0, 0),
                ];
                for (bx, by, ci) in baubles {
                    let e = D2D1_ELLIPSE {
                        point: Vector2 { x: bx, y: by },
                        radiusX: 2.2,
                        radiusY: 2.2,
                    };
                    let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &e, &self.bulb_brushes[ci]);
                }

                let glow = D2D1_ELLIPSE {
                    point: Vector2 { x: 0.0, y: -76.0 },
                    radiusX: 11.0,
                    radiusY: 11.0,
                };
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &glow, &self.glow_brushes[1]);
                let _ = ID2D1RenderTarget::FillGeometry(
                    &self.ctx,
                    &self.tree_star,
                    &self.star_brush,
                    None,
                );
            }
            let identity = Matrix3x2::identity();
            let _ = self.ctx.SetTransform(&identity);
        }
        Ok(())
    }

    fn draw_gift(&self, cx: f32, cy: f32, size: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            let box_rect = D2D_RECT_F {
                left: cx - size * 0.5,
                top: cy - size * 0.43,
                right: cx + size * 0.5,
                bottom: cy + size * 0.43,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &box_rect, brush);
            let ribbon = D2D_RECT_F {
                left: cx - 1.1,
                top: cy - size * 0.43,
                right: cx + 1.1,
                bottom: cy + size * 0.43,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &ribbon, &self.ribbon_brush);
        }
    }

    fn step_festive(&mut self, dt: f32) {
        for t in &mut self.trees {
            t.impulse = (t.impulse - 3.0 * dt).max(0.0);
        }
        for s in &mut self.sparkles {
            s.age += dt;
            s.x += s.vx * dt;
            s.y += s.vy * dt;
            s.vy += 180.0 * dt;
        }
        self.sparkles.retain(|s| s.age < s.life);

        // Shooting stars.
        self.meteor_timer -= dt;
        if self.meteor_timer <= 0.0 {
            self.meteor_timer = self.festive_rng.range(6.0, 14.0);
            if self.meteors.len() < 2 {
                let x = self.width * self.festive_rng.range(0.35, 0.95);
                let y = self.height * self.festive_rng.range(0.05, 0.30);
                let ang = self.festive_rng.range(0.35, 0.65);
                let speed = self.festive_rng.range(700.0, 1100.0);
                self.meteors.push(Meteor {
                    x,
                    y,
                    vx: -speed * ang.cos(),
                    vy: speed * ang.sin(),
                    age: 0.0,
                    life: self.festive_rng.range(0.8, 1.3),
                });
            }
        }
        for m in &mut self.meteors {
            m.age += dt;
        }
        self.meteors.retain(|m| m.age < m.life);

        // Santa's sleigh crosses the sky now and then, dropping gifts.
        self.santa_timer -= dt;
        if self.santa.is_none() && self.santa_timer <= 0.0 {
            self.santa_timer = self.festive_rng.range(55.0, 110.0);
            self.santa = Some(Santa {
                x: -130.0,
                y: self.height * self.festive_rng.range(0.10, 0.22),
                speed: self.festive_rng.range(170.0, 240.0),
                gift_timer: 1.6,
            });
        }
        let mut drop_at: Option<(f32, f32, bool)> = None;
        if let Some(s) = &mut self.santa {
            s.x += s.speed * dt;
            s.gift_timer -= dt;
            if s.gift_timer <= 0.0 {
                s.gift_timer = self.festive_rng.range(1.8, 3.4);
                drop_at = Some((
                    s.x - 16.0,
                    s.y + 8.0,
                    self.festive_rng.unit() < 0.5,
                ));
            }
            if s.x > self.width + 140.0 {
                self.santa = None;
            }
        }
        if let Some((x, y, red)) = drop_at {
            self.gifts.push(Gift {
                x,
                y,
                vx: self.festive_rng.range(-25.0, 25.0),
                vy: self.festive_rng.range(40.0, 90.0),
                rest: false,
                red,
                host: Host::Ground,
                host_x: 0.0,
                rest_age: 0.0,
            });
        }
        step_gifts(&mut self.gifts, &self.tracker, self.height, dt);

        // Automatic snowplow on the snowiest window.
        self.plow_timer -= dt;
        if self.plow.is_none() && self.plow_timer <= 0.0 {
            self.plow_timer = self.festive_rng.range(35.0, 70.0);
            let mut best: Option<(usize, f32)> = None;
            for (i, w) in self.tracker.windows.iter().enumerate() {
                let Some(p) = &w.pile else { continue };
                if p.width < 260.0 {
                    continue;
                }
                let mass: f32 = p.heights.iter().sum();
                if mass < 40.0 {
                    continue;
                }
                if best.map_or(true, |(_, m)| mass > m) {
                    best = Some((i, mass));
                }
            }
            if let Some((i, _)) = best {
                let w = &self.tracker.windows[i];
                let dir = if self.festive_rng.unit() < 0.5 {
                    1.0
                } else {
                    -1.0
                };
                let x = if dir > 0.0 {
                    w.rect.left as f32 - 46.0
                } else {
                    w.rect.right as f32 + 46.0
                };
                self.plow = Some(Plow {
                    host: crate::windows::Host::Window(w.hwnd.0 as isize),
                    x,
                    dir,
                    speed: self.festive_rng.range(130.0, 210.0),
                    wave: 0.0,
                });
            }
        }

        // Desktop buddies walk the bottom snow; while dragged they follow the
        // cursor, and they float down under a parachute if dropped.
        for b in &mut self.buddies {
            if b.dragging {
                continue;
            }
            if b.falling {
                b.chute += dt;
                if b.chute > 0.16 {
                    // Open canopy: slow terminal fall with a gentle sway.
                    b.vy += 700.0 * dt;
                    if b.vy > 70.0 {
                        b.vy = 70.0;
                    }
                    let sway = (b.phase + self.time * 1.9).sin() * 26.0;
                    b.vx += (sway - b.vx) * (dt * 2.5).min(1.0);
                } else {
                    b.vy += 1500.0 * dt;
                }
                b.x += b.vx * dt;
                b.y += b.vy * dt;
                if let Some((idx, top)) = self.tracker.surface_at(b.x, b.y - 16.0) {
                    if b.y >= top {
                        b.y = top;
                        b.host = self.tracker.host_for_index(idx);
                        b.host_x = self
                            .tracker
                            .pile(b.host)
                            .map(|p| p.min_x)
                            .unwrap_or(0.0);
                        b.falling = false;
                        b.walking = true;
                        b.chute = 0.0;
                        b.vx = 0.0;
                        b.vy = 0.0;
                    }
                }
                if b.y > self.height + 80.0 {
                    b.y = self.height;
                    b.falling = false;
                    b.walking = true;
                    b.chute = 0.0;
                }
                continue;
            }
            // Walk along whatever surface the buddy is standing on: a window
            // top or the ground. If that surface disappears, fall.
            let Some(pile) = self.tracker.pile(b.host) else {
                b.falling = true;
                b.chute = 0.0;
                b.vx = 0.0;
                b.vy = 0.0;
                continue;
            };
            let shift = pile.min_x - b.host_x;
            if shift.abs() > 0.01 {
                b.x += shift;
                b.host_x = pile.min_x;
            }
            let (lo, hi) = match b.host {
                crate::windows::Host::Ground => (26.0, self.width - 26.0),
                crate::windows::Host::Window(_) => {
                    (pile.min_x + 22.0, pile.min_x + pile.width - 22.0)
                }
            };
            if hi - lo < 20.0 {
                b.dir = -b.dir;
            } else {
                b.phase += dt * 7.0;
                b.x += b.dir * b.speed * dt;
                if b.x < lo {
                    b.x = lo;
                    b.dir = 1.0;
                }
                if b.x > hi {
                    b.x = hi;
                    b.dir = -1.0;
                }
            }
            b.y = pile.top_y - pile.height_at(b.x);
        }

        let mut despawn = false;
        if let Some(p) = &mut self.plow {
            let pile_info = self
                .tracker
                .pile(p.host)
                .map(|q| (q.min_x, q.min_x + q.width));
            match pile_info {
                Some((left, right)) => {
                    p.x += p.dir * p.speed * dt;
                    let blade_x = p.x + p.dir * 18.0;
                    let got =
                        self.tracker
                            .consume(p.host, blade_x - 14.0, blade_x + 14.0, 0.85);
                    p.wave = (p.wave + got * 0.35).min(16.0);
                    p.wave = (p.wave - dt * 1.2).max(0.0);
                    if (p.dir > 0.0 && p.x > right + 60.0)
                        || (p.dir < 0.0 && p.x < left - 60.0)
                    {
                        despawn = true;
                    }
                }
                None => despawn = true,
            }
        }
        if despawn {
            self.plow = None;
        }
    }

    fn draw_plow(&self) {
        let Some(p) = &self.plow else { return };
        let Some(pile) = self.tracker.pile(p.host) else {
            return;
        };
        let base_y = pile.top_y - 2.0;
        let sc = (self.height / 1080.0).clamp(0.8, 2.0) * 1.1;
        let transform = Matrix3x2 {
            m11: p.dir * sc,
            m12: 0.0,
            m21: 0.0,
            m22: sc,
            m31: p.x,
            m32: base_y,
        };
        unsafe {
            let _ = self.ctx.SetTransform(&transform);

            let wave = D2D1_ELLIPSE {
                point: Vector2 { x: 20.0, y: 0.0 },
                radiusX: 13.0,
                radiusY: (p.wave * 0.45).max(2.5),
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &wave, &self.snow_brush);

            let blade = D2D_RECT_F {
                left: 14.0,
                top: -13.0,
                right: 18.0,
                bottom: -1.0,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &blade, &self.ink_brush);
            let body = D2D_RECT_F {
                left: -16.0,
                top: -10.0,
                right: 14.0,
                bottom: -2.0,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &body, &self.plow_brush);
            let cab = D2D_RECT_F {
                left: -12.0,
                top: -17.0,
                right: -2.0,
                bottom: -10.0,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &cab, &self.snow_brush);
            for wx in [-10.0f32, 4.0] {
                let wheel = D2D1_ELLIPSE {
                    point: Vector2 { x: wx, y: -1.0 },
                    radiusX: 3.2,
                    radiusY: 3.2,
                };
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &wheel, &self.ink_brush);
            }
            let beacon = D2D1_ELLIPSE {
                point: Vector2 { x: -7.0, y: -19.0 },
                radiusX: 2.0,
                radiusY: 2.0,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &beacon, &self.star_brush);

            let identity = Matrix3x2::identity();
            let _ = self.ctx.SetTransform(&identity);
        }
    }

    fn draw_buddies(&self) {
        let sc = (self.height / 1080.0).clamp(0.8, 2.0) * 1.3;
        unsafe {
            for b in &self.buddies {
                let bob = if b.walking && !b.falling {
                    (b.phase).sin().abs() * 2.0 * sc
                } else {
                    0.0
                };
                let transform = Matrix3x2 {
                    m11: b.dir * sc,
                    m12: 0.0,
                    m21: 0.0,
                    m22: sc,
                    m31: b.x,
                    m32: b.y - bob,
                };
                let _ = self.ctx.SetTransform(&transform);
                match b.kind {
                    0 => self.draw_puppy(),
                    1 => self.draw_penguin(),
                    2 => self.draw_reindeer(),
                    _ => self.draw_gingerbread(),
                }
                if b.falling {
                    // Scalloped red/white canopy that inflates, tilts with the
                    // wind and hangs from two strings.
                    let open = (b.chute / 0.16).clamp(0.15, 1.0);
                    let angle = (b.vx * 0.0015
                        + (self.time * 1.7 + b.phase).sin() * 0.06)
                        .clamp(-0.22, 0.22);
                    let (sn, cs) = angle.sin_cos();
                    let chute_transform = Matrix3x2 {
                        m11: cs * sc,
                        m12: sn * sc,
                        m21: -sn * sc,
                        m22: cs * sc,
                        m31: b.x,
                        m32: b.y - bob,
                    };
                    let _ = self.ctx.SetTransform(&chute_transform);

                    let _ = ID2D1RenderTarget::DrawLine(
                        &self.ctx,
                        Vector2 {
                            x: -13.0 * open,
                            y: -46.0,
                        },
                        Vector2 { x: -4.0, y: -30.0 },
                        &self.ink_brush,
                        0.7,
                        None,
                    );
                    let _ = ID2D1RenderTarget::DrawLine(
                        &self.ctx,
                        Vector2 {
                            x: 13.0 * open,
                            y: -46.0,
                        },
                        Vector2 { x: 4.0, y: -30.0 },
                        &self.ink_brush,
                        0.7,
                        None,
                    );
                    for i in 0..5 {
                        let u = i as f32 / 4.0;
                        let cx = (-15.0 + 30.0 * u) * open;
                        let cy =
                            -47.0 - (std::f32::consts::PI * u).sin() * 5.0 * open;
                        let r = 6.2 * open;
                        let brush = if i % 2 == 0 {
                            &self.snow_brush
                        } else {
                            &self.red_brush
                        };
                        let canopy = D2D1_ELLIPSE {
                            point: Vector2 { x: cx, y: cy },
                            radiusX: r,
                            radiusY: r * 0.8,
                        };
                        let _ = ID2D1RenderTarget::FillEllipse(
                            &self.ctx,
                            &canopy,
                            brush,
                        );
                    }
                    self.fill_circle(0.0, -52.0 * open, 1.8 * open, &self.ribbon_brush);
                }
            }
            let identity = Matrix3x2::identity();
            let _ = self.ctx.SetTransform(&identity);
        }
    }

    fn draw_puppy(&self) {
        unsafe {
            let body = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -12.0 },
                radiusX: 10.0,
                radiusY: 8.0,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &body, &self.trunk_brush);
            let _ = ID2D1RenderTarget::DrawLine(
                &self.ctx,
                Vector2 { x: -9.0, y: -12.0 },
                Vector2 { x: -15.0, y: -18.0 },
                &self.trunk_brush,
                2.0,
                None,
            );
            for (ex, ang) in [(-7.0f32, -0.35f32), (7.0, 0.35)] {
                let ear = D2D1_ELLIPSE {
                    point: Vector2 {
                        x: ex,
                        y: -32.0,
                    },
                    radiusX: 3.6,
                    radiusY: 6.5,
                };
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &ear, &self.trunk_brush);
                let _ = ang;
            }
            let head = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -27.0 },
                radiusX: 8.0,
                radiusY: 7.5,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &head, &self.trunk_brush);
            let muzzle = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -24.5 },
                radiusX: 4.5,
                radiusY: 3.2,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &muzzle, &self.snow_brush);
            self.fill_circle(-3.0, -29.0, 1.2, &self.ink_brush);
            self.fill_circle(3.0, -29.0, 1.2, &self.ink_brush);
            self.fill_circle(0.0, -25.5, 1.5, &self.ink_brush);
            for lx in [-5.0f32, 5.0] {
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    Vector2 { x: lx, y: -6.0 },
                    Vector2 { x: lx, y: 0.0 },
                    &self.trunk_brush,
                    2.2,
                    None,
                );
            }
        }
    }

    fn draw_penguin(&self) {
        unsafe {
            let body = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -15.0 },
                radiusX: 9.5,
                radiusY: 13.0,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &body, &self.ink_brush);
            let belly = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -13.0 },
                radiusX: 6.5,
                radiusY: 10.0,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &belly, &self.snow_brush);
            let head = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -31.0 },
                radiusX: 7.0,
                radiusY: 6.8,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &head, &self.ink_brush);
            self.fill_circle(-2.8, -32.0, 1.6, &self.snow_brush);
            self.fill_circle(2.8, -32.0, 1.6, &self.snow_brush);
            self.fill_circle(-2.8, -32.0, 0.8, &self.ink_brush);
            self.fill_circle(2.8, -32.0, 0.8, &self.ink_brush);
            let beak = D2D1_ELLIPSE {
                point: Vector2 { x: 3.4, y: -29.2 },
                radiusX: 3.0,
                radiusY: 1.6,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &beak, &self.carrot_brush);
            for fx in [-4.0f32, 4.0] {
                let foot = D2D1_ELLIPSE {
                    point: Vector2 { x: fx, y: -1.2 },
                    radiusX: 3.0,
                    radiusY: 1.6,
                };
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &foot, &self.carrot_brush);
            }
        }
    }

    fn draw_reindeer(&self) {
        unsafe {
            let body = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -11.0 },
                radiusX: 9.0,
                radiusY: 7.0,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &body, &self.trunk_brush);
            for lx in [-6.0f32, -2.0, 3.0, 6.0] {
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    Vector2 { x: lx, y: -6.0 },
                    Vector2 { x: lx, y: 0.0 },
                    &self.trunk_brush,
                    1.8,
                    None,
                );
            }
            let head = D2D1_ELLIPSE {
                point: Vector2 { x: 6.0, y: -24.0 },
                radiusX: 6.5,
                radiusY: 6.0,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &head, &self.trunk_brush);
            let snout = D2D1_ELLIPSE {
                point: Vector2 { x: 10.0, y: -22.0 },
                radiusX: 3.6,
                radiusY: 2.6,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &snout, &self.trunk_brush);
            self.fill_circle(13.0, -22.5, 1.6, &self.red_brush);
            self.fill_circle(7.0, -26.0, 1.0, &self.ink_brush);
            for (dx, dy) in [(-2.0f32, -5.0f32), (2.0, -5.0)] {
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    Vector2 { x: 6.0 + dx, y: -29.0 },
                    Vector2 {
                        x: 6.0 + dx * 2.0,
                        y: -37.0 + dy,
                    },
                    &self.trunk_brush,
                    1.5,
                    None,
                );
            }
            let tail = D2D1_ELLIPSE {
                point: Vector2 { x: -9.0, y: -14.0 },
                radiusX: 2.2,
                radiusY: 2.2,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &tail, &self.snow_brush);
        }
    }

    fn draw_gingerbread(&self) {
        unsafe {
            let body = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -13.0 },
                radiusX: 9.0,
                radiusY: 10.0,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &body, &self.trunk_brush);
            let head = D2D1_ELLIPSE {
                point: Vector2 { x: 0.0, y: -27.0 },
                radiusX: 7.0,
                radiusY: 6.5,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &head, &self.trunk_brush);
            for (ax, ay) in [(-10.0f32, -16.0f32), (10.0, -16.0)] {
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    Vector2 { x: 0.0, y: -16.0 },
                    Vector2 { x: ax, y: ay },
                    &self.trunk_brush,
                    4.0,
                    None,
                );
                self.fill_circle(ax, ay, 2.0, &self.snow_brush);
            }
            for lx in [-4.0f32, 4.0] {
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    Vector2 { x: lx, y: -5.0 },
                    Vector2 { x: lx, y: 0.0 },
                    &self.trunk_brush,
                    3.5,
                    None,
                );
            }
            self.fill_circle(-2.5, -28.5, 1.2, &self.ink_brush);
            self.fill_circle(2.5, -28.5, 1.2, &self.ink_brush);
            // Icing smile and buttons.
            for (bx, by) in [(-3.5f32, -23.5f32), (0.0, -22.0), (3.5, -23.5)] {
                let e = D2D1_ELLIPSE {
                    point: Vector2 { x: bx, y: by },
                    radiusX: 1.0,
                    radiusY: 1.0,
                };
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &e, &self.snow_brush);
            }
            for (i, (bx, by)) in [(-2.0f32, -13.0f32), (0.0, -9.0), (2.0, -5.0)]
                .iter()
                .enumerate()
            {
                let brush = match i % 3 {
                    0 => &self.gift_red_brush,
                    1 => &self.bulb_brushes[2],
                    _ => &self.gift_green_brush,
                };
                self.fill_circle(*bx, *by, 1.2, brush);
            }
        }
    }

    fn draw_meteors(&self) {
        unsafe {
            for m in &self.meteors {
                let t = (m.age / m.life).clamp(0.0, 1.0);
                let fade = (1.0 - t) * (t * 6.0).min(1.0);
                if fade <= 0.01 {
                    continue;
                }
                let head = Vector2 {
                    x: m.x + m.vx * m.age,
                    y: m.y + m.vy * m.age,
                };
                let tail = Vector2 {
                    x: head.x - m.vx * 0.14,
                    y: head.y - m.vy * 0.14,
                };
                self.meteor_glow_brush.SetOpacity(0.35 * fade);
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    tail,
                    head,
                    &self.meteor_glow_brush,
                    5.0,
                    None,
                );
                self.meteor_core_brush.SetOpacity(0.95 * fade);
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    tail,
                    head,
                    &self.meteor_core_brush,
                    1.6,
                    None,
                );
            }
        }
    }

    fn draw_santa(&self) {
        let Some(s) = &self.santa else { return };
        let sc = (self.height / 1080.0).clamp(0.8, 2.0) * 1.4;
        let x = s.x;
        let y = s.y;
        unsafe {
            let glow = D2D1_ELLIPSE {
                point: Vector2 {
                    x: x - 10.0 * sc,
                    y,
                },
                radiusX: 34.0 * sc,
                radiusY: 20.0 * sc,
            };
            self.glow_brushes[1].SetOpacity(0.16);
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &glow, &self.glow_brushes[1]);
            self.glow_brushes[1].SetOpacity(0.22);

            // Two reindeer.
            for i in 0..2 {
                let rx = x + (38.0 + i as f32 * 24.0) * sc;
                let body = D2D1_ELLIPSE {
                    point: Vector2 {
                        x: rx,
                        y: y + 3.0 * sc,
                    },
                    radiusX: 8.0 * sc,
                    radiusY: 5.0 * sc,
                };
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &body, &self.trunk_brush);
                for k in -1..=1 {
                    let lx = rx + k as f32 * 4.0 * sc;
                    let _ = ID2D1RenderTarget::DrawLine(
                        &self.ctx,
                        Vector2 {
                            x: lx,
                            y: y + 6.0 * sc,
                        },
                        Vector2 {
                            x: lx,
                            y: y + 13.0 * sc,
                        },
                        &self.trunk_brush,
                        1.2 * sc,
                        None,
                    );
                }
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    Vector2 {
                        x: rx,
                        y: y - 1.0 * sc,
                    },
                    Vector2 {
                        x: rx - 3.0 * sc,
                        y: y - 8.0 * sc,
                    },
                    &self.trunk_brush,
                    1.0 * sc,
                    None,
                );
                let _ = ID2D1RenderTarget::DrawLine(
                    &self.ctx,
                    Vector2 {
                        x: rx,
                        y: y - 1.0 * sc,
                    },
                    Vector2 {
                        x: rx + 3.0 * sc,
                        y: y - 8.0 * sc,
                    },
                    &self.trunk_brush,
                    1.0 * sc,
                    None,
                );
            }

            let _ = ID2D1RenderTarget::DrawLine(
                &self.ctx,
                Vector2 {
                    x: x + 4.0 * sc,
                    y: y - 1.0 * sc,
                },
                Vector2 {
                    x: x + 38.0 * sc,
                    y: y + 2.0 * sc,
                },
                &self.ink_brush,
                0.8 * sc,
                None,
            );

            let body = D2D_RECT_F {
                left: x - 30.0 * sc,
                top: y - 8.0 * sc,
                right: x + 8.0 * sc,
                bottom: y + 6.0 * sc,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &body, &self.red_brush);
            let front = D2D1_ELLIPSE {
                point: Vector2 {
                    x: x + 8.0 * sc,
                    y: y + 1.0 * sc,
                },
                radiusX: 6.0 * sc,
                radiusY: 7.0 * sc,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &front, &self.red_brush);
            let trim = D2D_RECT_F {
                left: x - 30.0 * sc,
                top: y + 3.0 * sc,
                right: x + 12.0 * sc,
                bottom: y + 5.0 * sc,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &trim, &self.star_brush);
            let _ = ID2D1RenderTarget::DrawLine(
                &self.ctx,
                Vector2 {
                    x: x - 32.0 * sc,
                    y: y + 11.0 * sc,
                },
                Vector2 {
                    x: x + 14.0 * sc,
                    y: y + 11.0 * sc,
                },
                &self.ink_brush,
                1.6 * sc,
                None,
            );

            // Santa: red hat, white pom and face.
            let hat_x = x - 16.0 * sc;
            let hat_y = y - 9.0 * sc;
            let _ = ID2D1RenderTarget::DrawLine(
                &self.ctx,
                Vector2 {
                    x: hat_x - 4.0 * sc,
                    y: hat_y,
                },
                Vector2 {
                    x: hat_x,
                    y: hat_y - 9.0 * sc,
                },
                &self.red_brush,
                2.5 * sc,
                None,
            );
            let pom = D2D1_ELLIPSE {
                point: Vector2 {
                    x: hat_x,
                    y: hat_y - 9.0 * sc,
                },
                radiusX: 2.2 * sc,
                radiusY: 2.2 * sc,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &pom, &self.snow_brush);
            let head = D2D1_ELLIPSE {
                point: Vector2 {
                    x: hat_x,
                    y: hat_y + 2.0 * sc,
                },
                radiusX: 3.0 * sc,
                radiusY: 3.0 * sc,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &head, &self.snow_brush);

            // Sparkle trail behind the sleigh.
            for i in 0..3 {
                let sx = x - (45.0 + i as f32 * 14.0) * sc;
                let sy = y + 5.0 * sc + (self.time * 3.0 + i as f32).sin() * 3.0 * sc;
                let dot = D2D1_ELLIPSE {
                    point: Vector2 { x: sx, y: sy },
                    radiusX: 1.6 * sc,
                    radiusY: 1.6 * sc,
                };
                self.glow_brushes[1].SetOpacity(0.5 - i as f32 * 0.12);
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &dot, &self.glow_brushes[1]);
            }
            self.glow_brushes[1].SetOpacity(0.22);
        }
    }

    fn draw_gifts(&self) {
        let sc = (self.height / 1080.0).clamp(0.8, 2.0);
        unsafe {
            for g in &self.gifts {
                let w = 7.0 * sc;
                let h = 6.0 * sc;
                let rect = D2D_RECT_F {
                    left: g.x - w * 0.5,
                    top: g.y - h * 0.5,
                    right: g.x + w * 0.5,
                    bottom: g.y + h * 0.5,
                };
                let brush = if g.red {
                    &self.gift_red_brush
                } else {
                    &self.gift_green_brush
                };
                let alpha = if g.rest {
                    ((GIFT_REST_LIFETIME - g.rest_age) / GIFT_FADE_SECS).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let _ = brush.SetOpacity(alpha);
                let _ = self.ribbon_brush.SetOpacity(alpha);
                let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &rect, brush);
                let ribbon = D2D_RECT_F {
                    left: g.x - 0.9 * sc,
                    top: rect.top,
                    right: g.x + 0.9 * sc,
                    bottom: rect.bottom,
                };
                let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &ribbon, &self.ribbon_brush);
            }
            let _ = self.gift_red_brush.SetOpacity(1.0);
            let _ = self.gift_green_brush.SetOpacity(1.0);
            let _ = self.ribbon_brush.SetOpacity(1.0);
        }
    }

    fn draw_sparkles(&self) {
        unsafe {
            for s in &self.sparkles {
                let alpha = (1.0 - s.age / s.life).clamp(0.0, 1.0);
                let e = D2D1_ELLIPSE {
                    point: Vector2 { x: s.x, y: s.y },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                self.star_brush.SetOpacity(alpha);
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &e, &self.star_brush);
            }
            self.star_brush.SetOpacity(1.0);
        }
    }

    fn covered(&self, front: &[TrackedWindow], x: f32, y: f32) -> bool {
        front.iter().any(|w| {
            x >= w.rect.left as f32
                && x < w.rect.right as f32
                && y >= w.rect.top as f32
                && y < w.rect.bottom as f32
        })
    }

    fn draw_garland(
        &self,
        min_x: f32,
        width: f32,
        base_y: f32,
        sag: f32,
        cursor: (f32, f32),
        front: &[TrackedWindow],
    ) {
        if width < 110.0 {
            return;
        }
        let swags = ((width / 160.0).round() as usize).max(1);
        let sw = width / swags as f32;
        let t = self.time;
        let scale = (self.height / 1080.0).clamp(0.8, 2.0);
        let mut bulb_index = 0usize;
        unsafe {
            // One path for the whole string: a new figure starts whenever the
            // string passes behind a window in front.
            if let Ok(geom) = self._d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    let mut open = false;
                    let mut prev: Option<Vector2> = None;
                    for k in 0..swags {
                        let x0 = min_x + k as f32 * sw;
                        for s in 0..=8 {
                            let u = s as f32 / 8.0;
                            let px = x0 + u * sw;
                            let py = base_y + sag * (std::f32::consts::PI * u).sin();
                            if let Some(p0) = prev {
                                let mx = (p0.x + px) * 0.5;
                                let my = (p0.y + py) * 0.5;
                                if self.covered(front, mx, my) {
                                    if open {
                                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                        open = false;
                                    }
                                } else {
                                    if !open {
                                        sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
                                        open = true;
                                    }
                                    sink.AddLine(Vector2 { x: px, y: py });
                                }
                            }
                            prev = Some(Vector2 { x: px, y: py });
                        }
                    }
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    let _ = sink.Close();
                }
                let _ = ID2D1RenderTarget::DrawGeometry(
                    &self.ctx,
                    &geom,
                    &self.garland_string_brush,
                    1.3 * scale,
                    None,
                );
            }

            // Three bulbs per swag: soft glow plus a crisp colored core.
            for k in 0..swags {
                let x0 = min_x + k as f32 * sw;
                for b in 0..3 {
                    let u = (b as f32 + 0.5) / 3.0;
                    let bx = x0 + u * sw;
                    let by = base_y + sag * (std::f32::consts::PI * u).sin() + 3.5 * scale;
                    let ci = bulb_index % 4;
                    bulb_index += 1;
                    if self.covered(front, bx, by) {
                        continue;
                    }
                    let phase = bulb_index as f32 * 0.7;
                    let s = 0.5 + 0.5 * (t * 2.6 + phase).sin();
                    let mut boost = 0.0;
                    let dx = cursor.0 - bx;
                    let dy = cursor.1 - by;
                    if dx * dx + dy * dy < 22.0 * 22.0 {
                        boost = 0.55;
                    }
                    let glow_r = (9.0 + 5.0 * s + boost * 5.0) * scale;
                    let glow = D2D1_ELLIPSE {
                        point: Vector2 { x: bx, y: by },
                        radiusX: glow_r,
                        radiusY: glow_r,
                    };
                    let _ =
                        ID2D1RenderTarget::FillEllipse(&self.ctx, &glow, &self.glow_brushes[ci]);
                    let core_r = (2.7 + 0.8 * s + boost * 1.2) * scale;
                    let core = D2D1_ELLIPSE {
                        point: Vector2 { x: bx, y: by },
                        radiusX: core_r * 0.78,
                        radiusY: core_r,
                    };
                    let _ =
                        ID2D1RenderTarget::FillEllipse(&self.ctx, &core, &self.bulb_brushes[ci]);
                }
            }
        }
    }
}

fn update_clumps(
    clumps: &mut Vec<Clump>,
    dt: f32,
    tracker: &WindowTracker,
    width: f32,
    height: f32,
) {
    for c in clumps.iter_mut() {
        if !c.alive {
            continue;
        }
        c.vy += 900.0 * dt;
        c.x += c.vx * dt;
        c.y += c.vy * dt;
        if c.vy > 0.0 {
            if let Some((_, top)) = tracker.surface_at(c.x, c.y) {
                if c.y + c.r >= top {
                    c.alive = false;
                    continue;
                }
            }
        }
        if c.y - c.r > height || c.x < -30.0 || c.x > width + 30.0 {
            c.alive = false;
        }
    }
    clumps.retain(|c| c.alive);
}

/// Pre-render a soft white dot (premultiplied BGRA) used for every flake.
fn make_sprite(ctx: &ID2D1DeviceContext) -> Result<ID2D1Bitmap1> {
    const S: usize = 64;
    let mut pixels = vec![0u8; S * S * 4];
    let c = (S as f32 - 1.0) * 0.5;
    let max_r = S as f32 * 0.5;
    for y in 0..S {
        for x in 0..S {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let r = (dx * dx + dy * dy).sqrt() / max_r;
            if r >= 1.0 {
                continue;
            }
            // Smooth falloff, fully opaque in the core.
            let t = ((1.0 - r) / 0.55).min(1.0);
            let a = t * t * (3.0 - 2.0 * t);
            let v = (a * 255.0) as u8;
            let i = (y * S + x) * 4;
            pixels[i] = v; // B
            pixels[i + 1] = v; // G
            pixels[i + 2] = v; // R
            pixels[i + 3] = v; // A (premultiplied white)
        }
    }

    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        colorContext: ManuallyDrop::new(None),
    };
    unsafe {
        ctx.CreateBitmap(
            D2D_SIZE_U {
                width: S as u32,
                height: S as u32,
            },
            Some(pixels.as_ptr() as *const _),
            (S * 4) as u32,
            &props,
        )
    }
}

/// Shaded snowball sprite (premultiplied BGRA), light from the top-left.
fn make_ball_sprite(ctx: &ID2D1DeviceContext) -> Result<ID2D1Bitmap1> {
    const S: usize = 64;
    let mut pixels = vec![0u8; S * S * 4];
    let c = (S as f32 - 1.0) * 0.5;
    let radius = S as f32 * 0.5 - 1.0;
    for y in 0..S {
        for x in 0..S {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let d = (dx * dx + dy * dy).sqrt();
            if d > radius {
                continue;
            }
            let edge = ((radius - d) / 1.6).clamp(0.0, 1.0);
            let t = ((dx + dy) / (2.0 * radius)).clamp(-1.0, 1.0);
            let brightness = 0.98 - 0.16 * (t * 0.5 + 0.5);
            let a = (edge * 255.0) as u8;
            let v = (brightness * edge * 255.0) as u8;
            let i = (y * S + x) * 4;
            pixels[i] = v;
            pixels[i + 1] = v;
            pixels[i + 2] = v;
            pixels[i + 3] = a;
        }
    }

    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        colorContext: ManuallyDrop::new(None),
    };
    unsafe {
        ctx.CreateBitmap(
            D2D_SIZE_U {
                width: S as u32,
                height: S as u32,
            },
            Some(pixels.as_ptr() as *const _),
            (S * 4) as u32,
            &props,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::{Pile, TrackedWindow};
    use windows::Win32::Foundation::{HWND, RECT};

    fn tracker_with_window(hwnd: isize) -> WindowTracker {
        let mut tracker = WindowTracker::new(30.0);
        tracker.windows.push(TrackedWindow {
            hwnd: HWND(hwnd as *mut std::ffi::c_void),
            rect: RECT {
                left: 100,
                top: 200,
                right: 400,
                bottom: 500,
            },
            z: 0,
            collect: true,
            pile: Some(Pile::new(100.0, 200.0, 300.0, 30.0)),
        });
        tracker
    }

    fn falling_gift() -> Gift {
        Gift {
            x: 150.0,
            y: 100.0,
            vx: 0.0,
            vy: 0.0,
            rest: false,
            red: true,
            host: Host::Ground,
            host_x: 0.0,
            rest_age: 0.0,
        }
    }

    #[test]
    fn gift_falls_after_host_window_disappears() {
        let mut tracker = tracker_with_window(1);
        let mut gifts = vec![falling_gift()];
        for _ in 0..60 {
            step_gifts(&mut gifts, &tracker, 1200.0, 1.0 / 60.0);
        }
        assert!(gifts[0].rest, "gift should come to rest on the window");
        assert!((gifts[0].y - 196.0).abs() < 0.01);

        tracker.windows.clear();
        let y_before = gifts[0].y;
        step_gifts(&mut gifts, &tracker, 1200.0, 1.0 / 60.0);
        assert!(!gifts[0].rest, "gift should resume falling when its window is gone");
        assert!(gifts[0].y > y_before, "gift should move downward after falling");
    }

    #[test]
    fn resting_gift_follows_moving_host_window() {
        let mut tracker = tracker_with_window(1);
        let mut gifts = vec![falling_gift()];
        for _ in 0..60 {
            step_gifts(&mut gifts, &tracker, 1200.0, 1.0 / 60.0);
        }
        assert!(gifts[0].rest);

        // Window moves right by 50px and down by 30px.
        tracker.windows[0].rect = RECT {
            left: 150,
            top: 230,
            right: 450,
            bottom: 530,
        };
        tracker.windows[0].pile = Some(Pile::new(150.0, 230.0, 300.0, 30.0));
        step_gifts(&mut gifts, &tracker, 1200.0, 1.0 / 60.0);
        assert!((gifts[0].x - 200.0).abs() < 0.01, "gift should move with window");
        assert!((gifts[0].y - 226.0).abs() < 0.01, "gift should stay on top of window");
    }

    #[test]
    fn resting_gift_expires_after_lifetime() {
        let tracker = tracker_with_window(1);
        let mut gifts = vec![falling_gift()];
        for _ in 0..60 {
            step_gifts(&mut gifts, &tracker, 1200.0, 1.0 / 60.0);
        }
        assert!(gifts[0].rest);

        // Still present 40 seconds after landing.
        for _ in 0..(40 * 60) {
            step_gifts(&mut gifts, &tracker, 1200.0, 1.0 / 60.0);
        }
        assert_eq!(gifts.len(), 1, "gift should still exist before its lifetime");

        // Gone a few seconds past the lifetime.
        for _ in 0..(10 * 60) {
            step_gifts(&mut gifts, &tracker, 1200.0, 1.0 / 60.0);
        }
        assert!(gifts.is_empty(), "gift should fade out after its lifetime");
    }
}
