//! Shapes shared by the app (icons) and build.rs (Windows .ico). Coordinates are in a
//! 24-unit box; distances are signed, negative inside.
#![allow(dead_code)] // build.rs uses only part of it

/// Distance from (x, y) to segment a–b.
pub fn seg(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (px, py, bx, by) = (x - a.0, y - a.1, b.0 - a.0, b.1 - a.1);
    let t = ((px * bx + py * by) / (bx * bx + by * by)).clamp(0.0, 1.0);
    (px - bx * t).hypot(py - by * t)
}

/// Distance to a convex polygon.
pub fn poly(x: f32, y: f32, p: &[(f32, f32)]) -> f32 {
    let n = p.len() as f32;
    let c = p.iter().fold((0.0, 0.0), |c, q| (c.0 + q.0 / n, c.1 + q.1 / n));
    let mut d = f32::MIN;
    for (i, a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        let (nx, ny) = (b.1 - a.1, a.0 - b.0);
        let len = nx.hypot(ny);
        let side = |qx: f32, qy: f32| ((qx - a.0) * nx + (qy - a.1) * ny) / len;
        let e = side(x, y);
        d = d.max(if side(c.0, c.1) > 0.0 { -e } else { e });
    }
    d
}

/// Distance to any simple polygon (even-odd inside test).
pub fn shape(x: f32, y: f32, p: &[(f32, f32)]) -> f32 {
    let mut d = f32::MAX;
    let mut inside = false;
    for (i, &a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        d = d.min(seg(x, y, a, b));
        if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1) {
            inside = !inside;
        }
    }
    if inside { -d } else { d }
}

/// Charging bolt (same path as the web page's).
pub const BOLT: [(f32, f32); 6] = [(14.0, 2.0), (6.0, 13.2), (11.3, 13.2), (10.0, 22.0), (18.0, 10.8), (12.7, 10.8)];

/// Speaker outline (capsule body, two driver rings), stroke half-width `t`.
pub fn speaker(x: f32, y: f32, t: f32) -> f32 {
    let ring = |cx: f32| ((x - cx).hypot(y - 12.0) - 2.6).abs() - t;
    let body = (seg(x, y, (8.0, 12.0), (16.0, 12.0)) - 6.0).abs() - t;
    body.min(ring(8.0)).min(ring(16.0))
}

/// Infinity sign (two arcs joined by crossing tangents), stroke half-width `t`.
pub fn infinity(x: f32, y: f32, t: f32) -> f32 {
    const A: f32 = 5.6; // loop centre offset
    const R: f32 = 3.6; // loop radius
    // Symmetric in both axes: solve one quadrant.
    let (x, y) = ((x - 12.0).abs(), (y - 12.0).abs());
    let (cos, sin) = (R / A, (1.0 - (R / A).powi(2)).sqrt());
    let line = seg(x, y, (0.0, 0.0), (A - R * cos, R * sin));
    let len = (x - A).hypot(y);
    let d = if A - x > cos * len { line } else { line.min((len - R).abs()) };
    d - t
}

/// App icon, `n`×`n` RGBA (straight alpha): rounded square with a warm-to-violet gradient
/// and a white infinity sign.
pub fn app_icon(n: u32) -> Vec<u8> {
    let unit = 24.0 / n as f32;
    let cover = |d: f32| (0.5 - d / unit).clamp(0.0, 1.0);
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for i in 0..n * n {
        let (x, y) = (((i % n) as f32 + 0.5) * unit, ((i / n) as f32 + 0.5) * unit);
        // Rounded square 1..23, radius 5.
        let (qx, qy) = ((x - 12.0).abs() - 6.0, (y - 12.0).abs() - 6.0);
        let square = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - 5.0;
        // 82 % around the centre.
        let s = 0.82;
        let glyph = infinity(12.0 + (x - 12.0) / s, 12.0 + (y - 12.0) / s, 1.5) * s;
        let g = cover(glyph);
        let t = ((x + y) / 48.0).clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let bg = [mix(240.0, 91.0), mix(138.0, 59.0), mix(60.0, 196.0)];
        for c in bg {
            out.push((c + (255.0 - c) * g) as u8);
        }
        out.push((cover(square) * 255.0) as u8);
    }
    out
}
