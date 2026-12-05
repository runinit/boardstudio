//! Canonical keycap roof profile in local millimetres, before side and pose.

/// Depth below the tilted roof plane at a local XY coordinate.
pub fn dish_sag(half_depth: f64, depth: f64, spherical: bool, x: f64, y: f64) -> f64 {
    if depth == 0.0 {
        return 0.0;
    }
    let distance = if spherical { x.hypot(y) } else { y.abs() };
    let radius = dish_radius(half_depth, depth);
    let under_root = (radius * radius - distance * distance).max(0.0);
    (depth - (radius - under_root.sqrt())).clamp(0.0, depth)
}

/// Sphere or cylinder radius for a non-flat dish.
pub fn dish_radius(half_depth: f64, depth: f64) -> f64 {
    (half_depth * half_depth + depth * depth) / (2.0 * depth)
}

/// Height of the tilted roof under a local XY coordinate.
pub fn surface_z(height: f64, slope: f64, y: f64, sag: f64) -> f64 {
    height + y * slope - sag
}
