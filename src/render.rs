//! Direct3D 11 + Direct2D + DirectComposition rendering for one monitor.

use std::collections::HashMap;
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
    D2D1_PRIMITIVE_BLEND_ADD, D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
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
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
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
use crate::config::Config;
use crate::snow::SnowField;
use crate::windows::{Clump, Host, Pile, TrackedWindow, WindowTracker, COL_W};
use windows_numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

/// 4x4 sprite sheet of ice-crystal snowflakes (128 px cells, straight alpha).
const SNOWFLAKE_SHEET_PNG: &[u8] = include_bytes!("../assets/snowflakes.png");
const FLAKE_SHEET_CELL: f32 = 128.0;
/// Santa in his sleigh with two reindeer, flying right.
const SANTA_PNG: &[u8] = include_bytes!("../assets/santa.png");
/// 4x4 sprite sheet: rows are puppy, penguin, reindeer, gingerbread; columns
/// are walk-cycle frames.
const BUDDIES_PNG: &[u8] = include_bytes!("../assets/buddies.png");
const BUDDY_SHEET_CELL: f32 = 192.0;
/// Yellow snowplow facing right with its front blade.
const PLOW_PNG: &[u8] = include_bytes!("../assets/plow.png");

/// Device-level resources shared by all monitors.
pub struct Gfx {
    d3d: ID3D11Device,
    dxgi_device: IDXGIDevice,
    dxgi_factory: IDXGIFactory2,
}

impl Gfx {
    pub fn new() -> Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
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
    pub x: f32,
    pub y: f32,
    pub host: Host,
    pub host_x: f32,
    pub x_frac: f32,
    pub phase: f32,
    pub base_scale: f32,
    pub scale: f32,
    pub target_scale: f32,
    pub impulse: f32,
    pub gifts_hung: u8,
    pub shower_timer: f32,
    pub dragging: bool,
    pub drag_off: (f32, f32),
    pub drag_start: (f32, f32),
    pub falling: bool,
    pub vx: f32,
    pub vy: f32,
    pub rot: f32,
    pub rot_vel: f32,
    pub tap_combo: u8,
    pub last_tap: f32,
}

/// Cached Direct2D geometry for one snow pile. Rebuilt only when the pile's
/// height map or bounds change (`Pile::rev`).
struct PileGeometry {
    rev: u64,
    body: ID2D1PathGeometry,
    rim: Option<ID2D1PathGeometry>,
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
    use_chute: bool,
    vx: f32,
    vy: f32,
    drag_off: (f32, f32),
    drag_prev: (f32, f32),
    drag_start: (f32, f32),
    drag_last: std::time::Instant,
    drag_vel: (f32, f32),
    mode: u8,
    timer: f32,
    action_fired: bool,
    jelly: f32,
    wall_side: i8,
    wall_timer: f32,
    wall_dir: f32,
    wall_cooldown: f32,
    ladder_progress: f32,
    ladder_start: (f32, f32),
    ladder_end: (f32, f32),
    ladder_target_host: crate::windows::Host,
    ladder_target_x: f32,
    ladder_cooldown: f32,
    snowman_cooldown: f32,
    tree_cooldown: f32,
    peer_cooldown: f32,
    cannon_cooldown: f32,
    cannon_timer: f32,
    cannon_charge: f32,
    cannon_target: (f32, f32),
    last_throw_t: f32,
    last_shot_t: f32,
    tap_count: u8,
    last_tap_t: f32,
    reaction: u8,
    ground_side: f32,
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
            use_chute: true,
            vx: 0.0,
            vy: 0.0,
            drag_off: (0.0, 0.0),
            drag_prev: (0.0, 0.0),
            drag_start: (0.0, 0.0),
            drag_last: std::time::Instant::now(),
            drag_vel: (0.0, 0.0),
            mode: 0,
            timer: 1.0 + kind as f32 * 0.4,
            action_fired: false,
            jelly: 0.0,
            wall_side: 0,
            wall_timer: 0.0,
            wall_dir: 1.0,
            wall_cooldown: 6.0,
            ladder_progress: -1.0,
            ladder_start: (0.0, 0.0),
            ladder_end: (0.0, 0.0),
            ladder_target_host: crate::windows::Host::Ground,
            ladder_target_x: 0.0,
            ladder_cooldown: 2.0,
            snowman_cooldown: 5.0,
            tree_cooldown: 2.0 + kind as f32,
            peer_cooldown: 5.0 + kind as f32,
            cannon_cooldown: 11.0 + kind as f32 * 2.0,
            cannon_timer: 0.0,
            cannon_charge: 0.0,
            cannon_target: (0.0, 0.0),
            last_throw_t: -10.0,
            last_shot_t: -10.0,
            tap_count: 0,
            last_tap_t: -10.0,
            reaction: 0,
            ground_side: if x < 300.0 { -1.0 } else { 1.0 },
        }
    }
}

#[derive(Clone, Copy)]
struct Plow {
    host: crate::windows::Host,
    x: f32,
    y: f32,
    dir: f32,
    speed: f32,
    wave_mass: f32,
    style: u8,
    scale: f32,
    prev_front: f32,
    end_x: f32,
    falling: bool,
    vy: f32,
    rot: f32,
    rot_vel: f32,
    age: f32,
}

struct Sparkle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    age: f32,
    life: f32,
}

/// Warm-gold flash left where a crystal snowflake lands.
struct Glint {
    x: f32,
    y: f32,
    age: f32,
}

const GLINT_LIFE: f32 = 0.68;
const MAX_GLINTS: usize = 24;

/// Flakes shrink and soften as they descend: full size in the top quarter of
/// the screen, fading down to 45% at the bottom.
fn vertical_fade(y: f32, height: f32) -> f32 {
    let h_norm = (1.0 - y / height.max(1.0)).clamp(0.0, 1.0);
    let fade_t = (h_norm / 0.75).min(1.0);
    0.45 + 0.55 * fade_t
}

fn slider_value_from_x(x: f32, left: f32, right: f32, min: f32, max: f32) -> f32 {
    if right <= left {
        return min;
    }
    let t = ((x - left) / (right - left)).clamp(0.0, 1.0);
    min + (max - min) * t
}

fn cycle_buddy_count(c: u8) -> u8 {
    (c + 1) % 4
}

/// Scale and opacity of a landing glint over its 0.68s life.
fn glint_scale_alpha(age: f32) -> (f32, f32) {
    if age < 0.18 {
        let p = (age / 0.18).clamp(0.0, 1.0);
        (0.35 + 0.80 * p, 0.90 - 0.15 * p)
    } else {
        let p = ((age - 0.18) / 0.50).clamp(0.0, 1.0);
        (1.15 - 0.55 * p, 0.75 * (1.0 - p))
    }
}

fn spawn_glint_into(list: &mut Vec<Glint>, x: f32, y: f32) {
    if list.len() < MAX_GLINTS {
        list.push(Glint { x, y, age: 0.0 });
    }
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
    dir: f32,
    drop_chance: f32,
}

/// Seconds a resting gift stays before it fades out; the last
/// `GIFT_FADE_SECS` of that are spent fading.
const GIFT_REST_LIFETIME: f32 = 45.0;
const GIFT_FADE_SECS: f32 = 3.0;
const MAX_GIFTS: usize = 24;

struct Gift {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    rest: bool,
    red: bool,
    style: u8,
    rot: f32,
    rot_vel: f32,
    bounced: bool,
    host: Host,
    host_x: f32,
    rest_age: f32,
}

struct MiniPrize {
    x: f32,
    y: f32,
    kind: u8,
    age: f32,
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
                g.rot *= (1.0 - dt * 3.0).max(0.0);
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
        g.rot += g.rot_vel * dt;
        // Probe from the previous position so a fast fall can't tunnel
        // through a window top in a single frame.
        if let Some((idx, top)) = tracker.surface_at(g.x, prev_y) {
            if g.y + 4.0 >= top {
                if !g.bounced && g.vy > 450.0 {
                    g.bounced = true;
                    g.y = top - 4.0;
                    g.vy = -g.vy * 0.32;
                    g.vx *= 0.55;
                    g.rot_vel *= 0.6;
                } else {
                    g.y = top - 4.0;
                    g.rest = true;
                    g.rest_age = 0.0;
                    g.host = tracker.host_for_index(idx);
                    g.host_x = tracker.pile(g.host).map(|p| p.min_x).unwrap_or(0.0);
                    g.vx = 0.0;
                    g.vy = 0.0;
                    g.rot_vel = 0.0;
                }
            }
        }
    }
    gifts.retain(|g| g.y < height + 40.0 && g.rest_age < GIFT_REST_LIFETIME);
    while gifts.len() > MAX_GIFTS {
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
    flake_sheet: ID2D1Bitmap1,
    soft_flake_sprite: ID2D1Bitmap1,
    glint_sprite: ID2D1Bitmap1,
    santa_sprite: ID2D1Bitmap1,
    buddy_sheet: ID2D1Bitmap1,
    plow_sprites: Vec<ID2D1Bitmap1>,
    text_format: IDWriteTextFormat,
    panel_title_format: IDWriteTextFormat,
    panel_text_format: IDWriteTextFormat,
    panel_small_format: IDWriteTextFormat,
    panel_bg_brush: ID2D1SolidColorBrush,
    panel_card_brush: ID2D1SolidColorBrush,
    panel_border_brush: ID2D1SolidColorBrush,
    panel_text_brush: ID2D1SolidColorBrush,
    panel_dim_brush: ID2D1SolidColorBrush,
    panel_accent_brush: ID2D1SolidColorBrush,
    panel_open: bool,
    panel_drag: Option<u16>,
    panel_controls: Vec<(u16, f32, f32, f32, f32)>,
    panel_changed: bool,
    panel_stats: (u32, u32, u32),
    text_brush: ID2D1SolidColorBrush,
    shadow_brush: ID2D1SolidColorBrush,
    snow_brush: ID2D1SolidColorBrush,
    pile_body_brush: ID2D1SolidColorBrush,
    pile_shade_brush: ID2D1SolidColorBrush,
    pile_rim_brush: ID2D1SolidColorBrush,
    pile_scale: f32,
    pile_cache: HashMap<u64, PileGeometry>,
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
    prizes: Vec<MiniPrize>,
    sparkles: Vec<Sparkle>,
    glints: Vec<Glint>,
    plows: Vec<Plow>,
    plow_timer: f32,
    cleaning: bool,
    last_sweep_t: f32,
    buddies: Vec<Buddy>,
    festive_rng: crate::snow::Rng,
    time: f32,
    pub tracker: WindowTracker,
    balls: Balls,
    clumps: Vec<Clump>,
    config: Config,
    garland_preset: u8,
    pub flakes_landed: u32,
    pub snowmen_built: u32,
    pub plow_trips: u32,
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
        let mut cfg = Config::default();
        cfg.snow_count = flake_count;
        Self::new_with_config(gfx, hwnd, rect, seed, &cfg)
    }

    pub fn new_with_config(
        gfx: &Gfx,
        hwnd: HWND,
        rect: RECT,
        seed: u64,
        cfg: &Config,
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

            // --- Remaining D2D resources (after the target is bound) ---
            let flake_sheet = load_png_bitmap(&ctx, SNOWFLAKE_SHEET_PNG)?;
            let soft_flake_sprite = make_soft_flake_sprite(&ctx)?;
            let glint_sprite = make_glint_sprite(&ctx)?;
            let santa_sprite = load_png_bitmap(&ctx, SANTA_PNG)?;
            let buddy_sheet = load_png_bitmap(&ctx, BUDDIES_PNG)?;
            let plow_sprites = make_plow_sprites(&ctx, PLOW_PNG)?;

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
            let mk_fmt = |size: f32| -> Result<IDWriteTextFormat> {
                let f = dwrite.CreateTextFormat(
                    w!("Microsoft YaHei UI"),
                    None::<&IDWriteFontCollection>,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-cn"),
                )?;
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                Ok(f)
            };
            let panel_scale = (height as f32 / 1080.0).clamp(0.8, 2.0);
            let panel_title_format = mk_fmt(19.0 * panel_scale)?;
            let panel_text_format = mk_fmt(13.5 * panel_scale)?;
            let panel_small_format = mk_fmt(11.5 * panel_scale)?;
            let panel_bg_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F { r: 0.08, g: 0.10, b: 0.18, a: 0.93 },
                None,
            )?;
            let panel_card_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F { r: 0.13, g: 0.17, b: 0.33, a: 0.88 },
                None,
            )?;
            let panel_border_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F { r: 0.72, g: 0.82, b: 1.0, a: 0.22 },
                None,
            )?;
            let panel_text_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F { r: 0.97, g: 0.98, b: 1.0, a: 0.96 },
                None,
            )?;
            let panel_dim_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F { r: 0.80, g: 0.86, b: 0.98, a: 0.78 },
                None,
            )?;
            let panel_accent_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F { r: 1.0, g: 0.80, b: 0.38, a: 0.95 },
                None,
            )?;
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
            let pile_body_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.985,
                    b: 0.955,
                    a: 0.97,
                },
                None,
            )?;
            let pile_shade_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 0.52,
                    g: 0.62,
                    b: 0.86,
                    a: 0.9,
                },
                None,
            )?;
            let pile_rim_brush = ctx.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.86,
                    b: 0.52,
                    a: 0.72,
                },
                None,
            )?;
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

            let tree_scale = (height as f32 / 1080.0).clamp(1.0, 2.0) * 0.9;
            let mk_tree = |x_frac: f32, phase: f32| Tree {
                x: x_frac * width as f32,
                y: height as f32,
                host: Host::Ground,
                host_x: 0.0,
                x_frac,
                phase,
                base_scale: tree_scale,
                scale: tree_scale,
                target_scale: tree_scale,
                impulse: 0.0,
                gifts_hung: 0,
                shower_timer: 0.0,
                dragging: false,
                drag_off: (0.0, 0.0),
                drag_start: (0.0, 0.0),
                falling: false,
                vx: 0.0,
                vy: 0.0,
                rot: 0.0,
                rot_vel: 0.0,
                tap_combo: 0,
                last_tap: -10.0,
            };
            let trees = if width >= 900 {
                vec![mk_tree(0.16, 0.0), mk_tree(0.84, 1.7)]
            } else {
                vec![mk_tree(0.8, 0.7)]
            };

            let snow = SnowField::new(
                width as f32,
                height as f32,
                if cfg.save_battery {
                    cfg.snow_count.min(140)
                } else {
                    cfg.snow_count
                },
                seed,
            );

            let mut surface = Self {
                hwnd,
                rect,
                width: width as f32,
                height: height as f32,
                visible: true,
                snow,
                swapchain,
                ctx,
                _target: target,
                flake_sheet,
                soft_flake_sprite,
                glint_sprite,
                santa_sprite,
                buddy_sheet,
                plow_sprites,
                text_format,
                panel_title_format,
                panel_text_format,
                panel_small_format,
                panel_bg_brush,
                panel_card_brush,
                panel_border_brush,
                panel_text_brush,
                panel_dim_brush,
                panel_accent_brush,
                panel_open: false,
                panel_drag: None,
                panel_controls: Vec::new(),
                panel_changed: false,
                panel_stats: (0, 0, 0),
                text_brush,
                shadow_brush,
                snow_brush,
                pile_body_brush,
                pile_shade_brush,
                pile_rim_brush,
                pile_scale,
                pile_cache: HashMap::new(),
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
                prizes: Vec::new(),
                sparkles: Vec::new(),
                glints: Vec::new(),
                plows: Vec::new(),
                plow_timer: 1.0,
                cleaning: false,
                last_sweep_t: 0.0,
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
                config: Config::default(),
                garland_preset: u8::MAX,
                flakes_landed: 0,
                snowmen_built: 0,
                plow_trips: 0,
                _dcomp: dcomp,
                _dcomp_target: dcomp_target,
                _visual: visual,
                _d2d_factory: d2d_factory,
            };
            surface.config.snow_count = usize::MAX;
            surface.apply_config(cfg);
            Ok(surface)
        }
    }

    fn apply_garland_palette(&self, preset: u8) {
        const PALETTES: [[(f32, f32, f32); 4]; 4] = [
            [
                (1.0, 0.24, 0.22),
                (1.0, 0.78, 0.28),
                (0.24, 0.84, 0.40),
                (1.0, 0.90, 0.68),
            ],
            [
                (1.0, 0.86, 0.56),
                (1.0, 0.72, 0.30),
                (1.0, 0.93, 0.78),
                (1.0, 0.80, 0.42),
            ],
            [
                (0.62, 0.88, 1.0),
                (0.34, 0.70, 1.0),
                (0.94, 0.98, 1.0),
                (0.80, 0.94, 1.0),
            ],
            [
                (1.0, 0.30, 0.52),
                (0.32, 0.92, 0.72),
                (1.0, 0.70, 0.85),
                (0.98, 0.96, 1.0),
            ],
        ];
        let pal = PALETTES[preset as usize % 4];
        unsafe {
            for (i, (r, g, b)) in pal.into_iter().enumerate() {
                let _ = self.bulb_brushes[i].SetColor(&D2D1_COLOR_F { r, g, b, a: 1.0 });
                let _ = self.glow_brushes[i].SetColor(&D2D1_COLOR_F {
                    r,
                    g,
                    b,
                    a: 0.22,
                });
            }
        }
    }

    pub fn apply_config(&mut self, cfg: &Config) {
        let old = self.config.clone();
        let initial = old.snow_count == usize::MAX;
        self.config = cfg.clone();
        if initial
            || old.snow_count != cfg.snow_count
            || old.save_battery != cfg.save_battery
            || old.snow_count == 0
        {
            let target = if cfg.save_battery {
                cfg.snow_count.min(140)
            } else {
                cfg.snow_count
            };
            self.snow.set_count(target);
        }
        if old.snow_size_scale != cfg.snow_size_scale {
            self.snow.set_size_scale(cfg.snow_size_scale);
        }
        if old.wind_bias != cfg.wind_bias {
            self.snow.set_wind_bias(cfg.wind_bias);
        }
        if initial || old.drift_depth != cfg.drift_depth {
            let win = (cfg.drift_depth * 0.68).max(8.0) * self.pile_scale;
            let ground = cfg.drift_depth.max(10.0) * self.pile_scale;
            self.tracker.set_max_heights(win, ground);
        }
        if old.snow_on_windows != cfg.snow_on_windows {
            self.tracker.set_snow_on_windows(cfg.snow_on_windows);
        }
        if old.garland_preset != cfg.garland_preset || self.garland_preset != cfg.garland_preset {
            self.apply_garland_palette(cfg.garland_preset);
            self.garland_preset = cfg.garland_preset;
        }
        if !cfg.snowballs_enabled && old.snowballs_enabled {
            self.balls.cancel_drag();
        }
        if initial
            || old.buddies_enabled != cfg.buddies_enabled
            || old.buddy_counts != cfg.buddy_counts
        {
            self.sync_buddies(cfg);
        }
    }

    fn sync_buddies(&mut self, cfg: &Config) {
        let desired = if cfg.buddies_enabled {
            cfg.buddy_counts
        } else {
            [0; 4]
        };
        let mut counts = [0u8; 4];
        for i in (0..self.buddies.len()).rev() {
            let k = (self.buddies[i].kind & 3) as usize;
            if counts[k] < desired[k] {
                counts[k] += 1;
            } else {
                self.buddies.remove(i);
            }
        }
        let width = self.width;
        let height = self.height;
        for kind in 0..4usize {
            while counts[kind] < desired[kind] {
                let n = counts[kind] as f32;
                let x = width
                    * (0.16 + kind as f32 * 0.20 + n * 0.07).clamp(0.08, 0.92);
                let dir = if (kind + counts[kind] as usize) % 2 == 0 {
                    1.0
                } else {
                    -1.0
                };
                let mut b = Buddy::new(kind as u8, x, height, dir);
                b.speed = 36.0 + kind as f32 * 5.0;
                self.buddies.push(b);
                counts[kind] += 1;
            }
        }
    }

    pub fn take_events(&mut self) -> (u32, u32, u32) {
        let out = (self.flakes_landed, self.snowmen_built, self.plow_trips);
        self.flakes_landed = 0;
        self.snowmen_built = 0;
        self.plow_trips = 0;
        out
    }

    pub fn shake_all_snow(&mut self) {
        let clumps = self.tracker.shake_all(&mut self.festive_rng);
        self.clumps.extend(clumps);
    }

    pub fn spawn_snowman_now(&mut self) {
        let sc = (self.height / 1080.0).clamp(0.8, 2.0);
        let lo = 80.0_f32.min(self.width * 0.5);
        let hi = (self.width - 80.0).max(lo + 10.0);
        let mut x = self.width * 0.5;
        for _ in 0..16 {
            let cand = self.festive_rng.range(lo, hi);
            let ball_near = self
                .balls
                .list
                .iter()
                .any(|b| !b.falling && (b.x - cand).abs() < 70.0);
            let tree_near = self.trees.iter().any(|t| {
                !t.falling && (t.x - cand).abs() < 70.0 * t.scale
            });
            if !ball_near && !tree_near {
                x = cand;
                break;
            }
        }
        self.balls
            .spawn_snowman(&self.tracker, Host::Ground, x, [19.0 * sc, 14.0 * sc, 10.0 * sc]);
    }

    pub fn spawn_extra_tree(&mut self) {
        let sc = (self.height / 1080.0).clamp(1.0, 2.0) * 0.9;
        let x_frac = self.festive_rng.range(0.28, 0.72);
        let phase = self.festive_rng.range(0.0, 2.5);
        let x = x_frac * self.width;
        let y = self.height - self.tracker.ground().height_at(x) + 1.0;
        self.trees.push(Tree {
            x,
            y,
            host: Host::Ground,
            host_x: 0.0,
            x_frac,
            phase,
            base_scale: sc * 0.8,
            scale: sc * 0.8,
            target_scale: sc * 0.8,
            impulse: 0.0,
            gifts_hung: 0,
            shower_timer: 0.0,
            dragging: false,
            drag_off: (0.0, 0.0),
            drag_start: (0.0, 0.0),
            falling: false,
            vx: 0.0,
            vy: 0.0,
            rot: 0.0,
            rot_vel: 0.0,
            tap_combo: 0,
            last_tap: -10.0,
        });
    }

    pub fn toggle_panel(&mut self) -> bool {
        self.panel_open = !self.panel_open;
        if !self.panel_open {
            self.panel_drag = None;
        }
        self.panel_open
    }

    pub fn panel_is_open(&self) -> bool {
        self.panel_open
    }

    pub fn set_panel_stats(&mut self, flakes: u32, snowmen: u32, plows: u32) {
        self.panel_stats = (flakes, snowmen, plows);
    }

    pub fn take_panel_config(&mut self) -> Option<Config> {
        if self.panel_changed {
            self.panel_changed = false;
            Some(self.config.clone())
        } else {
            None
        }
    }

    pub fn panel_rect_local(&self) -> (f32, f32, f32, f32) {
        let ps = self.pile_scale;
        let w = 560.0 * ps;
        let h = 610.0 * ps;
        let x = (self.width - w - 14.0 * ps).max(8.0);
        let y = 14.0 * ps;
        (x, y, w, h)
    }

    pub fn panel_rect_screen(&self) -> (i32, i32, i32, i32) {
        let (x, y, w, h) = self.panel_rect_local();
        (
            self.rect.left + x as i32,
            self.rect.top + y as i32,
            self.rect.left + (x + w) as i32,
            self.rect.top + (y + h) as i32,
        )
    }

    pub fn panel_mouse(&mut self, kind: u8, x: f32, y: f32) {
        if !self.panel_open {
            return;
        }
        match kind {
            3 => {
                self.panel_open = false;
                self.panel_drag = None;
            }
            1 => {
                let hit = self
                    .panel_controls
                    .iter()
                    .find(|(_, x0, y0, x1, y1)| x >= *x0 && x <= *x1 && y >= *y0 && y <= *y1)
                    .map(|(id, ..)| *id);
                if let Some(id) = hit {
                    if matches!(id, 100 | 101 | 102 | 103 | 110 | 120 | 121) {
                        self.panel_drag = Some(id);
                        self.adjust_panel_control(id, x);
                    } else {
                        self.adjust_panel_control(id, x);
                    }
                }
            }
            0 => {
                if let Some(id) = self.panel_drag {
                    self.adjust_panel_control(id, x);
                }
            }
            _ => {
                self.panel_drag = None;
            }
        }
    }

    fn adjust_panel_control(&mut self, id: u16, x: f32) {
        if id == 170 {
            self.panel_open = false;
            self.panel_drag = None;
            return;
        }
        let rect = self
            .panel_controls
            .iter()
            .find(|(cid, ..)| *cid == id)
            .map(|(_, x0, _, x1, _)| (*x0, *x1))
            .unwrap_or((0.0, 100.0));
        let left = rect.0 + (rect.1 - rect.0) * 0.42;
        let right = rect.1;
        let mut cfg = self.config.clone();
        match id {
            100 => cfg.snow_count = slider_value_from_x(x, left, right, 20.0, 2000.0).round() as usize,
            101 => cfg.snow_size_scale = slider_value_from_x(x, left, right, 0.55, 1.65),
            102 => cfg.wind_bias = slider_value_from_x(x, left, right, -1.0, 1.0),
            103 => cfg.drift_depth = slider_value_from_x(x, left, right, 10.0, 48.0),
            110 => cfg.garland_twinkle = slider_value_from_x(x, left, right, 0.0, 1.0),
            120 => cfg.plow_speed = slider_value_from_x(x, left, right, 0.5, 2.2),
            121 => cfg.reindeer_interval = slider_value_from_x(x, left, right, 30.0, 600.0),
            130 => cfg.garlands_enabled = !cfg.garlands_enabled,
            131 => cfg.trees_enabled = !cfg.trees_enabled,
            132 => cfg.santa_enabled = !cfg.santa_enabled,
            133 => cfg.snow_on_windows = !cfg.snow_on_windows,
            134 => cfg.auto_clear = !cfg.auto_clear,
            135 => cfg.snowballs_enabled = !cfg.snowballs_enabled,
            136 => cfg.buddies_enabled = !cfg.buddies_enabled,
            137 => cfg.show_over_fullscreen = !cfg.show_over_fullscreen,
            138 => cfg.save_battery = !cfg.save_battery,
            140..=143 => cfg.garland_preset = (id - 140) as u8,
            144..=147 => cfg.plow_style = (id - 144) as u8,
            150..=153 => {
                let k = (id - 150) as usize;
                cfg.buddy_counts[k] = cycle_buddy_count(cfg.buddy_counts[k]);
            }
            160 => {
                self.trigger_cleanup();
                return;
            }
            161 => {
                self.shake_all_snow();
                return;
            }
            162 => {
                self.spawn_snowman_now();
                return;
            }
            163 => {
                cfg.trees_enabled = true;
                cfg.clamp();
                self.apply_config(&cfg);
                self.panel_changed = true;
                self.spawn_extra_tree();
                return;
            }
            _ => return,
        }
        cfg.clamp();
        self.apply_config(&cfg);
        self.panel_changed = true;
    }

    fn panel_fill(&self, x0: f32, y0: f32, x1: f32, y1: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            let r = D2D_RECT_F {
                left: x0,
                top: y0,
                right: x1,
                bottom: y1,
            };
            let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &r, brush);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn panel_text(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fmt: &IDWriteTextFormat,
        brush: &ID2D1SolidColorBrush,
    ) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let r = D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            };
            ID2D1RenderTarget::DrawText(
                &self.ctx,
                &wide,
                fmt,
                &r,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn draw_panel(&self) -> Vec<(u16, f32, f32, f32, f32)> {
        let ps = self.pile_scale;
        let (px, py, pw, ph) = self.panel_rect_local();
        let pad = 16.0 * ps;
        let row_h = 30.0 * ps;
        let gap = 12.0 * ps;
        let col_w = (pw - 2.0 * pad - gap) * 0.5;
        let lx = px + pad;
        let rx = lx + col_w + gap;
        let mut controls: Vec<(u16, f32, f32, f32, f32)> = Vec::new();

        // Panel card and border.
        self.panel_fill(px, py, px + pw, py + ph, &self.panel_bg_brush);
        let bw = 1.5;
        self.panel_fill(px, py, px + pw, py + bw, &self.panel_border_brush);
        self.panel_fill(px, py + ph - bw, px + pw, py + ph, &self.panel_border_brush);
        self.panel_fill(px, py, px + bw, py + ph, &self.panel_border_brush);
        self.panel_fill(px + pw - bw, py, px + pw, py + ph, &self.panel_border_brush);

        // Header.
        self.panel_text(
            "SnowTale 设置",
            lx,
            py + 12.0 * ps,
            col_w,
            38.0 * ps,
            &self.panel_title_format,
            &self.panel_text_brush,
        );
        let stats = format!(
            "今日落雪 {} · 雪人 {} · 铲雪 {}",
            self.panel_stats.0, self.panel_stats.1, self.panel_stats.2
        );
        self.panel_text(
            &stats,
            rx,
            py + 16.0 * ps,
            col_w - 28.0 * ps,
            30.0 * ps,
            &self.panel_small_format,
            &self.panel_dim_brush,
        );
        let close_rect = (
            px + pw - 34.0 * ps,
            py + 12.0 * ps,
            px + pw - 10.0 * ps,
            py + 34.0 * ps,
        );
        self.panel_fill(
            close_rect.0,
            close_rect.1,
            close_rect.2,
            close_rect.3,
            &self.panel_card_brush,
        );
        self.panel_text(
            "✕",
            close_rect.0,
            close_rect.1,
            close_rect.2 - close_rect.0,
            close_rect.3 - close_rect.1,
            &self.panel_text_format,
            &self.panel_text_brush,
        );
        controls.push((170, close_rect.0, close_rect.1, close_rect.2, close_rect.3));

        let cfg = &self.config;
        let mut cy = py + 52.0 * ps;
        let mut cyr = cy;

        // --- Left column ---
        self.panel_text(
            "天气与积雪",
            lx,
            cy,
            col_w,
            22.0 * ps,
            &self.panel_small_format,
            &self.panel_accent_brush,
        );
        cy += 24.0 * ps;

        // Sliders: id, label, value text.
        let sliders_left: [(u16, &str, String); 4] = [
            (100, "雪花数量", format!("{}", cfg.snow_count)),
            (101, "雪花大小", format!("{:.2}x", cfg.snow_size_scale)),
            (102, "风向 / 风力", format!("{:+.2}", cfg.wind_bias)),
            (103, "积雪厚度", format!("{:.0}", cfg.drift_depth)),
        ];
        for (id, label, val) in sliders_left {
            self.draw_panel_slider(&mut controls, id, label, &val, lx, cy, col_w, row_h, ps);
            cy += row_h;
        }

        self.panel_text(
            "圣诞彩灯",
            lx,
            cy,
            col_w,
            22.0 * ps,
            &self.panel_small_format,
            &self.panel_accent_brush,
        );
        cy += 24.0 * ps;
        self.draw_panel_toggle(
            &mut controls,
            130,
            "开启彩灯",
            cfg.garlands_enabled,
            lx,
            cy,
            col_w,
            row_h,
            ps,
        );
        cy += row_h;
        self.draw_panel_pills(
            &mut controls,
            140,
            "配色",
            &["经典", "暖光", "冰晶", "糖果"],
            cfg.garland_preset,
            lx,
            cy,
            col_w,
            row_h,
            ps,
        );
        cy += row_h;
        self.draw_panel_slider(
            &mut controls,
            110,
            "闪烁速度",
            &format!("{:.2}", cfg.garland_twinkle),
            lx,
            cy,
            col_w,
            row_h,
            ps,
        );
        let _ = cy;

        // --- Right column ---
        self.panel_text(
            "玩法与装饰",
            rx,
            cyr,
            col_w,
            22.0 * ps,
            &self.panel_small_format,
            &self.panel_accent_brush,
        );
        cyr += 24.0 * ps;
        for (id, label, on) in [
            (133u16, "窗口顶部积雪", cfg.snow_on_windows),
            (134, "自动铲雪车", cfg.auto_clear),
            (135, "雪球与雪人", cfg.snowballs_enabled),
            (136, "桌面伙伴", cfg.buddies_enabled),
        ] {
            self.draw_panel_toggle(&mut controls, id, label, on, rx, cyr, col_w, row_h, ps);
            cyr += row_h;
        }
        self.draw_panel_pills(
            &mut controls,
            144,
            "铲雪车",
            &["经典黄", "圣诞红", "姜饼糖", "冰晶雪"],
            cfg.plow_style,
            rx,
            cyr,
            col_w,
            row_h,
            ps,
        );
        cyr += row_h;
        self.draw_panel_slider(
            &mut controls,
            120,
            "铲雪速度",
            &format!("{:.2}x", cfg.plow_speed),
            rx,
            cyr,
            col_w,
            row_h,
            ps,
        );
        cyr += row_h;
        self.draw_panel_chips(
            &mut controls,
            150,
            "伙伴数量",
            &["小狗", "企鹅", "小麋鹿", "姜饼人"],
            &cfg.buddy_counts,
            rx,
            cyr,
            col_w,
            row_h,
            ps,
        );
        cyr += row_h + 4.0 * ps;
        self.panel_text(
            "场景",
            rx,
            cyr,
            col_w,
            22.0 * ps,
            &self.panel_small_format,
            &self.panel_accent_brush,
        );
        cyr += 24.0 * ps;
        for (id, label, on) in [
            (131u16, "圣诞树", cfg.trees_enabled),
            (132, "圣诞老人", cfg.santa_enabled),
            (137, "全屏应用上方显示", cfg.show_over_fullscreen),
            (138, "省电模式 (30fps)", cfg.save_battery),
        ] {
            self.draw_panel_toggle(&mut controls, id, label, on, rx, cyr, col_w, row_h, ps);
            cyr += row_h;
        }
        self.draw_panel_slider(
            &mut controls,
            121,
            "圣诞飞行间隔",
            &format!("{:.0}s", cfg.reindeer_interval),
            rx,
            cyr,
            col_w,
            row_h,
            ps,
        );
        let _ = cyr;

        // --- Footer quick actions ---
        let by = py + ph - 72.0 * ps;
        let btns = [
            (160u16, "立即铲雪"),
            (161, "摇落积雪"),
            (162, "堆个雪人"),
            (163, "增加圣诞树"),
        ];
        let bw_btn = (pw - 2.0 * pad - 3.0 * 8.0 * ps) / 4.0;
        for (i, (id, label)) in btns.iter().enumerate() {
            let bx = lx + i as f32 * (bw_btn + 8.0 * ps);
            let rect = (bx, by, bx + bw_btn, by + 30.0 * ps);
            self.panel_fill(rect.0, rect.1, rect.2, rect.3, &self.panel_card_brush);
            self.panel_fill(rect.0, rect.1, rect.2, rect.1 + 1.0, &self.panel_border_brush);
            self.panel_text(
                label,
                rect.0,
                rect.1,
                rect.2 - rect.0,
                rect.3 - rect.1,
                &self.panel_text_format,
                &self.panel_accent_brush,
            );
            controls.push((*id, rect.0, rect.1, rect.2, rect.3));
        }
        self.panel_text(
            "点击面板外或 ✕ 收起 · 设置会自动保存",
            lx,
            py + ph - 30.0 * ps,
            pw - 2.0 * pad,
            20.0 * ps,
            &self.panel_small_format,
            &self.panel_dim_brush,
        );
        controls
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_panel_slider(
        &self,
        controls: &mut Vec<(u16, f32, f32, f32, f32)>,
        id: u16,
        label: &str,
        value: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ps: f32,
    ) {
        self.panel_text(
            label,
            x,
            y,
            w * 0.42,
            h,
            &self.panel_text_format,
            &self.panel_text_brush,
        );
        self.panel_text(
            value,
            x + w * 0.42,
            y,
            w * 0.58,
            h,
            &self.panel_small_format,
            &self.panel_dim_brush,
        );
        let ty = y + h - 8.0 * ps;
        let left = x + w * 0.42;
        let right = x + w - 4.0 * ps;
        self.panel_fill(left, ty, right, ty + 3.0 * ps, &self.panel_card_brush);
        let frac = match id {
            100 => ((self.config.snow_count as f32 - 20.0) / 1980.0).clamp(0.0, 1.0),
            101 => ((self.config.snow_size_scale - 0.55) / 1.10).clamp(0.0, 1.0),
            102 => ((self.config.wind_bias + 1.0) / 2.0).clamp(0.0, 1.0),
            103 => ((self.config.drift_depth - 10.0) / 38.0).clamp(0.0, 1.0),
            110 => self.config.garland_twinkle.clamp(0.0, 1.0),
            120 => ((self.config.plow_speed - 0.5) / 1.7).clamp(0.0, 1.0),
            _ => ((self.config.reindeer_interval - 30.0) / 570.0).clamp(0.0, 1.0),
        };
        let kx = left + (right - left) * frac;
        self.panel_fill(left, ty, kx, ty + 3.0 * ps, &self.panel_accent_brush);
        unsafe {
            let knob = D2D1_ELLIPSE {
                point: Vector2 { x: kx, y: ty + 1.5 * ps },
                radiusX: 5.0 * ps,
                radiusY: 5.0 * ps,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &knob, &self.panel_accent_brush);
        }
        controls.push((id, x, y, x + w, y + h));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_panel_toggle(
        &self,
        controls: &mut Vec<(u16, f32, f32, f32, f32)>,
        id: u16,
        label: &str,
        on: bool,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ps: f32,
    ) {
        self.panel_text(
            label,
            x,
            y,
            w - 44.0 * ps,
            h,
            &self.panel_text_format,
            &self.panel_text_brush,
        );
        let sw = 38.0 * ps;
        let sh = 18.0 * ps;
        let sx = x + w - sw;
        let sy = y + (h - sh) * 0.5;
        let track = if on { &self.panel_accent_brush } else { &self.panel_card_brush };
        self.panel_fill(sx, sy, sx + sw, sy + sh, track);
        let kx = if on { sx + sw - sh * 0.5 } else { sx + sh * 0.5 };
        unsafe {
            let knob = D2D1_ELLIPSE {
                point: Vector2 { x: kx, y: sy + sh * 0.5 },
                radiusX: sh * 0.38,
                radiusY: sh * 0.38,
            };
            let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &knob, &self.panel_text_brush);
        }
        controls.push((id, x, y, x + w, y + h));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_panel_pills(
        &self,
        controls: &mut Vec<(u16, f32, f32, f32, f32)>,
        base_id: u16,
        label: &str,
        options: &[&str],
        selected: u8,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ps: f32,
    ) {
        let label_w = w * 0.30;
        self.panel_text(
            label,
            x,
            y,
            label_w,
            h,
            &self.panel_small_format,
            &self.panel_dim_brush,
        );
        let avail = w - label_w - 4.0 * ps;
        let gap = 4.0 * ps;
        let pill_w = (avail - gap * 3.0) / 4.0;
        let ph = 22.0 * ps;
        let py0 = y + (h - ph) * 0.5;
        for (i, opt) in options.iter().enumerate() {
            let bx = x + label_w + i as f32 * (pill_w + gap);
            let sel = i as u8 == selected;
            let brush = if sel {
                &self.panel_accent_brush
            } else {
                &self.panel_card_brush
            };
            self.panel_fill(bx, py0, bx + pill_w, py0 + ph, brush);
            let txt_brush = if sel {
                &self.panel_bg_brush
            } else {
                &self.panel_dim_brush
            };
            self.panel_text(
                opt,
                bx,
                py0,
                pill_w,
                ph,
                &self.panel_small_format,
                txt_brush,
            );
            controls.push((base_id + i as u16, bx, py0, bx + pill_w, py0 + ph));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_panel_chips(
        &self,
        controls: &mut Vec<(u16, f32, f32, f32, f32)>,
        base_id: u16,
        label: &str,
        options: &[&str],
        counts: &[u8; 4],
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ps: f32,
    ) {
        let label_w = w * 0.22;
        self.panel_text(
            label,
            x,
            y,
            label_w,
            h,
            &self.panel_small_format,
            &self.panel_dim_brush,
        );
        let avail = w - label_w - 3.0 * 4.0 * ps;
        let chip_w = avail / 4.0;
        let ph = 22.0 * ps;
        let py0 = y + (h - ph) * 0.5;
        for (i, opt) in options.iter().enumerate() {
            let bx = x + label_w + i as f32 * (chip_w + 4.0 * ps);
            let on = counts[i] > 0;
            let brush = if on {
                &self.panel_accent_brush
            } else {
                &self.panel_card_brush
            };
            self.panel_fill(bx, py0, bx + chip_w, py0 + ph, brush);
            let txt = format!("{} {}", opt, counts[i]);
            let txt_brush = if on {
                &self.panel_bg_brush
            } else {
                &self.panel_dim_brush
            };
            self.panel_text(
                &txt,
                bx,
                py0,
                chip_w,
                ph,
                &self.panel_small_format,
                txt_brush,
            );
            controls.push((base_id + i as u16, bx, py0, bx + chip_w, py0 + ph));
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
        if !self.config.snowballs_enabled || self.tracker.fullscreen_app {
            return false;
        }
        self.balls.grab(pos)
    }

    pub fn drag_ball(&mut self, pos: (f32, f32)) {
        self.balls.drag_to(pos);
    }

    pub fn release_ball(&mut self, pos: (f32, f32)) -> bool {
        self.balls.release(pos)
    }

    pub fn is_dragging(&self) -> bool {
        self.balls.is_dragging()
            || self.buddies.iter().any(|b| b.dragging)
            || self.trees.iter().any(|t| t.dragging)
    }

    pub fn drag_any(&mut self, pos: (f32, f32)) {
        if self.balls.is_dragging() {
            self.balls.drag_to(pos);
        } else if self.trees.iter().any(|t| t.dragging) {
            self.drag_tree(pos);
        } else {
            self.drag_buddy(pos);
        }
    }

    pub fn release_any(&mut self, pos: (f32, f32)) -> bool {
        if self.balls.is_dragging() {
            self.balls.release(pos)
        } else if self.trees.iter().any(|t| t.dragging) {
            self.release_tree(pos)
        } else {
            self.release_buddy(pos)
        }
    }

    pub fn grab_buddy(&mut self, pos: (f32, f32)) -> bool {
        if !self.config.buddies_enabled || self.tracker.fullscreen_app {
            return false;
        }
        for b in &mut self.buddies {
            if b.falling || b.dragging || b.wall_side != 0 || b.ladder_progress >= 0.0 {
                continue;
            }
            let dx = pos.0 - b.x;
            let dy = pos.1 - (b.y - 24.0);
            if dx * dx + dy * dy <= 22.0 * 22.0 {
                b.dragging = true;
                b.walking = false;
                b.jelly = 0.5;
                b.drag_off = (b.x - pos.0, b.y - pos.1);
                b.drag_prev = pos;
                b.drag_start = pos;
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
            let vx = (pos.0 - b.drag_prev.0) / dt;
            let vy = (pos.1 - b.drag_prev.1) / dt;
            let blend = 1.0 - 0.72f32.powf(dt * 60.0);
            b.drag_vel.0 += (vx - b.drag_vel.0) * blend;
            b.drag_vel.1 += (vy - b.drag_vel.1) * blend;
            b.drag_prev = pos;
            b.drag_last = now;
            b.x = pos.0 + b.drag_off.0;
            b.y = pos.1 + b.drag_off.1;
        }
    }

    fn release_buddy(&mut self, pos: (f32, f32)) -> bool {
        let mut idx = None;
        for (i, b) in self.buddies.iter().enumerate() {
            if b.dragging {
                idx = Some(i);
                break;
            }
        }
        let Some(i) = idx else { return false };
        let (moved, speed, near_edge, side) = {
            let b = &mut self.buddies[i];
            b.dragging = false;
            let moved =
                ((pos.0 - b.drag_start.0).powi(2) + (pos.1 - b.drag_start.1).powi(2)).sqrt();
            let speed = (b.drag_vel.0 * b.drag_vel.0 + b.drag_vel.1 * b.drag_vel.1).sqrt();
            let near_edge = (b.x <= 68.0 || b.x >= self.width - 68.0) && b.y > 60.0;
            let side = if b.x < self.width * 0.5 { -1 } else { 1 };
            (moved, speed, near_edge, side)
        };
        if moved < 8.0 && speed < 90.0 {
            self.trigger_buddy_reaction(i);
            return true;
        }
        if near_edge {
            self.attach_buddy_wall(i, side);
            return true;
        }
        let b = &mut self.buddies[i];
        b.falling = true;
        b.walking = false;
        b.chute = 0.0;
        b.use_chute = true;
        b.vx = (b.drag_vel.0 * 0.62).clamp(-950.0, 950.0);
        b.vy = (b.drag_vel.1 * 0.62).clamp(-550.0, 880.0);
        b.jelly = 0.58;
        true
    }

    fn spawn_puff(&mut self, x: f32, y: f32, count: usize) {
        for k in 0..count {
            let ang = k as f32 / count as f32 * std::f32::consts::TAU
                + self.festive_rng.range(-0.2, 0.2);
            let speed = self.festive_rng.range(28.0, 70.0);
            self.sparkles.push(Sparkle {
                x,
                y,
                vx: ang.cos() * speed,
                vy: ang.sin() * speed - 25.0,
                age: 0.0,
                life: 0.55,
            });
        }
    }

    fn attach_buddy_wall(&mut self, i: usize, side: i8) {
        let b = &mut self.buddies[i];
        b.dragging = false;
        b.falling = false;
        b.walking = false;
        b.chute = 0.0;
        b.vx = 0.0;
        b.vy = 0.0;
        b.ladder_progress = -1.0;
        b.wall_side = side;
        b.x = if side < 0 { 2.0 } else { self.width - 2.0 };
        b.y = b.y.clamp(90.0, self.height - 95.0);
        b.dir = if side < 0 { 1.0 } else { -1.0 };
        b.wall_timer = self.festive_rng.range(5.5, 9.5);
        b.wall_dir = if self.festive_rng.unit() < 0.5 { 1.0 } else { -1.0 };
        b.jelly = 0.55;
        let (px, py) = (if side < 0 { 16.0 } else { self.width - 16.0 }, b.y);
        self.spawn_puff(px, py, 8);
    }

    fn trigger_buddy_reaction(&mut self, i: usize) {
        let (x, y) = (self.buddies[i].x, self.buddies[i].y);
        if self.time - self.buddies[i].last_tap_t < 2.0 {
            self.buddies[i].tap_count = self.buddies[i].tap_count.saturating_add(1);
        } else {
            self.buddies[i].tap_count = 1;
        }
        self.buddies[i].last_tap_t = self.time;
        if self.buddies[i].tap_count >= 3 {
            self.buddies[i].tap_count = 0;
            self.spawn_puff(x, y - 52.0, 18);
            for j in 0..self.buddies.len() {
                if self.buddies[j].wall_side == 0 && !self.buddies[j].falling {
                    self.buddies[j].falling = true;
                    self.buddies[j].walking = false;
                    self.buddies[j].use_chute = false;
                    self.buddies[j].chute = 0.0;
                    self.buddies[j].vy = -240.0;
                    self.buddies[j].vx = 0.0;
                    let (bx, by) = (self.buddies[j].x, self.buddies[j].y);
                    self.spawn_puff(bx, by - 26.0, 5);
                }
            }
            return;
        }
        self.buddies[i].reaction = (self.buddies[i].reaction + 1) % 3;
        match self.buddies[i].reaction {
            0 => {
                let b = &mut self.buddies[i];
                if b.wall_side == 0 && !b.falling {
                    b.falling = true;
                    b.walking = false;
                    b.use_chute = false;
                    b.chute = 0.0;
                    b.vy = -260.0;
                    b.vx = 0.0;
                }
                self.spawn_puff(x, y - 26.0, 8);
            }
            1 => {
                self.buddies[i].jelly = 0.45;
                self.spawn_puff(x, y - 14.0, 6);
            }
            _ => {
                let b = &mut self.buddies[i];
                if b.wall_side == 0 && !b.falling {
                    b.falling = true;
                    b.walking = false;
                    b.use_chute = false;
                    b.chute = 0.0;
                    b.vy = -190.0;
                }
                let dir = b.dir;
                let tx = x + dir * self.festive_rng.range(130.0, 240.0);
                self.buddy_toss_snowball(i, tx);
                self.spawn_puff(x, y - 28.0, 6);
            }
        }
    }

    /// Screen-local clickable circles for the hook thread's hit test.
    pub fn click_targets(&self) -> Vec<(f32, f32, f32)> {
        let mut out = Vec::new();
        if self.tracker.fullscreen_app {
            return out;
        }
        if self.config.snowballs_enabled {
            for b in &self.balls.list {
                if !b.falling {
                    out.push((b.x, b.y, b.r));
                }
            }
        }
        for g in &self.gifts {
            out.push((g.x, g.y, 10.0));
        }
        if self.config.trees_enabled {
            for t in &self.trees {
                out.push((t.x, t.y - 45.0 * t.scale, 28.0 * t.scale));
            }
        }
        if self.config.buddies_enabled {
            for b in &self.buddies {
                if !b.falling {
                    out.push((b.x, b.y - 24.0, 22.0));
                }
            }
        }
        out
    }

    fn spawn_gift(&mut self, x: f32, y: f32, vx: f32, vy: f32, style: u8) {
        let style = style % 4;
        self.gifts.push(Gift {
            x,
            y,
            vx,
            vy,
            rest: false,
            red: style % 2 == 0,
            style,
            rot: self.festive_rng.range(-0.5, 0.5),
            rot_vel: self.festive_rng.range(-4.5, 4.5),
            bounced: false,
            host: Host::Ground,
            host_x: 0.0,
            rest_age: 0.0,
        });
        while self.gifts.len() > MAX_GIFTS {
            self.gifts.remove(0);
        }
    }

    pub fn claim_gift(&mut self, pos: (f32, f32)) -> bool {
        let mut found = None;
        for (i, g) in self.gifts.iter().enumerate() {
            let dx = pos.0 - g.x;
            let dy = pos.1 - g.y;
            if dx * dx + dy * dy <= 14.0 * 14.0 {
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
        self.prizes.push(MiniPrize {
            x: gift.x,
            y: gift.y,
            kind: (self.festive_rng.unit() * 4.0) as u8 % 4,
            age: 0.0,
        });
        true
    }

    fn tree_at(&self, pos: (f32, f32)) -> Option<usize> {
        if !self.config.trees_enabled || self.tracker.fullscreen_app {
            return None;
        }
        for (i, t) in self.trees.iter().enumerate().rev() {
            if t.falling || t.dragging {
                continue;
            }
            let s = t.scale;
            if (pos.0 - t.x).abs() <= 28.0 * s && pos.1 >= t.y - 88.0 * s && pos.1 <= t.y + 8.0 {
                return Some(i);
            }
        }
        None
    }

    /// Start dragging a Christmas tree under the press point.
    pub fn grab_tree(&mut self, pos: (f32, f32)) -> bool {
        let Some(i) = self.tree_at(pos) else {
            return false;
        };
        let t = &mut self.trees[i];
        t.dragging = true;
        t.falling = false;
        t.drag_off = (t.x - pos.0, t.y - pos.1);
        t.drag_start = pos;
        t.vx = 0.0;
        t.vy = 0.0;
        true
    }

    fn drag_tree(&mut self, pos: (f32, f32)) {
        for t in &mut self.trees {
            if t.dragging {
                t.x = pos.0 + t.drag_off.0;
                t.y = pos.1 + t.drag_off.1;
            }
        }
    }

    fn release_tree(&mut self, pos: (f32, f32)) -> bool {
        let mut idx = None;
        for (i, t) in self.trees.iter_mut().enumerate() {
            if t.dragging {
                t.dragging = false;
                idx = Some(i);
                break;
            }
        }
        let Some(i) = idx else { return false };
        let moved = ((pos.0 - self.trees[i].drag_start.0).powi(2)
            + (pos.1 - self.trees[i].drag_start.1).powi(2))
        .sqrt();
        if moved < 8.0 {
            self.trigger_tree_tap(i);
            return true;
        }
        let x = self.trees[i].x.clamp(40.0, self.width - 40.0);
        let mut placed = false;
        for w in &self.tracker.windows {
            let Some(p) = &w.pile else { continue };
            if p.width < 70.0 {
                continue;
            }
            if x >= p.min_x + 16.0 && x <= p.min_x + p.width - 16.0 {
                let top = p.top_y - p.height_at(x);
                if (self.trees[i].y - top).abs() < 34.0 {
                    let t = &mut self.trees[i];
                    t.host = Host::Window(w.hwnd.0 as isize);
                    t.host_x = p.min_x;
                    t.x = x;
                    t.y = top + 1.0;
                    t.base_scale *= 0.85;
                    t.target_scale = t.base_scale * (1.0 + t.gifts_hung as f32 * 0.14);
                    t.falling = false;
                    t.rot = 0.0;
                    t.rot_vel = 0.0;
                    placed = true;
                    break;
                }
            }
        }
        if !placed {
            let t = &mut self.trees[i];
            t.host = Host::Ground;
            t.x = x;
            t.x_frac = x / self.width.max(1.0);
            t.y = self.height - self.tracker.ground().height_at(x) + 1.0;
            t.falling = false;
            t.rot = 0.0;
            t.rot_vel = 0.0;
        }
        true
    }

    fn trigger_tree_tap(&mut self, i: usize) {
        if i >= self.trees.len() {
            return;
        }
        self.trees[i].impulse = 1.0;
        let (bx, by, sc) = {
            let t = &self.trees[i];
            (t.x, t.y - 46.0 * t.scale, t.scale)
        };
        for k in 0..8 {
            let ang = k as f32 * std::f32::consts::TAU / 8.0;
            self.sparkles.push(Sparkle {
                x: bx + ang.cos() * 8.0 * sc,
                y: by + ang.sin() * 8.0 * sc,
                vx: ang.cos() * 55.0,
                vy: ang.sin() * 55.0 - 25.0,
                age: 0.0,
                life: 0.75,
            });
        }
        for k in 0..8 {
            let ang = k as f32 * std::f32::consts::TAU / 8.0;
            self.clumps.push(Clump {
                x: bx + ang.cos() * 12.0 * sc,
                y: by + ang.sin() * 10.0 * sc,
                vx: ang.cos() * 60.0,
                vy: -40.0 - ang.sin().abs() * 50.0,
                r: 1.4,
                alive: true,
            });
        }
        let t = &mut self.trees[i];
        if self.time - t.last_tap < 2.4 {
            t.tap_combo = t.tap_combo.saturating_add(1);
        } else {
            t.tap_combo = 1;
        }
        t.last_tap = self.time;
        if t.tap_combo >= 3 {
            t.tap_combo = 0;
            for k in 0..24 {
                let ang = k as f32 * std::f32::consts::TAU / 24.0;
                let rad = self.festive_rng.range(24.0, 60.0);
                self.sparkles.push(Sparkle {
                    x: bx + ang.cos() * rad,
                    y: by + ang.sin() * rad,
                    vx: ang.cos() * 140.0,
                    vy: ang.sin() * 140.0 - 20.0,
                    age: 0.0,
                    life: 0.9,
                });
            }
            self.trees[i].impulse = 1.0;
        }
    }

    pub fn tap_tree(&mut self, pos: (f32, f32)) -> bool {
        let Some(i) = self.tree_at(pos) else {
            return false;
        };
        self.trigger_tree_tap(i);
        true
    }

    fn hang_gift_on_tree(&mut self, i: usize, style: u8) -> bool {
        if i >= self.trees.len() {
            return false;
        }
        let t = &mut self.trees[i];
        if t.falling || t.dragging || t.gifts_hung >= 9 {
            return false;
        }
        t.gifts_hung += 1;
        t.target_scale = t.base_scale * (1.0 + t.gifts_hung as f32 * 0.14);
        t.impulse = 1.0;
        let _ = style;
        if t.gifts_hung >= 9 {
            t.shower_timer = 0.65;
        }
        true
    }

    /// Returns the raw Present HRESULT so the caller can log anomalies
    /// (e.g. DXGI_STATUS_OCCLUDED = 0x087A0001).
    pub fn draw(
        &mut self,
        dt: f32,
        stats_text: Option<&str>,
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
            let fullscreen = self.tracker.fullscreen_app;

            if fullscreen && !self.config.show_over_fullscreen {
                self.ctx.BeginDraw();
                let clear = D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                };
                self.ctx.Clear(Some(&clear));
                self.ctx.EndDraw(None, None)?;
                let hr = self.swapchain.Present(1, DXGI_PRESENT(0));
                return Ok(hr.0);
            }

            // Snowballs follow the cursor over the snow bands.
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let cursor_local = (
                (cursor.x - self.rect.left) as f32,
                (cursor.y - self.rect.top) as f32,
            );
            let snowballs_on = self.config.snowballs_enabled && !fullscreen;
            if snowballs_on {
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
                for splat in self.balls.take_splats() {
                    self.tracker.splat(splat.host, splat.x, splat.radius);
                    let n = ((splat.radius * 1.2) as usize).clamp(6, 16);
                    for k in 0..n {
                        let ang = k as f32 * std::f32::consts::TAU / n as f32;
                        self.clumps.push(Clump {
                            x: splat.x + ang.cos() * splat.radius * 0.5,
                            y: self
                                .tracker
                                .pile(splat.host)
                                .map(|p| p.top_y - p.height_at(splat.x))
                                .unwrap_or(0.0),
                            vx: ang.cos() * 90.0,
                            vy: -ang.sin().abs() * 80.0 - 20.0,
                            r: 1.6,
                            alive: true,
                        });
                    }
                }
                self.snowmen_built += self.balls.drain_snowmen_built();
            }

            let mut landings = Vec::new();
            let tracker_for_snow = if fullscreen {
                None
            } else {
                Some(&self.tracker)
            };
            self.snow.update(dt, tracker_for_snow, &mut landings);
            if !fullscreen {
                self.flakes_landed += landings.len() as u32;
                for l in &landings {
                    self.tracker.land(l.window, l.x, l.amount);
                    if l.sparkle {
                        self.spawn_glint(l.x, l.y + 1.0);
                    }
                }
            }
            if fullscreen {
                self.clumps.clear();
            } else {
                update_clumps(
                    &mut self.clumps,
                    dt,
                    &self.tracker,
                    self.width,
                    self.height,
                );
            }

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
                if !fullscreen {
                    // Snow sitting on window tops, back-to-front so front piles
                    // cover the ones behind them.
                    self.draw_piles()?;
                    self.draw_glints();
                    if snowballs_on {
                        self.draw_balls()?;
                    }
                    if self.config.garlands_enabled {
                        self.draw_garlands(cursor_local)?;
                    }
                    if self.config.trees_enabled {
                        self.draw_trees()?;
                    }
                    if self.config.buddies_enabled {
                        self.draw_buddies();
                    }
                    self.draw_plow();
                    self.draw_meteors();
                    self.draw_santa();
                    self.draw_gifts();
                    self.draw_prizes();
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
                }

                for f in self.snow.flakes() {
                    let fade = vertical_fade(f.y, self.height);
                    let twinkle = if f.sparkle {
                        0.62 + 0.38 * (self.time * 4.2 + f.phase * 3.0).sin()
                    } else {
                        1.0
                    };
                    let alpha = (f.opacity * fade * twinkle).clamp(0.0, 1.0);
                    if f.sparkle {
                        let r = 0.5 * f.size * 2.2 * 1.95 * fade;
                        let dst = D2D_RECT_F {
                            left: f.x - r,
                            top: f.y - r,
                            right: f.x + r,
                            bottom: f.y + r,
                        };
                        let col = (f.sprite & 3) as f32;
                        let row = (f.sprite >> 2) as f32;
                        let src = D2D_RECT_F {
                            left: col * FLAKE_SHEET_CELL,
                            top: row * FLAKE_SHEET_CELL,
                            right: (col + 1.0) * FLAKE_SHEET_CELL,
                            bottom: (row + 1.0) * FLAKE_SHEET_CELL,
                        };
                        self.ctx.DrawBitmap(
                            &self.flake_sheet,
                            Some(&dst),
                            alpha,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            Some(&src),
                            None,
                        );
                    } else {
                        let r = 0.5 * f.size * 2.2 * 1.25 * fade;
                        let dst = D2D_RECT_F {
                            left: f.x - r,
                            top: f.y - r,
                            right: f.x + r,
                            bottom: f.y + r,
                        };
                        self.ctx.DrawBitmap(
                            &self.soft_flake_sprite,
                            Some(&dst),
                            alpha,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                    }
                }

                if let Some(text) = stats_text.filter(|t| !t.is_empty()) {
                    let wide: Vec<u16> = text.encode_utf16().collect();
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
                        &wide,
                        &self.text_format,
                        &shadow,
                        &self.shadow_brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    ID2D1RenderTarget::DrawText(
                        &self.ctx,
                        &wide,
                        &self.text_format,
                        &rect,
                        &self.text_brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if self.panel_open {
                    let controls = self.draw_panel();
                    self.panel_controls = controls;
                }
            }

            self.ctx.EndDraw(None, None)?;
            let hr = self.swapchain.Present(1, DXGI_PRESENT(0));
            Ok(hr.0)
        }
    }

    fn draw_piles(&mut self) -> Result<()> {
        let mut active: Vec<u64> = Vec::new();
        {
            let Self {
                ctx,
                _d2d_factory,
                tracker,
                pile_cache,
                pile_body_brush,
                pile_shade_brush,
                pile_rim_brush,
                pile_scale,
                ..
            } = self;
            for w in tracker.windows.iter().rev() {
                if let Some(p) = &w.pile {
                    active.push(p.id);
                    draw_pile_cached(
                        ctx,
                        _d2d_factory,
                        pile_cache,
                        pile_body_brush,
                        pile_shade_brush,
                        pile_rim_brush,
                        *pile_scale,
                        p,
                    )?;
                }
            }
            let ground = tracker.ground();
            active.push(ground.id);
            draw_pile_cached(
                ctx,
                _d2d_factory,
                pile_cache,
                pile_body_brush,
                pile_shade_brush,
                pile_rim_brush,
                *pile_scale,
                ground,
            )?;
        }
        self.pile_cache.retain(|id, _| active.contains(id));
        Ok(())
    }

    fn spawn_glint(&mut self, x: f32, y: f32) {
        spawn_glint_into(&mut self.glints, x, y);
    }

    fn draw_glints(&self) {
        if self.glints.is_empty() {
            return;
        }
        unsafe {
            let _ = self.ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_ADD);
            for g in &self.glints {
                let (scale, alpha) = glint_scale_alpha(g.age);
                let r = 7.0 * self.pile_scale * scale;
                let dst = D2D_RECT_F {
                    left: g.x - r,
                    top: g.y - r,
                    right: g.x + r,
                    bottom: g.y + r,
                };
                self.ctx.DrawBitmap(
                    &self.glint_sprite,
                    Some(&dst),
                    alpha,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
            let _ = self.ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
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
        const SLOTS: [(f32, f32); 9] = [
            (-14.0, -20.0),
            (13.0, -23.0),
            (0.0, -28.0),
            (-11.0, -36.0),
            (11.0, -40.0),
            (-6.0, -48.0),
            (7.0, -52.0),
            (-3.0, -58.0),
            (4.0, -63.0),
        ];
        unsafe {
            for tree in &self.trees {
                let base_x = tree.x;
                let base_y = tree.y;
                let angle = tree.rot
                    + (self.time * 0.55 + tree.phase).sin() * 0.018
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
                for (k, (gx, gy)) in SLOTS
                    .iter()
                    .take(tree.gifts_hung as usize)
                    .enumerate()
                {
                    let brush = if k % 2 == 0 {
                        &self.gift_red_brush
                    } else {
                        &self.gift_green_brush
                    };
                    self.draw_gift(*gx, *gy, 7.5, brush);
                }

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

    fn step_trees(&mut self, dt: f32) {
        if !self.config.trees_enabled {
            return;
        }
        let width = self.width;
        let height = self.height;
        let mut showers: Vec<(f32, f32, f32)> = Vec::new();
        let tracker = &self.tracker;
        for t in &mut self.trees {
            t.impulse = (t.impulse - 3.0 * dt).max(0.0);
            if t.dragging {
                continue;
            }
            if t.falling {
                t.vy += 1400.0 * dt;
                t.x += t.vx * dt;
                t.y += t.vy * dt;
                t.rot += t.rot_vel * dt;
                let ground_top = height - tracker.ground().height_at(t.x) + 1.0;
                if t.y >= ground_top {
                    t.y = ground_top;
                    t.host = Host::Ground;
                    t.x = t.x.clamp(40.0, width - 40.0);
                    t.x_frac = t.x / width.max(1.0);
                    t.falling = false;
                    t.rot = 0.0;
                    t.rot_vel = 0.0;
                }
                continue;
            }
            match t.host {
                Host::Ground => {
                    t.x = t.x_frac * width;
                    t.y = height - tracker.ground().height_at(t.x) + 1.0;
                }
                Host::Window(_) => {
                    if let Some(p) = tracker.pile(t.host) {
                        let dx = p.min_x - t.host_x;
                        if dx.abs() > 0.01 {
                            t.x += dx;
                            t.host_x = p.min_x;
                        }
                        t.x = t.x.clamp(p.min_x + 18.0, p.min_x + p.width - 18.0);
                        t.y = p.top_y - p.height_at(t.x) + 1.0;
                    } else {
                        t.host = Host::Ground;
                        t.x_frac = t.x / width.max(1.0);
                        t.falling = true;
                        t.vx = 0.0;
                        t.vy = 0.0;
                        t.rot_vel = 0.0;
                    }
                }
            }
            t.scale += (t.target_scale - t.scale) * (dt * 5.0).min(1.0);
            if t.shower_timer > 0.0 {
                t.shower_timer -= dt;
                if t.shower_timer <= 0.0 {
                    showers.push((t.x, t.y - 40.0 * t.scale, t.scale));
                    t.gifts_hung = 0;
                    t.target_scale = t.base_scale;
                    t.impulse = 1.0;
                }
            }
        }
        for (x, y, sc) in showers {
            for k in 0..9u8 {
                let vx = self.festive_rng.range(-95.0, 95.0) * sc;
                let vy = -self.festive_rng.range(90.0, 175.0) * sc;
                self.spawn_gift(x, y, vx, vy, k);
            }
            self.spawn_puff(x, y, 10);
        }
    }

    fn step_festive(&mut self, dt: f32) {
        self.step_trees(dt);
        for s in &mut self.sparkles {
            s.age += dt;
            s.x += s.vx * dt;
            s.y += s.vy * dt;
            s.vy += 180.0 * dt;
        }
        self.sparkles.retain(|s| s.age < s.life);
        for g in &mut self.glints {
            g.age += dt;
        }
        self.glints.retain(|g| g.age < GLINT_LIFE);
        for p in &mut self.prizes {
            p.age += dt;
        }
        self.prizes.retain(|p| p.age < 1.6);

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
        if self.config.santa_enabled {
            self.santa_timer -= dt;
            if self.santa.is_none() && self.santa_timer <= 0.0 {
                self.santa_timer = self.config.reindeer_interval.max(20.0)
                    * self.festive_rng.range(0.85, 1.3);
                let dir = if self.festive_rng.unit() < 0.5 { 1.0 } else { -1.0 };
                let x = if dir > 0.0 { -130.0 } else { self.width + 130.0 };
                self.santa = Some(Santa {
                    x,
                    y: self.height * self.festive_rng.range(0.10, 0.22),
                    speed: dir * self.festive_rng.range(170.0, 240.0),
                    gift_timer: 1.6,
                    dir,
                    drop_chance: self.festive_rng.range(0.55, 0.95),
                });
            }
            let mut drop_at: Option<(f32, f32, u8)> = None;
            if let Some(s) = &mut self.santa {
                s.x += s.speed * dt;
                s.gift_timer -= dt;
                if s.gift_timer <= 0.0 {
                    s.gift_timer = self.festive_rng.range(1.8, 3.4);
                    if self.festive_rng.unit() < s.drop_chance {
                        drop_at = Some((
                            s.x - s.dir * 16.0,
                            s.y + 8.0,
                            (self.festive_rng.unit() * 4.0) as u8,
                        ));
                    }
                }
                if (s.dir > 0.0 && s.x > self.width + 140.0)
                    || (s.dir < 0.0 && s.x < -140.0)
                {
                    self.santa = None;
                }
            }
            if let Some((x, y, style)) = drop_at {
                let vx = self.festive_rng.range(-25.0, 25.0);
                let vy = self.festive_rng.range(40.0, 90.0);
                self.spawn_gift(x, y, vx, vy, style);
            }
        }
        step_gifts(&mut self.gifts, &self.tracker, self.height, dt);

        // Automatic snowplow trigger (ground full or periodic sweep).
        self.plow_timer -= dt;
        if !self.cleaning && !self.tracker.fullscreen_app && self.plow_timer <= 0.0 {
            self.plow_timer = 1.0;
            if self.config.auto_clear
                && (self.tracker.ground_fullness() >= 0.8
                    || self.time - self.last_sweep_t >= self.config.sweep_interval)
            {
                self.start_cleanup(false);
            }
        }
        self.step_plows(dt);
        self.step_buddies(dt);
    }

    pub fn trigger_cleanup(&mut self) {
        self.start_cleanup(true);
    }

    fn start_cleanup(&mut self, force: bool) {
        if self.cleaning || self.tracker.fullscreen_app {
            return;
        }
        let style = self.config.plow_style;
        let speed_scale = self.config.plow_speed.max(0.45);
        let base_sc = (self.height / 1080.0).clamp(0.8, 2.0) * 1.1;
        let mut plows: Vec<Plow> = Vec::new();
        let ground_snow = self.tracker.ground().heights.iter().any(|h| *h > 0.4);
        if force || ground_snow {
            let margin = 78.0 * base_sc;
            let start_x = self.width + margin;
            let end_x = -margin;
            let duration = 7.0;
            let speed = (start_x - end_x) / duration * speed_scale;
            let ground_y = self.height - self.tracker.ground().height_at(start_x);
            plows.push(Plow {
                host: Host::Ground,
                x: start_x,
                y: ground_y,
                dir: -1.0,
                speed,
                wave_mass: 0.0,
                style,
                scale: 1.0,
                prev_front: start_x - 42.0,
                end_x,
                falling: false,
                vy: 0.0,
                rot: 0.0,
                rot_vel: 0.0,
                age: 0.0,
            });
        }
        for w in &self.tracker.windows {
            let Some(p) = &w.pile else { continue };
            if p.width < 80.0 || !p.heights.iter().any(|h| *h > 0.4) {
                continue;
            }
            if !force && p.heights.iter().sum::<f32>() < 1.0 {
                continue;
            }
            let scale = 0.65;
            let start_x = p.min_x + (p.width - 18.0 * scale).max(20.0 * scale);
            let end_x = p.min_x + 4.0 * scale;
            let duration = (7.0 * p.width / self.width.max(1.0)).clamp(1.8, 7.0);
            let speed = (start_x - end_x) / duration * speed_scale;
            plows.push(Plow {
                host: Host::Window(w.hwnd.0 as isize),
                x: start_x,
                y: p.top_y,
                dir: -1.0,
                speed,
                wave_mass: 0.0,
                style,
                scale,
                prev_front: start_x - 42.0 * scale,
                end_x,
                falling: false,
                vy: 0.0,
                rot: 0.0,
                rot_vel: 0.0,
                age: 0.0,
            });
        }
        if plows.is_empty() {
            return;
        }
        self.plows = plows;
        self.cleaning = true;
        self.last_sweep_t = self.time;
        self.plow_trips += 1;
    }

    fn step_plows(&mut self, dt: f32) {
        if !self.cleaning && self.plows.is_empty() {
            return;
        }
        let height = self.height;
        let mut finished = false;
        for idx in 0..self.plows.len() {
            let mut p = self.plows[idx];
            p.age += dt;
            if p.falling {
                p.vy += 1500.0 * dt;
                p.y += p.vy * dt;
                p.rot += p.rot_vel * dt;
                self.plows[idx] = p;
                continue;
            }
            p.x += p.dir * p.speed * dt;
            let front = p.x + p.dir * 42.0 * p.scale;
            let lo = p.prev_front.min(front);
            let hi = p.prev_front.max(front);
            p.prev_front = front;
            let cleared = self.tracker.sweep(p.host, lo, hi);
            let mut mass = 0.0;
            let budget = 900usize.saturating_sub(self.clumps.len());
            let mut emitted = 0usize;
            for (cx, top_y, h) in &cleared {
                mass += *h;
                let want = ((*h / 4.5).ceil() as usize).clamp(1, 4);
                for _ in 0..want {
                    if emitted >= budget || self.clumps.len() > 900 {
                        break;
                    }
                    self.clumps.push(Clump {
                        x: cx + self.festive_rng.range(-2.0, 2.0),
                        y: top_y - self.festive_rng.range(0.0, h.min(14.0)),
                        vx: self.festive_rng.range(-320.0, -140.0),
                        vy: self.festive_rng.range(-220.0, -90.0),
                        r: self.festive_rng.range(1.2, 2.4),
                        alive: true,
                    });
                    emitted += 1;
                }
            }
            p.wave_mass = (p.wave_mass * (1.0 - dt * 1.4) + mass * 0.28).clamp(0.0, 32.0);
            if p.wave_mass < 0.0 {
                p.wave_mass = 0.0;
            }
            let _ = p.wave_mass;

            // Snowballs in the blade's path get knocked away.
            let removed = self.balls.remove_on_host_in_range(p.host, lo, hi);
            if removed > 0 {
                self.spawn_puff((lo + hi) * 0.5, self.tracker.pile(p.host).map(|q| q.top_y).unwrap_or(p.y), 8);
            }

            if p.x <= p.end_x {
                self.tracker.clear_host(p.host);
                p.falling = true;
                p.dir = -1.0;
                p.age = 0.0;
                if matches!(p.host, Host::Window(_)) {
                    for _ in 0..12 {
                        if let Some(q) = self.tracker.pile(p.host) {
                            self.clumps.push(Clump {
                                x: q.min_x + self.festive_rng.range(-5.0, 4.0),
                                y: p.y - self.festive_rng.range(2.0, 12.0),
                                vx: self.festive_rng.range(-110.0, -25.0),
                                vy: self.festive_rng.range(-65.0, 20.0),
                                r: self.festive_rng.range(1.2, 2.2),
                                alive: true,
                            });
                        }
                    }
                    p.vy = -20.0;
                    p.rot_vel = 1.2;
                } else {
                    p.vy = -10.0;
                    p.rot_vel = 0.0;
                }
            }
            self.plows[idx] = p;
        }
        self.plows.retain(|p| {
            !p.falling
                || (p.y < height + 120.0
                    && p.age < if matches!(p.host, Host::Ground) { 0.55 } else { 1.3 })
        });
        if self.plows.is_empty() {
            finished = true;
        }
        if finished {
            self.finish_cleanup();
        }
    }

    fn finish_cleanup(&mut self) {
        self.cleaning = false;
        self.plows.clear();
    }

    fn buddy_toss_snowball(&mut self, i: usize, target_x: f32) {
        if !self.config.snowballs_enabled || i >= self.buddies.len() {
            return;
        }
        let (bx, by, dir) = {
            let b = &mut self.buddies[i];
            let dir = if target_x >= b.x { 1.0 } else { -1.0 };
            b.dir = dir;
            (b.x, b.y, dir)
        };
        let vx = dir * self.festive_rng.range(150.0, 240.0);
        let vy = -self.festive_rng.range(220.0, 320.0);
        let r = self.festive_rng.range(7.0, 10.5);
        self.balls
            .spawn_projectile(bx + dir * 14.0, by - 18.0, r, vx, vy, true, i as i16);
    }

    fn step_buddies(&mut self, dt: f32) {
        if !self.config.buddies_enabled || self.tracker.fullscreen_app {
            return;
        }
        let width = self.width;
        let height = self.height;
        let time = self.time;
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        let mx = (cursor.x - self.rect.left) as f32;
        let my = (cursor.y - self.rect.top) as f32;
        for i in 0..self.buddies.len() {
            // --- timers & cooldowns ---
            {
                let b = &mut self.buddies[i];
                b.jelly = (b.jelly - dt).max(0.0);
                b.wall_cooldown -= dt;
                b.ladder_cooldown -= dt;
                b.snowman_cooldown -= dt;
                b.tree_cooldown -= dt;
                b.peer_cooldown -= dt;
                b.cannon_cooldown -= dt;
                if b.cannon_timer > 0.0 {
                    b.cannon_timer -= dt;
                }
                if b.dragging {
                    continue;
                }
            }

            // --- wall climbing ---
            if self.buddies[i].wall_side != 0 {
                let mut detach = false;
                {
                    let b = &mut self.buddies[i];
                    let side = b.wall_side;
                    b.x = if side < 0 { 2.0 } else { width - 2.0 };
                    b.y += b.wall_dir * 20.0 * dt;
                    if b.y <= 90.0 {
                        b.y = 90.0;
                        b.wall_dir = 1.0;
                    } else if b.y >= height - 95.0 {
                        b.y = height - 95.0;
                        b.wall_dir = -1.0;
                    }
                    b.dir = if side < 0 { 1.0 } else { -1.0 };
                    b.phase += dt * 7.5;
                    b.wall_timer -= dt;
                    detach = b.wall_timer <= 0.0;
                }
                if detach {
                    let mut puff = None;
                    {
                        let b = &mut self.buddies[i];
                        let side = b.wall_side;
                        b.wall_side = 0;
                        let inward = if side < 0 { 1.0 } else { -1.0 };
                        b.x += inward * 14.0;
                        b.vx = inward * 140.0;
                        b.vy = -130.0;
                        b.falling = true;
                        b.walking = false;
                        b.use_chute = true;
                        b.chute = 0.0;
                        b.wall_cooldown = 18.0;
                        b.jelly = 0.48;
                        puff = Some((b.x, b.y - 18.0));
                    }
                    if let Some((px, py)) = puff {
                        self.spawn_puff(px, py, 6);
                    }
                }
                continue;
            }

            // --- magic ladder ---
            if self.buddies[i].ladder_progress >= 0.0 {
                let mut done = None;
                {
                    let b = &mut self.buddies[i];
                    b.ladder_progress += dt / 1.35;
                    let p = b.ladder_progress.min(1.0);
                    b.x = b.ladder_start.0 + (b.ladder_end.0 - b.ladder_start.0) * p;
                    b.y = b.ladder_start.1 + (b.ladder_end.1 - b.ladder_start.1) * p;
                    b.dir = if b.ladder_end.0 >= b.ladder_start.0 { 1.0 } else { -1.0 };
                    b.phase += dt * 10.0;
                    if p >= 1.0 {
                        b.ladder_progress = -1.0;
                        done = Some((b.x, b.y, b.ladder_target_host, b.ladder_target_x));
                    }
                }
                if let Some((x, y, host, tx)) = done {
                    if let Some(pile) = self.tracker.pile(host) {
                        let (min_x, top) = (pile.min_x, pile.top_y - pile.height_at(x));
                        {
                            let b = &mut self.buddies[i];
                            b.host = host;
                            b.host_x = min_x;
                            if matches!(host, Host::Ground) {
                                b.x = tx.clamp(26.0, width - 26.0);
                                b.dir = if tx >= x { 1.0 } else { -1.0 };
                                b.y = top;
                            } else {
                                b.x = tx.clamp(min_x + 22.0, min_x + pile.width - 22.0);
                                b.y = top;
                            }
                            b.walking = true;
                            b.falling = false;
                            b.ladder_cooldown = self.festive_rng.range(6.0, 11.0);
                            b.jelly = 0.35;
                        }
                        self.spawn_puff(x, y - 22.0, 5);
                    } else {
                        let b = &mut self.buddies[i];
                        b.host = host;
                        b.walking = true;
                        b.falling = false;
                    }
                }
                continue;
            }

            // --- falling / parachute / hop ---
            if self.buddies[i].falling {
                let mut land: Option<(usize, f32)> = None;
                {
                    let b = &mut self.buddies[i];
                    b.chute += dt;
                    if b.use_chute && b.chute > 0.16 {
                        b.vy += 700.0 * dt;
                        if b.vy > 70.0 {
                            b.vy = 70.0;
                        }
                        let sway = ((time * 1.9 + b.phase).sin()) * 26.0;
                        b.vx += (sway - b.vx) * (dt * 2.5).min(1.0);
                    } else {
                        b.vy += 1500.0 * dt;
                    }
                    let prev_bottom = b.y;
                    b.x += b.vx * dt;
                    b.y += b.vy * dt;
                    if b.y - 16.0 < 0.0 && b.vy < 0.0 {
                        b.y = 16.0;
                        b.vy = -b.vy * 0.4;
                        b.jelly = 0.4;
                    }
                    if b.x < 16.0 {
                        b.x = 16.0;
                        b.vx = b.vx.abs() * 0.4;
                    } else if b.x > width - 16.0 {
                        b.x = width - 16.0;
                        b.vx = -b.vx.abs() * 0.4;
                    }
                    if b.vy > 0.0 {
                        if let Some((idx, top)) = self.tracker.surface_at(b.x, prev_bottom) {
                            if b.y >= top {
                                land = Some((idx, top));
                            }
                        }
                    }
                }
                if let Some((idx, top)) = land {
                    let host = self.tracker.host_for_index(idx);
                    let host_x = self
                        .tracker
                        .pile(host)
                        .map(|p| p.min_x)
                        .unwrap_or(0.0);
                    let was_chute = {
                        let b = &mut self.buddies[i];
                        b.y = top;
                        b.host = host;
                        b.host_x = host_x;
                        b.falling = false;
                        b.walking = true;
                        b.chute = 0.0;
                        b.use_chute = true;
                        b.vx = 0.0;
                        b.vy = 0.0;
                        b.jelly = 0.55;
                        b.mode = 0;
                        b.timer = self.festive_rng.range(1.2, 2.6);
                        b.wall_side = 0;
                        b.chute > 0.25
                    };
                    let _ = was_chute;
                } else if self.buddies[i].y > height + 80.0 {
                    let b = &mut self.buddies[i];
                    b.y = height - 1.0;
                    b.host = Host::Ground;
                    b.host_x = 0.0;
                    b.falling = false;
                    b.walking = true;
                    b.chute = 0.0;
                    b.vx = 0.0;
                    b.vy = 0.0;
                }
                continue;
            }

            // --- standing on a surface ---
            let host = self.buddies[i].host;
            let Some(pile_info) = self
                .tracker
                .pile(host)
                .map(|p| (p.min_x, p.width, p.top_y))
            else {
                let b = &mut self.buddies[i];
                b.falling = true;
                b.walking = false;
                b.use_chute = true;
                b.chute = 0.0;
                b.vx = 0.0;
                b.vy = 0.0;
                continue;
            };
            let (pile_min_x, pile_width, _pile_top) = pile_info;
            let shift = pile_min_x - self.buddies[i].host_x;
            if shift.abs() > 0.01 {
                let b = &mut self.buddies[i];
                b.x += shift;
                b.host_x = pile_min_x;
            }
            let (lo, hi) = match host {
                Host::Ground => (26.0, width - 26.0),
                Host::Window(_) => (pile_min_x + 22.0, pile_min_x + pile_width - 22.0),
            };
            if hi - lo < 20.0 {
                let b = &mut self.buddies[i];
                b.dir = -b.dir;
                b.y = self
                    .tracker
                    .pile(host)
                    .map(|p| p.top_y - p.height_at(b.x))
                    .unwrap_or(b.y);
                continue;
            }

            // Push away from an approaching snowplow.
            let mut dodged = false;
            for p in &self.plows {
                if p.host == host && (p.x - self.buddies[i].x).abs() < 62.0 && !p.falling {
                    dodged = true;
                    break;
                }
            }
            if dodged {
                let b = &mut self.buddies[i];
                b.falling = true;
                b.walking = false;
                b.use_chute = false;
                b.chute = 0.0;
                b.vy = -280.0;
                b.vx = 0.0;
                b.jelly = 0.45;
                continue;
            }

            // Cursor-proximity snowball toss.
            if self.config.snowballs_enabled
                && time - self.buddies[i].last_throw_t > 4.5
                && (mx - self.buddies[i].x).abs() < 135.0
                && (my - self.buddies[i].y).abs() < 85.0
                && (mx - self.buddies[i].x).abs() > 28.0
            {
                self.buddies[i].last_throw_t = time;
                self.buddy_toss_snowball(i, mx);
            }

            // Tree interaction.
            if self.config.trees_enabled && self.buddies[i].tree_cooldown <= 0.0 {
                let bx = self.buddies[i].x;
                let by = self.buddies[i].y;
                let mut near_tree = None;
                for (ti, t) in self.trees.iter().enumerate() {
                    if !t.falling && !t.dragging && (t.x - bx).abs() < 30.0 && (t.y - by).abs() < 35.0 {
                        near_tree = Some(ti);
                        break;
                    }
                }
                if let Some(ti) = near_tree {
                    self.buddies[i].tree_cooldown = self.festive_rng.range(9.0, 15.0);
                    let tdir = if self.trees[ti].x >= self.buddies[i].x { 1.0 } else { -1.0 };
                    let b = &mut self.buddies[i];
                    b.dir = tdir;
                    b.falling = true;
                    b.walking = false;
                    b.use_chute = false;
                    b.chute = 0.0;
                    b.vy = -150.0;
                    self.trigger_tree_tap(ti);
                    let (px, py) = (self.trees[ti].x, self.trees[ti].y - 40.0);
                    self.spawn_puff(px, py, 6);
                    continue;
                }
            }

            // Snowman interaction.
            if self.config.snowballs_enabled && self.buddies[i].snowman_cooldown <= 0.0 {
                let bx = self.buddies[i].x;
                let by = self.buddies[i].y;
                let mut near = None;
                for ball in &self.balls.list {
                    if ball.decor != 0
                        && !ball.falling
                        && (ball.x - bx).abs() < 34.0
                        && (ball.y - by).abs() < 42.0
                    {
                        near = Some((ball.x, ball.y));
                        break;
                    }
                }
                if let Some((sx, _sy)) = near {
                    self.buddies[i].snowman_cooldown = self.festive_rng.range(10.0, 16.0);
                    {
                        let b = &mut self.buddies[i];
                        b.dir = if sx >= b.x { 1.0 } else { -1.0 };
                        b.falling = true;
                        b.walking = false;
                        b.use_chute = false;
                        b.chute = 0.0;
                        b.vy = -170.0;
                    }
                    self.spawn_puff((bx + sx) * 0.5, by - 34.0, 8);
                    continue;
                }
            }

            // Peer greeting.
            if self.buddies[i].peer_cooldown <= 0.0 {
                let bx = self.buddies[i].x;
                let by = self.buddies[i].y;
                let mut peer = None;
                for j in 0..self.buddies.len() {
                    if j == i {
                        continue;
                    }
                    let o = &self.buddies[j];
                    if !o.dragging && !o.falling && (o.y - by).abs() < 25.0 && (o.x - bx).abs() < 32.0 {
                        peer = Some(j);
                        break;
                    }
                }
                if let Some(j) = peer {
                    let cool = self.festive_rng.range(10.0, 16.0);
                    self.buddies[i].peer_cooldown = cool;
                    self.buddies[j].peer_cooldown = cool;
                    let ox = self.buddies[j].x;
                    let dir = if ox >= bx { 1.0 } else { -1.0 };
                    self.buddies[i].dir = dir;
                    self.buddies[j].dir = -dir;
                    self.spawn_puff((bx + ox) * 0.5, by - 32.0, 8);
                    if self.config.snowballs_enabled && self.festive_rng.unit() < 0.5 {
                        self.buddy_toss_snowball(i, ox + dir * 80.0);
                    } else {
                        for jj in [i, j] {
                            let b = &mut self.buddies[jj];
                            if !b.falling && b.wall_side == 0 {
                                b.falling = true;
                                b.walking = false;
                                b.use_chute = false;
                                b.chute = 0.0;
                                b.vy = -150.0;
                            }
                        }
                    }
                    continue;
                }
            }

            // Gifts: rush to a reachable gift and hang it on a tree / open it.
            let mut found_gift = false;
            let mut rushing_gift = false;
            for gi in (0..self.gifts.len()).rev() {
                let (gx, gy, grest) = {
                    let g = &self.gifts[gi];
                    (g.x, g.y, g.rest)
                };
                if !grest {
                    continue;
                }
                let bx = self.buddies[i].x;
                let by = self.buddies[i].y;
                let dx = gx - bx;
                let dy = (gy - by).abs();
                if dy >= 44.0 || dx.abs() >= 360.0 {
                    continue;
                }
                let (min_x, max_x) = match host {
                    Host::Ground => (26.0, width - 26.0),
                    Host::Window(_) => (pile_min_x + 22.0, pile_min_x + pile_width - 22.0),
                };
                if gx < min_x - 28.0 || gx > max_x + 28.0 {
                    continue;
                }
                if dx.abs() < 34.0 {
                    found_gift = true;
                    let gift = self.gifts.remove(gi);
                    let mut hung = false;
                    if self.config.trees_enabled {
                        let mut near_tree = None;
                        for (ti, t) in self.trees.iter().enumerate() {
                            if t.gifts_hung < 9
                                && !t.falling
                                && (t.x - bx).abs() < 420.0
                                && (t.y - by).abs() < 80.0
                            {
                                near_tree = Some(ti);
                                break;
                            }
                        }
                        if let Some(ti) = near_tree {
                            if self.hang_gift_on_tree(ti, gift.style) {
                                hung = true;
                            }
                        }
                    }
                    if !hung {
                        if self.festive_rng.unit() < 0.5 {
                            self.prizes.push(MiniPrize {
                                x: gift.x,
                                y: gift.y,
                                kind: (self.festive_rng.unit() * 4.0) as u8 % 4,
                                age: 0.0,
                            });
                        }
                    }
                    {
                        let b = &mut self.buddies[i];
                        b.dir = if gx >= b.x { 1.0 } else { -1.0 };
                        b.falling = true;
                        b.walking = false;
                        b.use_chute = false;
                        b.chute = 0.0;
                        b.vy = -165.0;
                        b.mode = 0;
                        b.timer = 0.6;
                    }
                    self.spawn_puff(gx, gy - 20.0, 8);
                    break;
                } else {
                    rushing_gift = true;
                    let b = &mut self.buddies[i];
                    b.dir = if dx >= 0.0 { 1.0 } else { -1.0 };
                    b.mode = 0;
                    b.timer = b.timer.max(0.8);
                }
            }
            if found_gift {
                continue;
            }

            // Snowball cannon easter egg.
            if self.config.snowballs_enabled
                && !rushing_gift
                && self.buddies[i].cannon_cooldown <= 0.0
                && self.buddies[i].mode == 0
                && self.festive_rng.unit() < dt * 1.5
            {
                let bx = self.buddies[i].x;
                let _by = self.buddies[i].y;
                let mut targets: Vec<(f32, f32)> = Vec::new();
                if self.config.trees_enabled {
                    for t in &self.trees {
                        if !t.falling && (t.x - bx).abs() > 75.0 && (t.x - bx).abs() < 560.0 {
                            targets.push((t.x, t.y - 34.0 * t.scale));
                        }
                    }
                }
                for ball in &self.balls.list {
                    if ball.decor != 0 && !ball.falling && (ball.x - bx).abs() > 75.0 && (ball.x - bx).abs() < 560.0 {
                        targets.push((ball.x, ball.y - 12.0));
                    }
                }
                for (j, o) in self.buddies.iter().enumerate() {
                    if j != i && (o.x - bx).abs() > 75.0 && (o.x - bx).abs() < 560.0 {
                        targets.push((o.x, o.y - 18.0));
                    }
                }
                if !targets.is_empty() {
                    let pick = (self.festive_rng.unit() * targets.len() as f32) as usize;
                    let target = targets[pick.min(targets.len() - 1)];
                    let cool = self.festive_rng.range(16.0, 26.0);
                    let b = &mut self.buddies[i];
                    b.cannon_cooldown = cool;
                    b.mode = 1;
                    b.timer = 2.8;
                    b.cannon_timer = 2.8;
                    b.cannon_charge = 0.5;
                    b.cannon_target = target;
                    b.dir = if target.0 >= b.x { 1.0 } else { -1.0 };
                    b.last_shot_t = time;
                    continue;
                }
            }

            // Cannon fuse -> launch projectile.
            let mut fire = None;
            {
                let b = &mut self.buddies[i];
                if b.cannon_charge > 0.0 {
                    b.cannon_charge -= dt;
                    if b.cannon_charge <= 0.0 {
                        fire = Some((b.x, b.y, b.dir, b.cannon_target));
                    }
                }
            }
            if let Some((bx, by, dir, target)) = fire {
                let muzzle = (bx + dir * 26.0, by - 30.0);
                let dx = target.0 - muzzle.0;
                let dy = target.1 - muzzle.1;
                let flight_t = (dx.abs() / 480.0 + 0.28).clamp(0.55, 0.95);
                let vx = dx / flight_t;
                let vy = (dy - 0.5 * 1600.0 * flight_t * flight_t) / flight_t;
                self.balls
                    .spawn_projectile(muzzle.0, muzzle.1, 10.5, vx, vy, true, i as i16);
                self.spawn_puff(muzzle.0, muzzle.1, 8);
            }

            // Action state machine.
            let mut pending_action = 0u8;
            {
                let b = &mut self.buddies[i];
                b.timer -= dt;
                match b.mode {
                    0 => {
                        let move_speed = if rushing_gift { b.speed.max(92.0) * 1.9 } else { b.speed };
                        b.x += b.dir * move_speed * dt;
                        b.phase += dt * if rushing_gift { 16.5 } else { 10.5 };
                        if b.x <= lo || b.x >= hi {
                            let hit_left = b.x <= lo;
                            b.x = if hit_left { lo } else { hi };
                            if !(host == Host::Ground
                                && (hit_left && b.x <= 34.0 || !hit_left && b.x >= width - 34.0)
                                && b.wall_cooldown <= 0.0
                                && self.festive_rng.unit() < 0.45)
                            {
                                b.dir = if hit_left { 1.0 } else { -1.0 };
                            }
                        }
                        if b.timer <= 0.0 && !rushing_gift {
                            let roll = self.festive_rng.unit();
                            if roll < 0.30 && self.config.snowballs_enabled {
                                b.mode = 2;
                                b.timer = 0.8;
                                b.action_fired = false;
                            } else if roll < 0.44
                                && self.config.snowballs_enabled
                                && b.snowman_cooldown <= 0.0
                            {
                                b.mode = 3;
                                b.timer = 1.0;
                                b.action_fired = false;
                                b.snowman_cooldown = 34.0;
                            } else {
                                b.mode = 1;
                                b.timer = self.festive_rng.range(1.0, 2.2);
                            }
                        }
                    }
                    1 => {
                        if b.timer <= 0.0 {
                            if self.festive_rng.unit() < 0.5 {
                                b.dir = -b.dir;
                            }
                            b.mode = 0;
                            b.speed = self.festive_rng.range(36.0, 58.0);
                            b.timer = self.festive_rng.range(2.5, 5.5);
                        }
                    }
                    2 => {
                        if !b.action_fired && b.timer <= 0.45 {
                            b.action_fired = true;
                            pending_action = 2;
                        }
                        if b.timer <= 0.0 {
                            b.mode = 0;
                            b.timer = self.festive_rng.range(2.5, 4.5);
                        }
                    }
                    3 => {
                        if !b.action_fired && b.timer <= 0.4 {
                            b.action_fired = true;
                            pending_action = 3;
                        }
                        if b.timer <= 0.0 {
                            b.mode = 0;
                            b.timer = self.festive_rng.range(3.0, 5.5);
                        }
                    }
                    _ => {}
                }
            }
            if pending_action == 2 {
                let dir = self.buddies[i].dir;
                let tx = self.buddies[i].x + dir * self.festive_rng.range(100.0, 210.0);
                self.buddy_toss_snowball(i, tx);
            } else if pending_action == 3 {
                let host = self.buddies[i].host;
                let bx = self.buddies[i].x;
                let dir = self.buddies[i].dir;
                let sc = (height / 1080.0).clamp(0.8, 2.0);
                if let Some(p) = self.tracker.pile(host) {
                    let x = (bx + dir * 24.0).clamp(p.min_x + 20.0, p.min_x + p.width - 20.0);
                    let radii = if matches!(host, Host::Ground) {
                        [19.0 * sc, 14.0 * sc, 10.0 * sc]
                    } else {
                        [15.0 * sc, 11.0 * sc, 8.0 * sc]
                    };
                    self.balls.spawn_snowman(&self.tracker, host, x, radii);
                    let py = self.buddies[i].y - 34.0;
                    self.spawn_puff(x, py, 8);
                }
            }

            // --- wall / ladder triggers at surface edges ---
            if self.buddies[i].mode == 0 && !self.buddies[i].falling && self.buddies[i].wall_side == 0 {
                let bx = self.buddies[i].x;
                let by = self.buddies[i].y;
                let dir = self.buddies[i].dir;
                if host == Host::Ground
                    && self.buddies[i].wall_cooldown <= 0.0
                    && ((bx <= 34.0 && dir < 0.0) || (bx >= width - 34.0 && dir > 0.0))
                    && self.festive_rng.unit() < 0.45
                {
                    self.attach_buddy_wall(i, if bx < width * 0.5 { -1 } else { 1 });
                    continue;
                }
                if self.buddies[i].ladder_cooldown <= 0.0 {
                    if matches!(host, Host::Window(_))
                        && (bx <= lo + 1.0 || bx >= hi - 1.0)
                        && self.festive_rng.unit() < 0.4
                    {
                        let edge_left = bx <= lo + 1.0;
                        let edge_x = if edge_left {
                            pile_min_x + 2.0
                        } else {
                            pile_min_x + pile_width - 2.0
                        };
                        let out_x = (edge_x + if edge_left { -30.0 } else { 30.0 })
                            .clamp(24.0, width - 24.0);
                        let edge_y = self
                            .tracker
                            .pile(host)
                            .map(|p| p.top_y - p.height_at(edge_x))
                            .unwrap_or(by);
                        let ground_y = height - self.tracker.ground().height_at(out_x) + 1.0;
                        let cool = self.festive_rng.range(6.0, 11.0);
                        let b = &mut self.buddies[i];
                        b.x = edge_x;
                        b.y = edge_y;
                        b.ladder_start = (edge_x, edge_y);
                        b.ladder_end = (out_x, ground_y);
                        b.ladder_target_host = Host::Ground;
                        b.ladder_target_x = out_x;
                        b.ladder_progress = 0.0;
                        b.ladder_cooldown = cool;
                        self.spawn_puff(edge_x, edge_y - 14.0, 4);
                        continue;
                    }
                    if host == Host::Ground {
                        let mut climb = None;
                        for w in &self.tracker.windows {
                            let Some(p) = &w.pile else { continue };
                            if p.width < 90.0 {
                                continue;
                            }
                            let left_edge = p.min_x;
                            let right_edge = p.min_x + p.width;
                            let near_left_out =
                                bx <= left_edge && bx >= left_edge - 24.0 && dir > 0.0;
                            let near_right_out =
                                bx >= right_edge && bx <= right_edge + 24.0 && dir < 0.0;
                            if !(near_left_out || near_right_out) {
                                continue;
                            }
                            let end_x = if near_left_out {
                                left_edge + 12.0
                            } else {
                                right_edge - 12.0
                            };
                            let end_y = p.top_y - p.height_at(end_x);
                            if end_y > by - 40.0 {
                                continue;
                            }
                            climb = Some((
                                Host::Window(w.hwnd.0 as isize),
                                end_x,
                                end_y,
                            ));
                            break;
                        }
                        if let Some((target_host, end_x, end_y)) = climb {
                            if self.festive_rng.unit() < dt * 1.5 {
                                let cool = self.festive_rng.range(6.0, 11.0);
                                let b = &mut self.buddies[i];
                                b.ladder_start = (bx, by);
                                b.ladder_end = (end_x, end_y);
                                b.ladder_target_host = target_host;
                                b.ladder_target_x = end_x;
                                b.ladder_progress = 0.0;
                                b.ladder_cooldown = cool;
                                self.spawn_puff(bx, by - 14.0, 4);
                                continue;
                            }
                        }
                    }
                }
            }

            // Recompute standing height after movement.
            {
                let b = &mut self.buddies[i];
                if let Some(p) = self.tracker.pile(b.host) {
                    let min_x = p.min_x;
                    let width_p = p.width;
                    if matches!(b.host, Host::Window(_)) {
                        b.x = b.x.clamp(min_x + 22.0, min_x + width_p - 22.0);
                    } else {
                        b.x = b.x.clamp(26.0, self.width - 26.0);
                    }
                    b.y = p.top_y - p.height_at(b.x);
                }
            }
        }
        // Projectile collisions with trees, snowmen, and other buddies.
        let shots: Vec<(u32, f32, f32, f32, i16)> = self
            .balls
            .list
            .iter()
            .filter(|b| b.shooter && b.falling && !b.dead)
            .map(|b| (b.id, b.x, b.y, b.r, b.shooter_idx))
            .collect();
        for (id, x, y, r, shooter_idx) in shots {
            let mut hit = false;
            if self.config.trees_enabled {
                let mut near = None;
                for (ti, t) in self.trees.iter().enumerate() {
                    if !t.falling
                        && (x - t.x).abs() < 30.0 * t.scale
                        && y > t.y - 92.0 * t.scale
                        && y < t.y + 10.0
                    {
                        near = Some(ti);
                        break;
                    }
                }
                if let Some(ti) = near {
                    self.trigger_tree_tap(ti);
                    self.spawn_puff(x, y, 6);
                    self.balls.remove(id);
                    hit = true;
                }
            }
            if !hit {
                let mut sm_idx = None;
                for (i, o) in self.balls.list.iter().enumerate() {
                    if o.decor != 0
                        && !o.falling
                        && !o.dead
                        && (x - o.x).hypot(y - o.y) < o.r + r + 5.0
                    {
                        sm_idx = Some(i);
                        break;
                    }
                }
                if let Some(mut idx) = sm_idx {
                    // Collect the full stack belonging to the hit snowman.
                    let mut root = self.balls.list[idx].id;
                    while let Some(below) = self.balls.list[idx].below {
                        root = below;
                        if let Some(j) = self.balls.list.iter().position(|b| b.id == below) {
                            idx = j;
                        } else {
                            break;
                        }
                    }
                    let mut stack_ids = vec![root];
                    let mut cur = root;
                    while let Some(next) =
                        self.balls.list.iter().find(|b| b.below == Some(cur)).map(|b| b.id)
                    {
                        stack_ids.push(next);
                        cur = next;
                        if stack_ids.len() > 6 {
                            break;
                        }
                    }
                    for sid in stack_ids {
                        let vx = self.festive_rng.range(-120.0, 120.0);
                        let vy = -self.festive_rng.range(90.0, 210.0);
                        if let Some(o) = self.balls.list.iter_mut().find(|b| b.id == sid) {
                            o.decor = 0;
                            o.falling = true;
                            o.below = None;
                            o.dragging = false;
                            o.vx = vx;
                            o.vy = vy;
                            o.drop_start_y = o.y;
                            o.burst_on_land = true;
                        }
                    }
                    self.spawn_puff(x, y, 8);
                    self.balls.remove(id);
                    hit = true;
                }
            }
            if !hit {
                let mut hit_buddy = None;
                for (j, b) in self.buddies.iter().enumerate() {
                    if j as i16 != shooter_idx
                        && !b.falling
                        && !b.dragging
                        && b.wall_side == 0
                        && self.time - b.last_shot_t > 0.7
                        && (x - b.x).abs() < 22.0
                        && (y - (b.y - 18.0)).abs() < 26.0
                    {
                        hit_buddy = Some(j);
                        break;
                    }
                }
                if let Some(j) = hit_buddy {
                    {
                        let b = &mut self.buddies[j];
                        b.falling = true;
                        b.walking = false;
                        b.use_chute = false;
                        b.chute = 0.0;
                        b.vx = 0.0;
                        b.vy = -200.0;
                        b.jelly = 0.45;
                    }
                    let (bx, by) = (self.buddies[j].x, self.buddies[j].y);
                    self.spawn_puff(bx, by - 30.0, 8);
                    self.balls.remove(id);
                }
            }
        }
    }

    fn draw_plow(&self) {
        if self.plows.is_empty() {
            return;
        }
        let base_sc = (self.height / 1080.0).clamp(0.8, 2.0) * 1.1;
        unsafe {
            for p in &self.plows {
                let base_y = if p.falling {
                    p.y
                } else {
                    self.tracker
                        .pile(p.host)
                        .map(|q| q.top_y)
                        .unwrap_or(p.y)
                        - 2.0
                };
                let sc = base_sc * p.scale;
                let (sn, cs) = p.rot.sin_cos();
                let transform = Matrix3x2 {
                    m11: cs * p.dir * sc,
                    m12: sn * p.dir * sc,
                    m21: -sn * sc,
                    m22: cs * sc,
                    m31: p.x,
                    m32: base_y,
                };
                let _ = self.ctx.SetTransform(&transform);
                if p.wave_mass > 0.6 && !p.falling {
                    let wave = D2D1_ELLIPSE {
                        point: Vector2 { x: 22.0, y: -4.0 },
                        radiusX: 12.0 + p.wave_mass * 0.25,
                        radiusY: (p.wave_mass * 0.65).clamp(2.5, 16.0),
                    };
                    let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &wave, &self.snow_brush);
                }
                let sprite = self
                    .plow_sprites
                    .get(p.style as usize % self.plow_sprites.len().max(1));
                if let Some(sprite) = sprite {
                    let size = sprite.GetSize();
                    let w = 45.0;
                    let h = w * size.height / size.width;
                    let dst = D2D_RECT_F {
                        left: -w * 0.5,
                        top: -h,
                        right: w * 0.5,
                        bottom: 0.0,
                    };
                    let _ = self.ctx.DrawBitmap(
                        sprite,
                        Some(&dst),
                        1.0,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }
            }
            let _ = self.ctx.SetTransform(&Matrix3x2::identity());
        }
    }

    fn draw_buddies(&self) {
        let sc = (self.height / 1080.0).clamp(0.8, 2.0) * 1.3;
        unsafe {
            let _ = self.ctx.SetTransform(&Matrix3x2::identity());
            for b in &self.buddies {
                if b.ladder_progress >= 0.0 {
                    let (sx, sy) = b.ladder_start;
                    let (ex, ey) = b.ladder_end;
                    let dx = ex - sx;
                    let dy = ey - sy;
                    let len = dx.hypot(dy).max(24.0);
                    let nx = -dy / len;
                    let ny = dx / len;
                    let half = 7.2;
                    for side in [-1.0f32, 1.0] {
                        let _ = ID2D1RenderTarget::DrawLine(
                            &self.ctx,
                            Vector2 {
                                x: sx + nx * half * side,
                                y: sy + ny * half * side,
                            },
                            Vector2 {
                                x: ex + nx * half * side,
                                y: ey + ny * half * side,
                            },
                            &self.trunk_brush,
                            2.0,
                            None,
                        );
                    }
                    let rungs = (len / 13.0).floor().max(4.0) as i32;
                    for k in 1..rungs {
                        let f = k as f32 / rungs as f32;
                        let cx = sx + dx * f;
                        let cy = sy + dy * f;
                        let _ = ID2D1RenderTarget::DrawLine(
                            &self.ctx,
                            Vector2 {
                                x: cx + nx * (half - 0.5),
                                y: cy + ny * (half - 0.5),
                            },
                            Vector2 {
                                x: cx - nx * (half - 0.5),
                                y: cy - ny * (half - 0.5),
                            },
                            &self.ribbon_brush,
                            1.6,
                            None,
                        );
                    }
                    self.fill_circle(sx, sy, 2.2, &self.red_brush);
                    self.fill_circle(ex, ey, 2.2, &self.red_brush);
                }
            }
            for b in &self.buddies {
                let bob = if b.walking && !b.falling && b.wall_side == 0 && b.ladder_progress < 0.0 {
                    b.phase.sin().abs() * 2.0 * sc
                } else {
                    0.0
                };
                let spd = (b.drag_vel.0 * b.drag_vel.0 + b.drag_vel.1 * b.drag_vel.1).sqrt();
                let stretch = (spd / 1500.0).min(0.30);
                let wob = (self.time * 26.0).sin()
                    * 0.11
                    * ((b.jelly * 2.2 + stretch * 2.5).min(1.0));
                let (sx, sy) = if b.dragging {
                    let sx = (if b.drag_vel.0.abs() > b.drag_vel.1.abs() {
                        1.0 + stretch
                    } else {
                        1.0 - stretch * 0.6
                    }) + wob;
                    (sx, 1.0 / sx.clamp(0.74, 1.36))
                } else if b.jelly > 0.0 {
                    let damp = (b.jelly / 0.60).min(1.0);
                    let w2 = (self.time * 30.0).sin() * 0.18 * damp;
                    (1.0 + w2, 1.0 - w2 * 0.85)
                } else {
                    (1.0, 1.0)
                };
                let tilt = if b.wall_side < 0 {
                    std::f32::consts::FRAC_PI_2
                } else if b.wall_side > 0 {
                    -std::f32::consts::FRAC_PI_2
                } else if b.dragging {
                    (-b.drag_vel.0 * 0.00055).clamp(-0.40, 0.40)
                } else {
                    0.0
                };
                let (sn, cs) = tilt.sin_cos();
                let sc_x = b.dir * sc * sx;
                let sc_y = sc * sy;
                let transform = Matrix3x2 {
                    m11: cs * sc_x,
                    m12: sn * sc_x,
                    m21: -sn * sc_y,
                    m22: cs * sc_y,
                    m31: b.x,
                    m32: b.y - bob,
                };
                let _ = self.ctx.SetTransform(&transform);
                let row = (b.kind & 3) as f32;
                let frame = if b.ladder_progress >= 0.0
                    || (b.walking && !b.falling && !b.dragging && b.wall_side == 0)
                {
                    ((b.phase / std::f32::consts::TAU) * 4.0).floor() as i64
                } else {
                    0
                };
                let col = frame.rem_euclid(4) as f32;
                let src = D2D_RECT_F {
                    left: col * BUDDY_SHEET_CELL,
                    top: row * BUDDY_SHEET_CELL,
                    right: (col + 1.0) * BUDDY_SHEET_CELL,
                    bottom: (row + 1.0) * BUDDY_SHEET_CELL,
                };
                let s = 40.0 * BUDDY_SHEET_CELL / 136.0;
                let dst = D2D_RECT_F {
                    left: -s * 0.5,
                    top: -s * 173.0 / BUDDY_SHEET_CELL,
                    right: s * 0.5,
                    bottom: s * 19.0 / BUDDY_SHEET_CELL,
                };
                self.ctx.DrawBitmap(
                    &self.buddy_sheet,
                    Some(&dst),
                    1.0,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    Some(&src),
                    None,
                );

                if b.falling && b.use_chute && b.chute > 0.16 {
                    let open = ((b.chute - 0.16) / 0.16).clamp(0.15, 1.0);
                    let angle = (b.vx * 0.0015 + (self.time * 1.7 + b.phase).sin() * 0.06)
                        .clamp(-0.22, 0.22);
                    let (csn, ccs) = angle.sin_cos();
                    let chute_transform = Matrix3x2 {
                        m11: ccs * sc,
                        m12: csn * sc,
                        m21: -csn * sc,
                        m22: ccs * sc,
                        m31: b.x,
                        m32: b.y - bob,
                    };
                    let _ = self.ctx.SetTransform(&chute_transform);
                    for side in [-1.0f32, 1.0] {
                        let _ = ID2D1RenderTarget::DrawLine(
                            &self.ctx,
                            Vector2 {
                                x: 13.0 * side * open,
                                y: -46.0,
                            },
                            Vector2 {
                                x: 4.0 * side,
                                y: -30.0,
                            },
                            &self.ink_brush,
                            0.7,
                            None,
                        );
                    }
                    for i in 0..5 {
                        let u = i as f32 / 4.0;
                        let cx = (-15.0 + 30.0 * u) * open;
                        let cy = -47.0 - (std::f32::consts::PI * u).sin() * 5.0 * open;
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
                        let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &canopy, brush);
                    }
                    self.fill_circle(0.0, -52.0 * open, 1.8 * open, &self.ribbon_brush);
                }
            }
            let identity = Matrix3x2::identity();
            let _ = self.ctx.SetTransform(&identity);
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
            // Sparkle trail behind the sleigh.
            for i in 0..3 {
                let sx = x - s.dir * (45.0 + i as f32 * 14.0) * sc;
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

            let size = self.santa_sprite.GetSize();
            let w = 150.0 * sc;
            let h = w * size.height / size.width;
            // `x` is the sleigh body; most of the sprite is the reindeer
            // trailing off to the right. A little bob and tilt sells the
            // flight without needing extra frames.
            let left = x - w * 0.27;
            let top = y - h * 0.52;
            let bob = (self.time * 2.4).sin() * 2.0 * sc;
            let angle = (self.time * 1.7).sin() * 0.025;
            let (sn, cs) = angle.sin_cos();
            let transform = Matrix3x2 {
                m11: cs * s.dir,
                m12: sn * s.dir,
                m21: -sn,
                m22: cs,
                m31: left + w * 0.5,
                m32: top + h * 0.5 + bob,
            };
            let _ = self.ctx.SetTransform(&transform);
            let local = D2D_RECT_F {
                left: -w * 0.5,
                top: -h * 0.5,
                right: w * 0.5,
                bottom: h * 0.5,
            };
            self.ctx.DrawBitmap(
                &self.santa_sprite,
                Some(&local),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            let _ = self.ctx.SetTransform(&Matrix3x2::identity());
        }
    }

    fn draw_gifts(&self) {
        let sc = (self.height / 1080.0).clamp(0.8, 2.0);
        unsafe {
            for g in &self.gifts {
                let w = 7.0 * sc;
                let h = 6.0 * sc;
                let alpha = if g.rest {
                    ((GIFT_REST_LIFETIME - g.rest_age) / GIFT_FADE_SECS).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let (sn, cs) = g.rot.sin_cos();
                let transform = Matrix3x2 {
                    m11: cs,
                    m12: sn,
                    m21: -sn,
                    m22: cs,
                    m31: g.x,
                    m32: g.y,
                };
                let _ = self.ctx.SetTransform(&transform);
                let rect = D2D_RECT_F {
                    left: -w * 0.5,
                    top: -h * 0.5,
                    right: w * 0.5,
                    bottom: h * 0.5,
                };
                let brush = if g.red || g.style % 2 == 0 {
                    &self.gift_red_brush
                } else {
                    &self.gift_green_brush
                };
                let _ = brush.SetOpacity(alpha);
                let _ = self.ribbon_brush.SetOpacity(alpha);
                let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &rect, brush);
                let ribbon = D2D_RECT_F {
                    left: -0.9 * sc,
                    top: -h * 0.5,
                    right: 0.9 * sc,
                    bottom: h * 0.5,
                };
                let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &ribbon, &self.ribbon_brush);
                let ribbon_h = D2D_RECT_F {
                    left: -w * 0.5,
                    top: -0.8 * sc,
                    right: w * 0.5,
                    bottom: 0.8 * sc,
                };
                let _ = ID2D1RenderTarget::FillRectangle(&self.ctx, &ribbon_h, &self.ribbon_brush);
            }
            let _ = self.ctx.SetTransform(&Matrix3x2::identity());
            let _ = self.gift_red_brush.SetOpacity(1.0);
            let _ = self.gift_green_brush.SetOpacity(1.0);
            let _ = self.ribbon_brush.SetOpacity(1.0);
        }
    }

    fn draw_prizes(&self) {
        if self.prizes.is_empty() {
            return;
        }
        let sc = (self.height / 1080.0).clamp(0.8, 2.0);
        unsafe {
            for p in &self.prizes {
                let t = (p.age / 1.6).clamp(0.0, 1.0);
                let rise = 42.0 * (1.0 - (1.0 - t.min(0.55) / 0.55).powi(2));
                let y = p.y - rise * sc;
                let alpha = if t > 0.55 {
                    ((1.0 - t) / 0.45).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let r = 6.0 * sc;
                let e = D2D1_ELLIPSE {
                    point: Vector2 { x: p.x, y },
                    radiusX: r,
                    radiusY: r,
                };
                let _ = self.glow_brushes[1].SetOpacity(0.35 * alpha);
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &e, &self.glow_brushes[1]);
                let brush = match p.kind % 4 {
                    0 => &self.star_brush,
                    1 => &self.gift_red_brush,
                    2 => &self.ribbon_brush,
                    _ => &self.gift_green_brush,
                };
                let _ = brush.SetOpacity(alpha);
                let dot = D2D1_ELLIPSE {
                    point: Vector2 { x: p.x, y },
                    radiusX: 4.2 * sc,
                    radiusY: 4.2 * sc,
                };
                let _ = ID2D1RenderTarget::FillEllipse(&self.ctx, &dot, brush);
            }
            let _ = self.star_brush.SetOpacity(1.0);
            let _ = self.gift_red_brush.SetOpacity(1.0);
            let _ = self.gift_green_brush.SetOpacity(1.0);
            let _ = self.ribbon_brush.SetOpacity(1.0);
            let _ = self.glow_brushes[1].SetOpacity(0.22);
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
                    let freq = 1.2 + self.config.garland_twinkle * 7.8;
                    let s = 0.5 + 0.5 * (t * freq + phase).sin();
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

fn build_pile_geometry(
    factory: &ID2D1Factory1,
    p: &Pile,
) -> Result<(ID2D1PathGeometry, Option<ID2D1PathGeometry>)> {
    unsafe {
        let body: ID2D1PathGeometry = factory.CreatePathGeometry()?.cast()?;
        {
            let sink = body.Open()?;
            sink.BeginFigure(
                Vector2 {
                    x: p.min_x,
                    y: p.top_y,
                },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            for i in 0..p.heights.len() {
                let vis = p.visible.get(i).copied().unwrap_or(true);
                let h = if vis { p.heights[i] } else { 0.0 };
                sink.AddLine(Vector2 {
                    x: p.min_x + (i as f32 + 0.5) * COL_W,
                    y: p.top_y - h,
                });
            }
            sink.AddLine(Vector2 {
                x: p.min_x + p.width,
                y: p.top_y,
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }

        let has_rim = p
            .heights
            .iter()
            .enumerate()
            .any(|(i, h)| *h > 0.6 && p.visible.get(i).copied().unwrap_or(true));
        let rim = if has_rim {
            let geom: ID2D1PathGeometry = factory.CreatePathGeometry()?.cast()?;
            {
                let sink = geom.Open()?;
                let mut open = false;
                for i in 0..p.heights.len() {
                    let vis = p.visible.get(i).copied().unwrap_or(true);
                    let h = p.heights[i];
                    if vis && h > 0.6 {
                        let pt = Vector2 {
                            x: p.min_x + (i as f32 + 0.5) * COL_W,
                            y: p.top_y - h,
                        };
                        if open {
                            sink.AddLine(pt);
                        } else {
                            sink.BeginFigure(pt, D2D1_FIGURE_BEGIN_HOLLOW);
                            open = true;
                        }
                    } else if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        open = false;
                    }
                }
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                sink.Close()?;
            }
            Some(geom)
        } else {
            None
        };
        Ok((body, rim))
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pile_cached(
    ctx: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    cache: &mut HashMap<u64, PileGeometry>,
    body_brush: &ID2D1SolidColorBrush,
    shade_brush: &ID2D1SolidColorBrush,
    rim_brush: &ID2D1SolidColorBrush,
    scale: f32,
    p: &Pile,
) -> Result<()> {
    let total: f32 = p.heights.iter().sum();
    // A pile whose window touches the top edge has all its snow above the
    // screen; drawing it would leave only an antialiased line along the top.
    if total < 0.5 || p.top_y <= 1.5 * scale {
        return Ok(());
    }
    let stale = cache.get(&p.id).map_or(true, |c| c.rev != p.rev);
    if stale {
        let (body, rim) = build_pile_geometry(factory, p)?;
        cache.insert(
            p.id,
            PileGeometry {
                rev: p.rev,
                body,
                rim,
            },
        );
    }
    let Some(cached) = cache.get(&p.id) else {
        return Ok(());
    };
    unsafe {
        // Moonlit blue shadow peek underneath the body, then the warm snow
        // body, then an additive golden rim along the lit top edge.
        let shade = Matrix3x2 {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            m31: 0.0,
            m32: 1.5 * scale,
        };
        let _ = ctx.SetTransform(&shade);
        let _ = ID2D1RenderTarget::FillGeometry(ctx, &cached.body, shade_brush, None);
        let _ = ctx.SetTransform(&Matrix3x2::identity());
        let _ = ID2D1RenderTarget::FillGeometry(ctx, &cached.body, body_brush, None);
        if let Some(rim) = &cached.rim {
            let _ = ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_ADD);
            let _ = ID2D1RenderTarget::DrawGeometry(ctx, rim, rim_brush, 2.2 * scale, None);
            let _ = ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }
    Ok(())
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

/// Decode an embedded PNG through WIC into a premultiplied D2D bitmap.
fn load_png_bitmap(ctx: &ID2D1DeviceContext, png: &[u8]) -> Result<ID2D1Bitmap1> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
        IWICPalette, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnLoad,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(
            &CLSID_WICImagingFactory,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        )?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(png)?;
        let decoder =
            factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?;
        let frame = decoder.GetFrame(0)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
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
        ctx.CreateBitmapFromWicBitmap(&converter, Some(&props))
    }
}

fn load_png_rgba(ctx: &ID2D1DeviceContext, png: &[u8]) -> Result<(Vec<u8>, u32, u32)> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource,
        IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnLoad,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    unsafe {
        let _ = ctx;
        let factory: IWICImagingFactory = CoCreateInstance(
            &CLSID_WICImagingFactory,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        )?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(png)?;
        let decoder =
            factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?;
        let frame = decoder.GetFrame(0)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let source: IWICBitmapSource = converter.cast()?;
        let mut w = 0u32;
        let mut h = 0u32;
        source.GetSize(&mut w, &mut h)?;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        source.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        Ok((pixels, w, h))
    }
}

fn create_bgra_bitmap(
    ctx: &ID2D1DeviceContext,
    pixels: &[u8],
    w: u32,
    h: u32,
) -> Result<ID2D1Bitmap1> {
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
            D2D_SIZE_U { width: w, height: h },
            Some(pixels.as_ptr() as *const _),
            w * 4,
            &props,
        )
    }
}

/// Recolor the saturated yellow paint of the plow sprite, keeping its shading.
fn recolor_plow(pixels: &[u8], style: u8) -> Vec<u8> {
    let mut out = pixels.to_vec();
    if style == 0 {
        return out;
    }
    for px in out.chunks_exact_mut(4) {
        let a = px[3] as f32 / 255.0;
        if a <= 0.01 {
            continue;
        }
        let b = px[0] as f32 / 255.0 / a;
        let g = px[1] as f32 / 255.0 / a;
        let r = px[2] as f32 / 255.0 / a;
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
        if sat < 0.28 || mx < 0.25 {
            continue;
        }
        let (nr, ng, nb) = match style {
            1 => (mx, mx * 0.22, mx * 0.20),       // 圣诞红
            2 => (mx, mx * 0.58, mx * 0.30),       // 姜饼糖
            _ => (mx * 0.45, mx * 0.78, mx),       // 冰晶雪
        };
        px[0] = (nb.clamp(0.0, 1.0) * a * 255.0) as u8;
        px[1] = (ng.clamp(0.0, 1.0) * a * 255.0) as u8;
        px[2] = (nr.clamp(0.0, 1.0) * a * 255.0) as u8;
    }
    out
}

fn make_plow_sprites(ctx: &ID2D1DeviceContext, png: &[u8]) -> Result<Vec<ID2D1Bitmap1>> {
    let (pixels, w, h) = load_png_rgba(ctx, png)?;
    let mut out = Vec::with_capacity(4);
    for style in 0..4u8 {
        let buf = recolor_plow(&pixels, style);
        out.push(create_bgra_bitmap(ctx, &buf, w, h)?);
    }
    Ok(out)
}

/// Shaded snowball sprite (premultiplied BGRA), light from the top-left.
fn make_radial_sprite(
    ctx: &ID2D1DeviceContext,
    size: usize,
    stops: &[(f32, f32, f32, f32, f32)],
) -> Result<ID2D1Bitmap1> {
    let mut pixels = vec![0u8; size * size * 4];
    let c = (size as f32 - 1.0) * 0.5;
    let radius = size as f32 * 0.5;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let t = ((dx * dx + dy * dy).sqrt() / radius).clamp(0.0, 1.0);
            if t >= 1.0 {
                continue;
            }
            let (mut sr, mut sg, mut sb, mut sa) =
                (stops[0].1, stops[0].2, stops[0].3, stops[0].4);
            for w in stops.windows(2) {
                let (t0, r0, g0, b0, a0) = w[0];
                let (t1, r1, g1, b1, a1) = w[1];
                if t >= t0 && t <= t1 {
                    let p = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
                    sr = r0 + (r1 - r0) * p;
                    sg = g0 + (g1 - g0) * p;
                    sb = b0 + (b1 - b0) * p;
                    sa = a0 + (a1 - a0) * p;
                    break;
                }
            }
            let a = sa.clamp(0.0, 1.0);
            let i = (y * size + x) * 4;
            pixels[i] = (sb.clamp(0.0, 1.0) * a * 255.0) as u8;
            pixels[i + 1] = (sg.clamp(0.0, 1.0) * a * 255.0) as u8;
            pixels[i + 2] = (sr.clamp(0.0, 1.0) * a * 255.0) as u8;
            pixels[i + 3] = (a * 255.0) as u8;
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
                width: size as u32,
                height: size as u32,
            },
            Some(pixels.as_ptr() as *const _),
            (size * 4) as u32,
            &props,
        )
    }
}

/// Warm-white soft grain with a faint candle-gold halo.
fn make_soft_flake_sprite(ctx: &ID2D1DeviceContext) -> Result<ID2D1Bitmap1> {
    make_radial_sprite(
        ctx,
        64,
        &[
            (0.0, 1.00, 0.99, 0.95, 1.0),
            (0.32, 1.00, 0.96, 0.86, 0.72),
            (0.62, 1.00, 0.84, 0.52, 0.22),
            (1.0, 1.00, 0.80, 0.45, 0.0),
        ],
    )
}

/// Warm-gold flash drawn additively when a crystal flake lands.
fn make_glint_sprite(ctx: &ID2D1DeviceContext) -> Result<ID2D1Bitmap1> {
    make_radial_sprite(
        ctx,
        48,
        &[
            (0.0, 1.0, 0.90, 0.62, 0.95),
            (0.35, 1.0, 0.78, 0.38, 0.45),
            (1.0, 1.0, 0.78, 0.38, 0.0),
        ],
    )
}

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
            style: 0,
            rot: 0.0,
            rot_vel: 0.0,
            bounced: false,
            host: Host::Ground,
            host_x: 0.0,
            rest_age: 0.0,
        }
    }

    #[test]
    fn plow_recolor_preserves_alpha_and_shifts_paint() {
        // premultiplied BGRA for a saturated yellow pixel (R=255,G=220,B=40,A=255)
        let px = vec![40u8, 220, 255, 255];
        let red = recolor_plow(&px, 1);
        assert!(red[2] > red[1] && red[2] > red[0], "style 1 should be red: {red:?}");
        let ice = recolor_plow(&px, 3);
        assert!(ice[0] > ice[2], "style 3 should be blue: {ice:?}");
        assert_eq!(red[3], 255);
        let gray = vec![120u8, 120, 120, 255];
        assert_eq!(recolor_plow(&gray, 1), gray, "neutral pixels stay untouched");
    }

    #[test]
    fn panel_helpers_map_slider_and_cycle_values() {
        assert!((slider_value_from_x(50.0, 0.0, 100.0, 20.0, 220.0) - 120.0).abs() < 0.01);
        assert!((slider_value_from_x(-10.0, 0.0, 100.0, 20.0, 220.0) - 20.0).abs() < 0.01);
        assert!((slider_value_from_x(150.0, 0.0, 100.0, 20.0, 220.0) - 220.0).abs() < 0.01);
        assert_eq!(cycle_buddy_count(1), 2);
        assert_eq!(cycle_buddy_count(3), 0);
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
    fn vertical_fade_shrinks_flakes_towards_the_bottom() {
        assert!((vertical_fade(0.0, 1000.0) - 1.0).abs() < 0.001);
        assert!((vertical_fade(250.0, 1000.0) - 1.0).abs() < 0.001);
        assert!((vertical_fade(1000.0, 1000.0) - 0.45).abs() < 0.001);
        let mid = vertical_fade(625.0, 1000.0);
        assert!(mid > 0.45 && mid < 1.0);
    }

    #[test]
    fn glint_animation_tracks_scale_and_fade() {
        let (s0, a0) = glint_scale_alpha(0.0);
        assert!((s0 - 0.35).abs() < 0.01);
        assert!((a0 - 0.9).abs() < 0.01);
        let (s1, a1) = glint_scale_alpha(0.18);
        assert!((s1 - 1.15).abs() < 0.02);
        assert!((a1 - 0.75).abs() < 0.02);
        let (s2, a2) = glint_scale_alpha(0.68);
        assert!((s2 - 0.6).abs() < 0.02);
        assert!(a2 < 0.01);
    }

    #[test]
    fn glint_list_is_capped_at_24() {
        let mut glints: Vec<Glint> = Vec::new();
        for i in 0..40 {
            spawn_glint_into(&mut glints, i as f32, 0.0);
        }
        assert_eq!(glints.len(), 24);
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
