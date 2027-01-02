//! Input generators for the property tests.

use core::ops::{Add, Mul, Sub};

use bolero::generator::{ValueGenerator, one_of};

/// Generates values from `min` to `max`. Half of them are evenly spread, and half are close to `min`.
///
/// Use this and not a range such as `-1.0..1.0`. Bolero generates no values for a range that starts
/// below zero, and then the test passes without a check.
pub fn floats<T>(min: T, max: T) -> impl ValueGenerator<Output = T>
where
    T: 'static
        + Add<Output = T>
        + Copy
        + From<f32>
        + Mul<Output = T>
        + PartialOrd
        + Sub<Output = T>,
{
    const STEPS: u32 = 1_000_000;
    let evenly = (0..=STEPS).map_gen(|step| step as f32 / STEPS as f32);
    one_of((evenly, 0.0f32..=1.0)).map_gen(move |fraction| {
        let value = min + (max - min) * T::from(fraction);
        if value > max { max } else { value }
    })
}
