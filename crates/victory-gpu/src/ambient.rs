//! A stand-in for the indirect light the title traces rays for.
//!
//! With the ray-tracing structure builder off (`crate::pipeline::builder_runs`)
//! the title's rays find nothing. Its program that resolves the diffuse light
//! of its screen probes (`CS_ScreenProbes_TemporalResolve_*`) then leaves the
//! sky's light outdoors, nothing indoors (walls are black where no lamp or
//! sun reaches) and, in blocks of the picture's tiles, what the probes'
//! memory held. Right after that program the light is raised to an estimate
//! and bounded by a multiple of it.
//!
//! That a stand-in can be put there, and in which of the program's images,
//! is beloooo's find (VIctory-Belobug-AMD, 06031237, 4f45ab88, cd9f78ce,
//! GPL-3.0-or-later), which puts a constant there, shaded in creases from the
//! scene's depth. The estimate here is worked out from the frame instead, so
//! it follows the hour, the room and its lamps by itself: the light the
//! visible surfaces send out (the title keeps it for its own screen traces:
//! `CS_CacheScreenSpaceRadiance`, the frame before) is averaged in 64x36
//! cells, and every point gets the mean of the cells weighted by the share of
//! its surroundings they cover, as a directional value (first-order harmonics
//! at 160x90 points, taken between them by depth).
//!
//! What it assumes: what is not on screen sends out what is (with a slow
//! mean of the last seconds, so that turning into a dark corner is not black
//! at once). No occlusion but the creases'.
//!
//! `VICTORY_AMBIENT`:
//! - unset or `0`/`off`: the title's own output.
//! - a number: that share of the estimate (1: all of it).
//! - `constant:<level>`: the constant, as beloooo's fork has it.
//!
//! `VICTORY_AMBIENT_SHADE=<strength>,<radius in metres>` sets the creases.
//!
//! The air of a room is lit by the same probes: without rays they hold the
//! sky's light indoors too, a brown veil at sunset. `VICTORY_AMBIENT_AIR`
//! bounds what the air scatters by a multiple of the light around.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use crate::host::{HostList, host};
use crate::object::This;

/// Programs of the title the stand-in follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    /// Resolves the diffuse light.
    Resolve,
    /// Keeps the light visible surfaces send out.
    Radiance,
    /// Adds the lamps' light to what the air scatters (the last program
    /// that writes that volume before it is summed up along the view).
    Air,
    /// Writes the title's reflections for the last time in a frame
    /// (`CS_UpdateHistory`): without rays they hold unoccluded sky light on
    /// glossy indoor surfaces (floors, counters, glass), so we cap them to
    /// a multiple of the live room radiance (after Belobug `44dcd43`).
    Reflect,
}

/// Whether a pixel shader draws the sky dome the title reflects
/// (`ps_sky_paraboloid_reflection`, Belobug `e48eb83`).
pub(crate) fn is_sky(container: &[u8]) -> bool {
    const NAME: &[u8] = b"ps_sky_paraboloid_reflection";
    container.windows(NAME.len()).any(|w| w == NAME)
}

/// The sky dome (`128x128`, `R16G16B16A16_FLOAT`) last drawn by
/// `ps_sky_paraboloid_reflection`, held by `Arc` so the title releasing its
/// object cannot free the host copy while a list still reads it.
static SKY_IMAGE: Mutex<Option<Arc<crate::resource::HostTexture>>> = Mutex::new(None);

/// Returns the latest held sky dome texture (`128x128`, `R16G16B16A16_FLOAT`)
/// so `draw.rs` can bind an SRV in the title's already-bound descriptor heap
/// without calling `SetDescriptorHeaps` (avoiding a full GPU pipeline flush).
pub(crate) fn sky_texture() -> Option<Arc<crate::resource::HostTexture>> {
    SKY_IMAGE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Records the host copy of the sky dome render target (ignoring the second
/// `R11G11B10_FLOAT` sky pass so the ambient curve never flickers between them).
pub(crate) fn sky_drawn(image: usize) {
    let Some(copy) = crate::resource::host_copy(image as This) else {
        return;
    };
    // SAFETY: a live resource.
    let d = unsafe { copy.texture.GetDesc() };
    if d.Format != DXGI_FORMAT_R16G16B16A16_FLOAT || d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D {
        return;
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::info!(
            width = d.Width,
            height = d.Height,
            slices = d.DepthOrArraySize,
            "ambient stand-in following sky dome (ps_sky_paraboloid_reflection)"
        );
    });
    let mut held = SKY_IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    if !held.as_ref().is_some_and(|h| Arc::ptr_eq(h, &copy)) {
        *held = Some(copy);
    }
}

/// Sky-dome following curve `[gain, least, power]` (`VICTORY_AMBIENT_SKY=0`/`off`
/// disables sky anchoring; default `[0.36, 0.05, 0.4]` from Belobug `4f62c2a`).
fn sky_follow() -> Option<[f32; 3]> {
    static SET: OnceLock<Option<[f32; 3]>> = OnceLock::new();
    *SET.get_or_init(|| {
        let mut follow = [0.36f32, 0.05, 0.4];
        let Ok(set) = std::env::var("VICTORY_AMBIENT_SKY") else {
            return Some(follow);
        };
        let t = set.trim();
        if t == "off" || t == "0" {
            return None;
        }
        if !t.is_empty() && t != "1" && t != "on" {
            for (to, v) in follow.iter_mut().zip(t.split(',')) {
                if let Ok(v) = v.trim().parse::<f32>()
                    && v.is_finite()
                {
                    *to = v;
                }
            }
        }
        Some(follow)
    })
}

/// The program's part in this, by its name in the container.
pub(crate) fn role(container: &[u8]) -> Option<Role> {
    let has = |name: &[u8]| container.windows(name.len()).any(|w| w == name);
    if has(b"CS_ScreenProbes_TemporalResolve") {
        Some(Role::Resolve)
    } else if has(b"CS_CacheScreenSpaceRadiance") {
        Some(Role::Radiance)
    } else if has(b"CS_AccumulateLocalLightInscatteringVolume") {
        Some(Role::Air)
    } else if has(b"CS_UpdateHistory") {
        Some(Role::Reflect)
    } else {
        None
    }
}

/// Where the resolve writes the diffuse light (R9G9B9E5 as 32-bit integers)
/// and reads the scene's depth, and where the other writes the light of
/// visible surfaces: root parameter and place in its table, in dwords.
pub(crate) const LIGHT: (u8, u32) = (1, 176);
pub(crate) const DEPTH: (u8, u32) = (0, 464);
pub(crate) const RADIANCE: (u8, u32) = (1, 16);
/// Where the light the air scatters is.
pub(crate) const AIR: (u8, u32) = (1, 32);
/// Where `CS_UpdateHistory` writes reflections (R9G9B9E5 packed as R32_UINT at
/// `s1+48`, or the alternate slot `s1+40` when both alias the same texture).
pub(crate) const REFLECTIONS: (u8, u32) = (1, 40);
pub(crate) const REFLECTIONS_PACKED: (u8, u32) = (1, 48);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    Off,
    Estimate(f32),
    Constant(f32),
}

fn parse(set: &str) -> Set {
    let set = set.trim();
    let number = |t: &str| t.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
    match set.strip_prefix("constant:") {
        Some(level) => number(level).map_or(Set::Off, Set::Constant),
        None => number(set).map_or(Set::Off, Set::Estimate),
    }
}

fn set() -> Set {
    static SET: OnceLock<Set> = OnceLock::new();
    *SET.get_or_init(|| match std::env::var("VICTORY_AMBIENT") {
        Ok(val) => parse(&val),
        // Default on when ray tracing is off so direct launches still have full
        // directional GI + sky anchoring + volumetric air + reflection bounds.
        Err(_) => Set::Estimate(0.8),
    })
}

/// Whether the stand-in is on: set, and the title's rays find nothing.
pub(crate) fn on() -> bool {
    set() != Set::Off && !crate::pipeline::builder_runs()
}

/// The most the air scatters, as a multiple of the light around
/// (`VICTORY_AMBIENT_AIR=<multiple>`; default `2.5`, `0` leaves untouched).
fn air() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| match std::env::var("VICTORY_AMBIENT_AIR") {
        Ok(set) => set
            .trim()
            .parse()
            .ok()
            .filter(|v: &f32| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0),
        Err(_) => 2.5,
    })
}

/// Maximum reflection brightness relative to the live ambient radiance when
/// rays do not run (`VICTORY_AMBIENT_REFLECT=<multiple>`, default `0.5`; `0`
/// leaves reflections untouched).
fn reflect_cap() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| {
        let Ok(set) = std::env::var("VICTORY_AMBIENT_REFLECT") else {
            return 0.5;
        };
        set.trim()
            .parse()
            .ok()
            .filter(|v: &f32| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.5)
    })
}

/// Minimum reflection brightness relative to the ambient light when rays do not
/// run (`VICTORY_AMBIENT_REFLECT_FLOOR=<multiple>`, default `0.15`, Belobug
/// `c3bd561`: keeps outdoor water and glass from crushing pitch black).
fn reflect_floor() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| {
        let Ok(set) = std::env::var("VICTORY_AMBIENT_REFLECT_FLOOR") else {
            return 0.15;
        };
        set.trim()
            .parse()
            .ok()
            .filter(|v: &f32| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.15)
    })
}

/// Strength and radius of the creases' shade.
fn shade() -> [f32; 2] {
    static SET: OnceLock<[f32; 2]> = OnceLock::new();
    *SET.get_or_init(|| {
        let mut shade = [1.0, 0.6];
        let set = std::env::var("VICTORY_AMBIENT_SHADE").unwrap_or_default();
        for (to, v) in shade.iter_mut().zip(set.split(',')) {
            if let Ok(v) = v.trim().parse() {
                *to = v;
            }
        }
        shade
    })
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=16, b0), DescriptorTable(SRV(t0)), DescriptorTable(UAV(u0)), UAV(u1), UAV(u2)"
#define CX 64
#define CY 36
#define CELLS (CX * CY)
#define SKY_SLOT (2 * CELLS + 1)
#define PX 160
#define PY 90
cbuffer Set : register(b0) {
    float level; float constant; float strength; float radius;
    float near; float tan_y; uint width; uint height;
    float follow; float most; float air; float reflect_cap;
    float reflect_floor; float sky_gain; float sky_least; float sky_power;
};
// Cells: 0..CELLS surface radiance, CELLS slow mean, CELLS+1..2*CELLS+1 cell positions,
// SKY_SLOT (2*CELLS+1) sky dome anchor (rgb = sky-following ambient, a = 1 when valid).
RWStructuredBuffer<float4> cells : register(u1);
// Three a point: red, green and blue, each a mean and a direction.
RWStructuredBuffer<float4> points : register(u2);
static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

#ifdef SKY
Texture2DArray<float4> sky : register(t0);
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void sample_sky() {
    uint sw, sh, slices;
    sky.GetDimensions(sw, sh, slices);
    if (sw == 0 || sh == 0 || sky_gain <= 0.0) {
        cells[SKY_SLOT] = float4(0.0, 0.0, 0.0, 0.0);
        return;
    }
    float3 sum = 0.0;
    const int N = 8;
    for (int y = 0; y < N; y++) {
        for (int x = 0; x < N; x++) {
            float3 there = sky.Load(int4((x * 2 + 1) * sw / (N * 2), (y * 2 + 1) * sh / (N * 2), 0, 0)).rgb;
            if (any(isnan(there)) || any(isinf(there))) there = 0.0;
            sum += clamp(there, 0.0, 8.0);
        }
    }
    float3 mean = sum / (N * N);
    float m = dot(mean, LUMA);
    const float3 NIGHT = float3(0.6, 0.75, 1.0);
    float3 hue = lerp(NIGHT, lerp(float3(1.0, 1.0, 1.0), mean / max(m, 1e-6), 0.5), saturate(m / 0.05));
    float3 sky_light = hue * (sky_gain * pow(max(m, 0.0), sky_power) + sky_least);
    cells[SKY_SLOT] = float4(sky_light, 1.0);
}
#endif

#if defined(PLACE) || defined(GATHER) || defined(RAISE)
Texture2D<float> depth : register(t0);
// The point seen at a texel, in metres from the eye (x right, y up, z away).
float3 seen(int2 p, float2 size) {
    float d = depth.Load(int3(clamp(p, int2(0, 0), int2(size) - 1), 0));
    float z = min(near / max(d, 1e-7), 1000.0);
    float2 ndc = (float2(p) + 0.5) / size * 2.0 - 1.0;
    return float3(ndc.x * tan_y * size.x / size.y * z, -ndc.y * tan_y * z, z);
}
#endif

#ifdef KEEP
RWTexture2D<float3> radiance : register(u0);
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void keep(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    radiance.GetDimensions(w, h);
    float3 sum = 0;
    for (uint y = 0; y < 5; y++) for (uint x = 0; x < 5; x++) {
        uint2 p = uint2((float2(at.xy) + (float2(x, y) + 0.5) / 5.0) * float2(w, h) / float2(CX, CY));
        float3 c = max(radiance[p], 0.0);
        c = any(isnan(c)) || any(isinf(c)) ? 0.0 : c;
        // Lamps and glints count, but not for everything.
        sum += c / max(1.0, dot(c, LUMA) / 20.0);
    }
    cells[at.y * CX + at.x] = float4(sum / 25.0, 1.0);
}
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void mean() {
    float3 sum = 0;
    for (uint i = 0; i < CELLS; i++) sum += cells[i].rgb;
    float4 was = cells[CELLS];
    float3 now = sum / CELLS;
    cells[CELLS] = float4(was.a > 0.0 ? lerp(was.rgb, now, follow) : now, 1.0);
}
#endif

#ifdef PLACE
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void place(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(CX, CY)), size);
    cells[CELLS + 1 + at.y * CX + at.x] = float4(p, p.z * p.z);
}
#endif

#ifdef GATHER
[RootSignature(RS)]
[numthreads(8, 2, 1)]
void gather(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(PX, PY)), size);
    float r2 = 0.25 + 0.0025 * p.z * p.z;
    float whole = 0;
    float3 toward = 0, light = 0, red = 0, green = 0, blue = 0;
    for (uint i = 0; i < CELLS; i++) {
        float4 c = cells[CELLS + 1 + i];
        float3 L = cells[i].rgb;
        float3 d = c.xyz - p;
        float dd = dot(d, d);
        float w = c.w / (dd + r2);
        float3 dir = d / sqrt(dd + 0.25 * r2);
        whole += w;
        toward += w * dir;
        light += w * L;
        red += w * L.r * dir;
        green += w * L.g * dir;
        blue += w * L.b * dir;
    }
    whole = max(whole, 1e-6);
    light /= whole;
    toward /= whole;
    uint at0 = (at.y * PX + at.x) * 3;
    points[at0] = float4(red / whole - light.r * toward, light.r);
    points[at0 + 1] = float4(green / whole - light.g * toward, light.g);
    points[at0 + 2] = float4(blue / whole - light.b * toward, light.b);
}
#endif

#ifdef AIR
RWTexture3D<float3> scattered : register(u0);
// No more than a multiple of the light around: of the room as the last
// seconds showed it, and of the surface seen in this direction (towards a
// window the air outside may be as bright as the sky is).
[RootSignature(RS)]
[numthreads(8, 8, 2)]
void clear_air(uint3 at : SV_DispatchThreadID) {
    uint w, h, d;
    scattered.GetDimensions(w, h, d);
    if (at.x >= w || at.y >= h || at.z >= d) return;
    uint2 q = min(uint2((float2(at.xy) + 0.5) / float2(w, h) * float2(PX, PY)), uint2(PX - 1, PY - 1));
    uint at0 = (q.y * PX + q.x) * 3;
    float3 seen_there = float3(points[at0].w, points[at0 + 1].w, points[at0 + 2].w);
    float far = float(at.z) / float(d);
    float cap = air * lerp(dot(cells[CELLS].rgb, LUMA), dot(seen_there, LUMA), far);
    float3 c = scattered[at];
    if (any(isnan(c)) || any(isinf(c))) c = 0.0;
    c = max(c, 0.0);
    float has = dot(c, LUMA);
    if (has > cap) scattered[at] = c * (cap / has);
}
#endif

#if defined(RAISE) || defined(REFLECT)
RWTexture2D<uint> light : register(u0);
float3 unpack(uint v) {
    return float3(v & 511, (v >> 9) & 511, (v >> 18) & 511) * exp2(float(v >> 27) - 24.0);
}
uint pack(float3 c) {
    if (any(isnan(c)) || any(isinf(c))) c = 0.0;
    c = clamp(c, 0.0, 65408.0);
    float top = max(c.r, max(c.g, c.b));
    int e = clamp(int(floor(log2(max(top, 1e-9)))) + 16, 0, 31);
    float scale = exp2(float(24 - e));
    if (top * scale >= 511.5) { e = min(e + 1, 31); scale = exp2(float(24 - e)); }
    uint3 m = min(uint3(c * scale + 0.5), 511u);
    return m.r | (m.g << 9) | (m.b << 18) | (uint(e) << 27);
}
#endif

#ifdef REFLECT
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void clamp_reflect(uint3 at : SV_DispatchThreadID) {
    if (at.x >= width || at.y >= height) return;
    float3 seen_there = unpack(light[at.xy]);
    if (any(isnan(seen_there)) || any(isinf(seen_there))) {
        seen_there = 0.0;
    }
    float4 sky_est = cells[SKY_SLOT];
    float3 room = constant > 0.0 ? float3(1.0, 0.98, 0.94) * constant : cells[CELLS].rgb * level;
    float3 around = sky_est.a > 0.0 ? lerp(room, sky_est.rgb, 0.35) : room;
    float cap = max(dot(around, LUMA) * reflect_cap, 1e-4);
    float has = dot(seen_there, LUMA);
    float3 floor_light = around * reflect_floor;
    float floor_luma = dot(floor_light, LUMA);
    if (has > cap) {
        light[at.xy] = pack(seen_there * (cap / has));
    } else if (reflect_floor > 0.0 && has < floor_luma) {
        light[at.xy] = pack(floor_light);
    }
}
#endif

#ifdef RAISE
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void raise(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    if (at.x >= width || at.y >= height) return;
    int2 p = int2(at.xy);
    float3 c = seen(p, size);
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    if (dot(n, c) > 0.0) n = -n;
    // How open it is (as in beloooo's cd9f78ce).
    float open = 1.0;
    float px = min(radius * size.y / (2.0 * tan_y * c.z), 128.0);
    float noise = frac(52.9829189 * frac(dot(float2(p), float2(0.06711056, 0.00583715))));
    if (strength > 0.0 && px >= 1.5 && c.z < 400.0) {
        float sum = 0.0;
        const int N = 12;
        for (int i = 0; i < N; i++) {
            float a = i * 2.399963 + noise * 6.2831853;
            float2 o = float2(cos(a), sin(a)) * (sqrt((i + 0.5) / N) * px);
            float3 v = seen(p + int2(round(o)), size) - c;
            float vv = dot(v, v);
            float over = dot(v, n) - 0.004 * c.z - 0.005;
            sum += max(over, 0.0) / sqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
        }
        open = saturate(1.0 - strength * 2.0 * sum / N);
    }
    float3 found;
    if (constant > 0.0) {
        found = float3(1.0, 0.98, 0.94) * constant * open;
        light[p] = pack(found);
        return;
    }
    // Between the four points around, those at its own depth first; which
    // four is dithered a little.
    float2 g = (float2(p) + 0.5) / size * float2(PX, PY) - 0.5 + (noise - 0.5) * 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float4 sr = 0, sg = 0, sb = 0;
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(PX, PY) - 1);
        float z = seen(int2((float2(q) + 0.5) * size / float2(PX, PY)), size).z;
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float w = (b.x * b.y + 1e-3) / (0.02 + abs(z - c.z) / c.z);
        uint at0 = (q.y * PX + q.x) * 3;
        sr += w * points[at0];
        sg += w * points[at0 + 1];
        sb += w * points[at0 + 2];
        sum += w;
    }
    float3 all = float3(sr.w, sg.w, sb.w) / sum;
    found = all + 1.2 * float3(dot(sr.xyz, n), dot(sg.xyz, n), dot(sb.xyz, n)) / sum;
    found = clamp(found, 0.2 * all, 2.5 * all);
    found = lerp(found, cells[CELLS].rgb, 0.2) * level * open;
    float4 sky_est = cells[SKY_SLOT];
    if (sky_est.a > 0.0) {
        float3 sky_anchor = sky_est.rgb * open;
        found = max(lerp(found, sky_anchor, 0.25), sky_anchor * 0.30);
    }
    float3 was = unpack(light[p]);
    if (any(isnan(was)) || any(isinf(was))) was = 0.0;
    // What the program left counts as far as it can be true: the sky's light
    // outdoors, not the blocks of other memory.
    float top = max(dot(found, LUMA) * most, 1e-6);
    float has = dot(was, LUMA);
    was *= min(1.0, top / max(has, 1e-6));
    light[p] = pack(max(was, found));
}
#endif
"#;

/// Bytes of the cells' buffer (includes 1 extra slot for the sky-dome anchor)
/// and of the points'.
const CELLS: u64 = 64 * 36;
const CELL_BYTES: u64 = (2 * CELLS + 2) * 16;
const POINT_BYTES: u64 = 160 * 90 * 48;
/// Ring of SRV slots for sampling the sky dome in `sample_sky`.
const SKY_SLOTS: u32 = 128;

struct Pass {
    root: ID3D12RootSignature,
    keep: ID3D12PipelineState,
    mean: ID3D12PipelineState,
    sky: ID3D12PipelineState,
    place: ID3D12PipelineState,
    gather: ID3D12PipelineState,
    raise: ID3D12PipelineState,
    air: ID3D12PipelineState,
    reflect: ID3D12PipelineState,
    cells: ID3D12Resource,
    points: ID3D12Resource,
    sky_heap: ID3D12DescriptorHeap,
    sky_step: u32,
    sky_next: AtomicU32,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn make(device: &ID3D12Device, buffer: impl Fn(u64) -> Option<ID3D12Resource>) -> windows::core::Result<Pass> {
    let mut root: Option<ID3D12RootSignature> = None;
    let mut pipeline = |part: &str, entry| -> windows::core::Result<ID3D12PipelineState> {
        let code = crate::host::compile(&format!("#define {part}\n{SOURCE}"), entry, s!("cs_5_1"))?;
        // SAFETY: the root signature is inside the shader; plain creations.
        unsafe {
            if root.is_none() {
                root = Some(device.CreateRootSignature(0, &code)?);
            }
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            device.CreateComputePipelineState(&desc)
        }
    };
    let keep = pipeline("KEEP", s!("keep"))?;
    let mean = pipeline("KEEP", s!("mean"))?;
    let sky = pipeline("SKY", s!("sample_sky"))?;
    let place = pipeline("PLACE", s!("place"))?;
    let gather = pipeline("GATHER", s!("gather"))?;
    let raise = pipeline("RAISE", s!("raise"))?;
    let air = pipeline("AIR", s!("clear_air"))?;
    let reflect = pipeline("REFLECT", s!("clamp_reflect"))?;
    let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    // SAFETY: plain heap creation and increment size query.
    let (sky_heap, sky_step) = unsafe {
        let heap: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: SKY_SLOTS,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })?;
        (heap, device.GetDescriptorHandleIncrementSize(kind))
    };
    let made = |bytes| buffer(bytes).ok_or_else(windows::core::Error::empty);
    Ok(Pass {
        root: root.ok_or_else(windows::core::Error::empty)?,
        keep,
        mean,
        sky,
        place,
        gather,
        raise,
        air,
        reflect,
        cells: made(CELL_BYTES)?,
        points: made(POINT_BYTES)?,
        sky_heap,
        sky_step,
        sky_next: AtomicU32::new(0),
    })
}

fn pass() -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let host = host()?;
        make(&host.device, |bytes| host.uav_buffer(bytes))
            .inspect_err(|e| tracing::warn!(error = %e, "no stand-in for the indirect light"))
            .ok()
    })
    .as_ref()
}

fn uav_barrier(list: &ID3D12GraphicsCommandList) {
    let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    // SAFETY: an open list; the barrier names no resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Whether the light of a frame has been kept: the estimate has something
/// to begin with.
static KEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the passes read and write, as views in the heap the list has set.
pub(crate) struct Views {
    /// The image the title's program just wrote.
    pub(crate) image: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// The scene's depth, for [`Role::Resolve`].
    pub(crate) depth: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// Optional sky-dome SRV already placed in the list's bound descriptor heap
    /// (avoids switching descriptor heaps in [`Role::Radiance`]).
    pub(crate) sky: Option<D3D12_GPU_DESCRIPTOR_HANDLE>,
    /// The size of the image, and how many slices it has.
    pub(crate) size: [u32; 2],
    pub(crate) slices: u32,
}

/// After the title's program of that role, in `list` with the program's view
/// heap set. Replaces the list's compute root signature and pipeline; false
/// if it recorded nothing.
pub(crate) fn after(list: &HostList, role: Role, views: &Views) -> bool {
    let Some(pass) = pass() else {
        return false;
    };
    let (level, constant) = match set() {
        Set::Off => return false,
        Set::Estimate(level) => (level, 0.0f32),
        Set::Constant(level) => (0.0, level),
    };
    if role != Role::Radiance && constant == 0.0 && !KEPT.load(Ordering::Relaxed) {
        return false;
    }
    if role == Role::Air && (constant > 0.0 || air() == 0.0) {
        return false;
    }
    if role == Role::Reflect && reflect_cap() == 0.0 {
        return false;
    }
    static SAID: [AtomicBool; 4] = [
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
    ];
    let role_idx = match role {
        Role::Resolve => 0,
        Role::Radiance => 1,
        Role::Air => 2,
        Role::Reflect => 3,
    };
    if !SAID[role_idx].swap(true, Ordering::Relaxed) {
        tracing::info!(?role, size = ?views.size, level, constant, "a stand-in for the indirect light");
    }
    list.keep(&pass.cells);
    list.keep(&pass.points);
    let [strength, radius] = shade();
    let [sky_gain, sky_least, sky_power] = sky_follow().unwrap_or([0.0, 0.0, 0.4]);
    let floats = [level, constant, strength, radius, 0.1, 0.45];
    let mut words = [0u32; 16];
    for (to, v) in words.iter_mut().zip(floats) {
        *to = v.to_bits();
    }
    words[6] = views.size[0];
    words[7] = views.size[1];
    words[8] = 0.04f32.to_bits();
    words[9] = 4.0f32.to_bits();
    words[10] = air().to_bits();
    words[11] = reflect_cap().to_bits();
    words[12] = reflect_floor().to_bits();
    words[13] = sky_gain.to_bits();
    words[14] = sky_least.to_bits();
    words[15] = sky_power.to_bits();
    let l = &list.list;
    // SAFETY: an open list with the heap of the views set; the title's
    // program has just used both views, so their textures are in the states
    // these views need; buffers the list keeps.
    unsafe {
        uav_barrier(l);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, 16, words.as_ptr().cast(), 0);
        if role == Role::Resolve {
            l.SetComputeRootDescriptorTable(1, views.depth);
        }
        l.SetComputeRootDescriptorTable(2, views.image);
        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(4, pass.points.GetGPUVirtualAddress());
        let run = |pso: &ID3D12PipelineState, x, y, z| {
            l.SetPipelineState(pso);
            l.Dispatch(x, y, z);
            uav_barrier(l);
        };
        match role {
            Role::Radiance => {
                run(&pass.keep, 8, 9, 1);
                run(&pass.mean, 1, 1, 1);
                // Sample the held sky dome into `cells[SKY_SLOT]` when available.
                // Prefer `views.sky` in the already-bound heap (zero heap switch);
                // fall back to `pass.sky_heap` only if no dynamic slot was available.
                if sky_gain > 0.0 {
                    if let Some(sky_gpu) = views.sky {
                        l.SetComputeRootDescriptorTable(1, sky_gpu);
                        run(&pass.sky, 1, 1, 1);
                    } else if let Some(sky_copy) = SKY_IMAGE.lock().unwrap_or_else(|e| e.into_inner()).clone()
                        && let Some(host) = host()
                    {
                        let slot = pass.sky_next.fetch_add(1, Ordering::Relaxed) % SKY_SLOTS;
                        let cpu = pass.sky_heap.GetCPUDescriptorHandleForHeapStart();
                        let gpu = pass.sky_heap.GetGPUDescriptorHandleForHeapStart();
                        let at = D3D12_CPU_DESCRIPTOR_HANDLE {
                            ptr: cpu.ptr + (slot * pass.sky_step) as usize,
                        };
                        let d = sky_copy.texture.GetDesc();
                        let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                            Format: d.Format,
                            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
                            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                                Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                                    MostDetailedMip: 0,
                                    MipLevels: 1,
                                    FirstArraySlice: 0,
                                    ArraySize: u32::from(d.DepthOrArraySize).max(1),
                                    PlaneSlice: 0,
                                    ResourceMinLODClamp: 0.0,
                                },
                            },
                        };
                        host.device
                            .CreateShaderResourceView(&sky_copy.texture, Some(&srv), at);
                        list.keep(&sky_copy.texture);
                        list.keep(&pass.sky_heap);
                        list.settle(
                            &sky_copy,
                            (D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0
                                | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0) as u32,
                        );
                        l.SetDescriptorHeaps(&[Some(pass.sky_heap.clone())]);
                        l.SetComputeRootSignature(&pass.root);
                        l.SetComputeRoot32BitConstants(0, 16, words.as_ptr().cast(), 0);
                        l.SetComputeRootDescriptorTable(
                            1,
                            D3D12_GPU_DESCRIPTOR_HANDLE {
                                ptr: gpu.ptr + u64::from(slot * pass.sky_step),
                            },
                        );
                        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
                        l.SetComputeRootUnorderedAccessView(4, pass.points.GetGPUVirtualAddress());
                        run(&pass.sky, 1, 1, 1);
                    }
                }
                KEPT.store(true, Ordering::Relaxed);
            }
            Role::Air => run(&pass.air, views.size[0].div_ceil(8), views.size[1].div_ceil(8), views.slices.div_ceil(2)),
            Role::Reflect => run(&pass.reflect, views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1),
            Role::Resolve => {
                if constant == 0.0 {
                    run(&pass.place, 8, 9, 1);
                    run(&pass.gather, 20, 45, 1);
                }
                run(&pass.raise, views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1);
            }
        }
    }
    true
}

/// Whether `R9G9B9E5_SHAREDEXP` (67) textures promoted to `R16G16B16A16_FLOAT`
/// (10) are sanitized to unsigned finite `[0, 65408]` after writes
/// (`VICTORY_R9G9B9E5_SANITIZE=0` disables; on by default).
pub(crate) fn sanitize_r9g9b9e5_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_R9G9B9E5_SANITIZE").is_none_or(|v| v != "0"))
}

const SANITIZE_SOURCE: &str = r#"
#define SANITIZE_RS "RootConstants(num32BitConstants=4, b0), DescriptorTable(UAV(u0))"
cbuffer Size : register(b0) { uint width; uint height; uint depth; uint pad; };
float sanitize_ch(float v) {
    uint bits = asuint(v) & 0x7FFFFFFFu;
    if (bits > 0x7F800000u) return 0.0;
    return min(max(v, 0.0), 65408.0);
}
#ifdef SANITIZE_2D
RWTexture2DArray<float4> target : register(u0);
[RootSignature(SANITIZE_RS)]
[numthreads(8, 8, 1)]
void sanitize_2d(uint3 at : SV_DispatchThreadID) {
    if (at.x >= width || at.y >= height || at.z >= depth) return;
    float4 c = target[at];
    target[at] = float4(sanitize_ch(c.r), sanitize_ch(c.g), sanitize_ch(c.b), c.a);
}
#endif
#ifdef SANITIZE_3D
RWTexture3D<float4> target : register(u0);
[RootSignature(SANITIZE_RS)]
[numthreads(8, 8, 2)]
void sanitize_3d(uint3 at : SV_DispatchThreadID) {
    if (at.x >= width || at.y >= height || at.z >= depth) return;
    float4 c = target[at];
    target[at] = float4(sanitize_ch(c.r), sanitize_ch(c.g), sanitize_ch(c.b), c.a);
}
#endif
"#;

struct SanitizePass {
    root: ID3D12RootSignature,
    pso_2d: ID3D12PipelineState,
    pso_3d: ID3D12PipelineState,
    heap: ID3D12DescriptorHeap,
    step: u32,
    next: AtomicU32,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for SanitizePass {}
// SAFETY: as above.
unsafe impl Sync for SanitizePass {}

fn make_sanitize(device: &ID3D12Device) -> windows::core::Result<SanitizePass> {
    let mut root: Option<ID3D12RootSignature> = None;
    let mut pipeline = |part: &str, entry| -> windows::core::Result<ID3D12PipelineState> {
        let code = crate::host::compile(&format!("#define {part}\n{SANITIZE_SOURCE}"), entry, s!("cs_5_1"))?;
        // SAFETY: the root signature is embedded in the shader; plain D3D12 creations.
        unsafe {
            if root.is_none() {
                root = Some(device.CreateRootSignature(0, &code)?);
            }
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            device.CreateComputePipelineState(&desc)
        }
    };
    let pso_2d = pipeline("SANITIZE_2D", s!("sanitize_2d"))?;
    let pso_3d = pipeline("SANITIZE_3D", s!("sanitize_3d"))?;
    let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    // SAFETY: plain heap creation and increment query.
    let (heap, step) = unsafe {
        let heap: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: SKY_SLOTS,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })?;
        (heap, device.GetDescriptorHandleIncrementSize(kind))
    };
    Ok(SanitizePass {
        root: root.ok_or_else(windows::core::Error::empty)?,
        pso_2d,
        pso_3d,
        heap,
        step,
        next: AtomicU32::new(0),
    })
}

fn sanitize_pass() -> Option<&'static SanitizePass> {
    static PASS: OnceLock<Option<SanitizePass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let host = host()?;
        make_sanitize(&host.device)
            .inspect_err(|e| tracing::warn!(error = %e, "R9G9B9E5 stand-in sanitizer unavailable"))
            .ok()
    })
    .as_ref()
}

/// Sanitizes an `R9G9B9E5_SHAREDEXP` texture backed by an `R16G16B16A16_FLOAT`
/// stand-in to unsigned finite `[0, 65408]` in place (`NaN -> 0`, `< 0 -> 0`,
/// `+Inf / > 65408 -> 65408`).
///
/// The caller must ensure `texture` is already in `D3D12_RESOURCE_STATE_UNORDERED_ACCESS`.
/// If `bound_uav` is `Some`, it lies in the list's already-bound view heap (zero
/// descriptor-heap switch); otherwise the pass falls back to its own ring heap.
/// Returns `(ran, switched_heaps)`.
pub(crate) fn sanitize_r9g9b9e5(
    list: &HostList,
    texture: &ID3D12Resource,
    bound_uav: Option<D3D12_GPU_DESCRIPTOR_HANDLE>,
) -> (bool, bool) {
    if !sanitize_r9g9b9e5_on() {
        return (false, false);
    }
    let Some(pass) = sanitize_pass() else {
        return (false, false);
    };
    // SAFETY: a live resource.
    let d = unsafe { texture.GetDesc() };
    if d.Format != DXGI_FORMAT_R16G16B16A16_FLOAT
        || d.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 == 0
        || d.SampleDesc.Count > 1
    {
        return (false, false);
    }
    let is_3d = match d.Dimension {
        D3D12_RESOURCE_DIMENSION_TEXTURE2D => false,
        D3D12_RESOURCE_DIMENSION_TEXTURE3D => true,
        _ => return (false, false),
    };
    let width = d.Width as u32;
    let height = d.Height;
    let depth = u32::from(d.DepthOrArraySize).max(1);
    if width == 0 || height == 0 {
        return (false, false);
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::info!(
            width,
            height,
            depth,
            is_3d,
            "sanitizing R9G9B9E5 stand-in (RGBA16F) writes to unsigned finite [0, 65408]"
        );
    });
    let l = &list.list;
    let words = [width, height, depth, 0u32];
    let (uav_gpu, switched_heaps) = match bound_uav {
        Some(gpu) => (gpu, false),
        None => {
            let Some(host) = host() else {
                return (false, false);
            };
            let slot = pass.next.fetch_add(1, Ordering::Relaxed) % SKY_SLOTS;
            // SAFETY: valid heap slot and live texture.
            let gpu = unsafe {
                let cpu = pass.heap.GetCPUDescriptorHandleForHeapStart();
                let gpu = pass.heap.GetGPUDescriptorHandleForHeapStart();
                let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + (slot * pass.step) as usize };
                let desc = if is_3d {
                    D3D12_UNORDERED_ACCESS_VIEW_DESC {
                        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE3D,
                        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                            Texture3D: D3D12_TEX3D_UAV { MipSlice: 0, FirstWSlice: 0, WSize: depth },
                        },
                    }
                } else {
                    D3D12_UNORDERED_ACCESS_VIEW_DESC {
                        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2DARRAY,
                        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                            Texture2DArray: D3D12_TEX2D_ARRAY_UAV {
                                MipSlice: 0,
                                FirstArraySlice: 0,
                                ArraySize: depth,
                                PlaneSlice: 0,
                            },
                        },
                    }
                };
                host.device
                    .CreateUnorderedAccessView(texture, None::<&ID3D12Resource>, Some(&desc), at);
                list.keep(&pass.heap);
                l.SetDescriptorHeaps(&[Some(pass.heap.clone())]);
                D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu.ptr + u64::from(slot * pass.step) }
            };
            (gpu, true)
        }
    };
    list.keep(texture);
    // SAFETY: open command list, live UAV in the currently bound heap, texture in UAV state.
    unsafe {
        uav_barrier(l);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, 4, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, uav_gpu);
        l.SetPipelineState(if is_3d { &pass.pso_3d } else { &pass.pso_2d });
        l.Dispatch(width.div_ceil(8), height.div_ceil(8), if is_3d { depth.div_ceil(2) } else { depth });
        uav_barrier(l);
    }
    (true, switched_heaps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;

    #[test]
    fn settings() {
        assert_eq!(parse(""), Set::Off);
        assert_eq!(parse("off"), Set::Off);
        assert_eq!(parse("0"), Set::Off);
        assert_eq!(parse("0.8"), Set::Estimate(0.8));
        assert_eq!(parse("constant:0.3"), Set::Constant(0.3));
        assert_eq!(parse("constant:nan"), Set::Off);
    }

    #[test]
    fn roles_by_name() {
        assert_eq!(role(b"..CS_ScreenProbes_TemporalResolve_a911b49c_Wrapped.."), Some(Role::Resolve));
        assert_eq!(role(b"..CS_CacheScreenSpaceRadiance_eed2fc35.."), Some(Role::Radiance));
        assert_eq!(role(b"CS_AccumulateLocalLightInscatteringVolume_7e2f5eef"), Some(Role::Air));
        assert_eq!(role(b"CS_UpdateHistory_12345678"), Some(Role::Reflect));
        assert_eq!(role(b"CS_TemporalResolve"), None);
    }

    /// The passes compile with the system's compiler and the host takes them.
    #[test]
    fn the_passes_build() {
        let Some(host) = host() else {
            return;
        };
        make(&host.device, |bytes| host.uav_buffer(bytes)).expect("the passes");
    }

    /// Real GPU test: `sanitize_r9g9b9e5` clamps negative, NaN, -Inf, +Inf, and
    /// >65408 texels in an `R16G16B16A16_FLOAT` stand-in to exact DXGI
    /// `R9G9B9E5_SHAREDEXP` bounds `[0, 65408]` while preserving valid values and alpha.
    #[test]
    fn sanitize_r9g9b9e5_enforces_unsigned_finite_bounds() {
        let Some(host) = host() else {
            return;
        };
        let pass = make_sanitize(&host.device).expect("sanitize pass");
        let dev = &host.device;
        // 4 RGBA16F pixels (u16 IEEE-754 binary16):
        // px0: [-100.0 (0xD640), 100.0 (0x5640), 100.0 (0x5640), 1.0 (0x3C00)] -> [0, 100, 100, 1]
        // px1: [qNaN (0x7E00), -Inf (0xFC00), 5.0 (0x4500), 0.5 (0x3800)]      -> [0, 0, 5, 0.5]
        // px2: [+Inf (0x7C00), 65504.0 (0x7BFF), 65408.0 (0x7BFC), 0.0]        -> [65408, 65408, 65408, 0]
        // px3: [12.5 (0x4A40), 0.0 (0x0000), -0.0 (0x8000), 1.0 (0x3C00)]      -> [12.5, 0, 0, 1]
        let input: [[u16; 4]; 4] = [
            [0xD640, 0x5640, 0x5640, 0x3C00],
            [0x7E00, 0xFC00, 0x4500, 0x3800],
            [0x7C00, 0x7BFF, 0x7BFC, 0x0000],
            [0x4A40, 0x0000, 0x8000, 0x3C00],
        ];
        let expected: [[u16; 4]; 4] = [
            [0x0000, 0x5640, 0x5640, 0x3C00],
            [0x0000, 0x0000, 0x4500, 0x3800],
            [0x7BFC, 0x7BFC, 0x7BFC, 0x0000],
            [0x4A40, 0x0000, 0x0000, 0x3C00],
        ];
        // SAFETY: plain D3D12 resource/command-list/fence test calls on our own device.
        unsafe {
            let make_res = |ht, desc: &D3D12_RESOURCE_DESC, st| -> ID3D12Resource {
                let mut r = None;
                dev.CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: ht, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    desc,
                    st,
                    None,
                    &mut r,
                )
                .unwrap();
                r.unwrap()
            };
            let buf_d = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 256,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let tex_d = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 4,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let up = make_res(D3D12_HEAP_TYPE_UPLOAD, &buf_d, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            up.Map(0, None, Some(&mut p)).unwrap();
            std::ptr::copy_nonoverlapping(input.as_ptr().cast::<u8>(), p.cast::<u8>(), 32);
            up.Unmap(0, None);
            let tex = make_res(D3D12_HEAP_TYPE_DEFAULT, &tex_d, D3D12_RESOURCE_STATE_COPY_DEST);
            let rb = make_res(D3D12_HEAP_TYPE_READBACK, &buf_d, D3D12_RESOURCE_STATE_COPY_DEST);

            let uav_desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2DARRAY,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2DArray: D3D12_TEX2D_ARRAY_UAV {
                        MipSlice: 0,
                        FirstArraySlice: 0,
                        ArraySize: 1,
                        PlaneSlice: 0,
                    },
                },
            };
            dev.CreateUnorderedAccessView(
                &tex,
                None::<&ID3D12Resource>,
                Some(&uav_desc),
                pass.heap.GetCPUDescriptorHandleForHeapStart(),
            );
            let queue: ID3D12CommandQueue = dev
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .unwrap();
            let alloc: ID3D12CommandAllocator =
                dev.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                dev.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
            let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                    Width: 4,
                    Height: 1,
                    Depth: 1,
                    RowPitch: 256,
                },
            };
            let tex_loc = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&tex),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let up_loc = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&up),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
            };
            list.CopyTextureRegion(&tex_loc, 0, 0, 0, &up_loc, None);
            list.ResourceBarrier(&[crate::host::transition(
                &tex,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )]);
            list.SetDescriptorHeaps(&[Some(pass.heap.clone())]);
            list.SetComputeRootSignature(&pass.root);
            let words = [4u32, 1, 1, 0];
            list.SetComputeRoot32BitConstants(0, 4, words.as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(1, pass.heap.GetGPUDescriptorHandleForHeapStart());
            list.SetPipelineState(&pass.pso_2d);
            list.Dispatch(1, 1, 1);
            uav_barrier(&list);
            list.ResourceBarrier(&[crate::host::transition(
                &tex,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let rb_loc = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&rb),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
            };
            list.CopyTextureRegion(&rb_loc, 0, 0, 0, &tex_loc, None);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = dev.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            while fence.GetCompletedValue() < 1 {
                std::thread::yield_now();
            }
            let mut rp = std::ptr::null_mut();
            rb.Map(0, None, Some(&mut rp)).unwrap();
            let got = std::slice::from_raw_parts(rp.cast::<[u16; 4]>(), 4);
            for i in 0..4 {
                assert_eq!(got[i], expected[i], "pixel {i}: got {:04x?}, expected {:04x?}", got[i], expected[i]);
            }
            rb.Unmap(0, None);
        }
    }
}
