//! UI zoom, as the GPUI app's zoom.rs: theme.toml's `zoom` (Ctrl +, Ctrl -,
//! Ctrl 0). NSH has no window-wide scale, so this module's [`px`] shadows
//! NSH's in every app file (an explicit import beats the prelude's glob):
//! every length the app asks for is multiplied by the zoom. Tailwind's
//! `rem` lengths follow through the theme's `font-size` token
//! (theme.rs), and class strings with px in them use [`class_px`].

use std::sync::atomic::{AtomicU32, Ordering};

use nsh_core::geometry::Points;

pub const MIN: f32 = 0.6;
pub const MAX: f32 = 2.0;
pub const STEP: f32 = 0.1;

/// zoom × 1000 (the UI thread is the only writer)
static ZOOM: AtomicU32 = AtomicU32::new(1000);

pub fn get() -> f32 {
    ZOOM.load(Ordering::Relaxed) as f32 / 1000.
}

/// Clamp, round to whole percents, store; returns the value in effect.
pub fn set(z: f32) -> f32 {
    let z = if z.is_finite() { (z.clamp(MIN, MAX) * 100.).round() / 100. } else { 1. };
    ZOOM.store((z * 1000.).round() as u32, Ordering::Relaxed);
    z
}

/// `px` at the current zoom.
#[inline]
pub fn px(v: f32) -> Points {
    nsh_core::geometry::px(v * get())
}

/// `"[13px]"` for a Tailwind class, at the current zoom.
pub fn class_px(v: f32) -> String {
    format!("[{}px]", (v * get() * 10.).round() / 10.)
}

#[cfg(test)]
mod tests {
    #[test]
    fn clamps_and_rounds() {
        assert_eq!(super::set(1.234), 1.23);
        assert_eq!(super::set(9.), super::MAX);
        assert_eq!(super::set(f32::NAN), 1.);
    }
}
