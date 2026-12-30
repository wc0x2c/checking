//! Shared building blocks for the main window and the overlays: colors, text, cards and bars.
//!
//! The telemetry repaints at 30 FPS. A label that gets one more digit must not move the items next
//! to it, and a section that has no data must keep its space. Thus live values use [`num`], which
//! is monospace, and containers that can be empty get a fixed size. The geometry comes from the
//! layout, and never from the data.

pub mod lap_trace;
pub mod paint;
pub mod plot;

use std::sync::OnceLock;

use gpui::{
    Div, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div, px, relative,
};

/// An sRGB color with straight alpha, packed as `0xRRGGBBAA`.
///
/// It has `const` constructors, so that the color tables of the app can be constants. gpui colors
/// do not have them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(u32);

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self((r as u32) << 24 | (g as u32) << 16 | (b as u32) << 8 | 0xff)
    }

    pub const fn gray(level: u8) -> Self {
        Self::rgb(level, level, level)
    }

    pub const fn alpha(self) -> u8 {
        (self.0 & 0xff) as u8
    }

    /// The same color with its opacity multiplied by `factor`, which is clamped to 0.0..=1.0.
    pub fn faded(self, factor: f32) -> Self {
        let alpha = (f32::from(self.alpha()) * factor.clamp(0.0, 1.0)).round() as u32;
        Self(self.0 & !0xff | alpha)
    }
}

impl From<Color> for Hsla {
    fn from(color: Color) -> Self {
        gpui::rgba(color.0).into()
    }
}

impl From<Color> for gpui::Fill {
    fn from(color: Color) -> Self {
        Hsla::from(color).into()
    }
}

impl From<Color> for gpui::Background {
    fn from(color: Color) -> Self {
        Hsla::from(color).into()
    }
}

pub const WHITE: Color = Color::gray(255);
pub const BLACK: Color = Color::gray(0);
pub const LIGHT_GRAY: Color = Color::gray(220);
pub const GRAY: Color = Color::gray(160);
pub const DARK_GRAY: Color = Color::gray(96);
pub const GREEN: Color = Color::rgb(0, 255, 0);
pub const YELLOW: Color = Color::rgb(255, 255, 0);
pub const RED: Color = Color::rgb(255, 0, 0);
pub const LIGHT_BLUE: Color = Color::rgb(173, 216, 230);

pub const CARD_BACKGROUND_COLOR: Color = Color::rgb(40, 40, 50);
pub const CARD_BORDER_COLOR: Color = Color::rgb(80, 80, 100);
pub const PANEL_BORDER_COLOR: Color = Color::rgb(60, 70, 80);
pub const SECTION_BACKGROUND_COLOR: Color = Color::rgb(25, 30, 35);
pub const HEADER_TEXT_COLOR: Color = Color::rgb(200, 200, 220);
pub const SUCCESS_TEXT_COLOR: Color = Color::rgb(100, 255, 100);
pub const WARNING_TEXT_COLOR: Color = Color::rgb(255, 100, 100);
pub const CAUTION_TEXT_COLOR: Color = Color::rgb(255, 200, 100);

/// The color of each fuel rate, and of the pit stop, on all pages and overlays.
pub const LOW_COLOR: Color = Color::rgb(100, 255, 120);
pub const AVG_COLOR: Color = Color::rgb(80, 200, 255);
pub const PUSH_COLOR: Color = Color::rgb(255, 80, 80);
pub const MAX_COLOR: Color = Color::rgb(255, 80, 180);
pub const PIT_COLOR: Color = Color::rgb(255, 200, 50);

/// The opacity of the card fill in an overlay, from 0.0 (clear) to 1.0 (opaque). The game shows
/// through the card.
pub const OVERLAY_CARD_OPACITY: f32 = 0.6;

/// The background of a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardFill {
    /// For the pages of the main window.
    Opaque,
    /// For the overlay windows.
    Translucent,
}

impl CardFill {
    /// The card background with the opacity of this fill.
    pub fn apply(self, color: Color) -> Color {
        match self {
            CardFill::Opaque => color,
            CardFill::Translucent => color.faded(OVERLAY_CARD_OPACITY),
        }
    }

    pub fn card_background(self) -> Color {
        self.apply(CARD_BACKGROUND_COLOR)
    }
}

/// Height of one text row in a card. It is larger than the 14 px body text, so an empty reserved row
/// has the same height as a full row.
pub const CARD_LINE_HEIGHT: f32 = 22.0;

static MONO_FAMILY: OnceLock<SharedString> = OnceLock::new();
static UI_FAMILY: OnceLock<SharedString> = OnceLock::new();

/// Sets the fonts that the text helpers use. Call it one time, after the theme is initialized.
pub fn set_font_families(ui: SharedString, mono: SharedString) {
    let _ = UI_FAMILY.set(ui);
    let _ = MONO_FAMILY.set(mono);
}

/// The proportional font of the app. The overlays do not have the theme root, so they set it
/// themselves.
pub fn ui_family() -> SharedString {
    UI_FAMILY
        .get()
        .cloned()
        .unwrap_or_else(|| ".SystemUIFont".into())
}

fn mono_family() -> SharedString {
    MONO_FAMILY
        .get()
        .cloned()
        .unwrap_or_else(|| "monospace".into())
}

/// A static label in the proportional font.
pub fn text(content: impl Into<SharedString>, size: f32, color: Color) -> Div {
    div()
        .text_size(px(size))
        .text_color(color)
        .child(content.into())
}

/// A live value in monospace, so that its width does not change when its digits change. Use it for
/// all values from telemetry.
pub fn num(content: impl Into<SharedString>, size: f32, color: Color) -> Div {
    text(content, size, color).font_family(mono_family())
}

/// A bold section heading.
pub fn heading(content: impl Into<SharedString>, size: f32, color: Color) -> Div {
    text(content, size, color).font_weight(FontWeight::BOLD)
}

/// A frame with a fill, a border and an inner margin.
pub fn frame(fill: Color, border: Option<(f32, Color)>, padding: f32) -> Div {
    let frame = div().bg(fill).p(px(padding));
    match border {
        Some((width, color)) => frame.border(px(width)).border_color(color),
        None => frame,
    }
}

/// A rounded section box of the Options page and the info pages.
pub fn section(content: impl IntoElement) -> Div {
    frame(SECTION_BACKGROUND_COLOR, None, 16.0)
        .rounded(px(8.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(content)
}

/// A row of exactly `height`, which keeps its space when it has no content.
///
/// The height is a maximum and a minimum, so that a long string cannot make the row taller and
/// move the layout below it.
pub fn reserved_row(height: f32, content: Option<impl IntoElement>) -> Div {
    let row = div()
        .h(px(height))
        .w_full()
        .overflow_hidden()
        .flex()
        .items_center();
    match content {
        Some(content) => row.child(content),
        None => row,
    }
}

/// A horizontal bar that is filled to `fraction` (0.0..=1.0), with centered text on it.
pub fn progress_bar(
    fraction: f32,
    label: impl Into<SharedString>,
    fill: Color,
    height: f32,
) -> Div {
    div()
        .relative()
        .w_full()
        .h(px(height))
        .bg(BLACK)
        .rounded(px(2.0))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(relative(fraction.clamp(0.0, 1.0)))
                .bg(fill),
        )
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(text(label, 12.0, WHITE)),
        )
}

/// The fraction of `total` that `value` is, clamped to 0.0..=1.0. A total of 0 gives 0.0.
pub fn fraction_of(value: f32, total: f32) -> f32 {
    if total > 0.0 {
        (value / total).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The value if it is available, or a dash if it is not. A table column with a value in each cell
/// does not change size when the values arrive.
pub fn dash_or(available: bool, value: impl FnOnce() -> String) -> String {
    if available { value() } else { "-".to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn rgb_is_opaque() {
        assert_eq!(Color::rgb(1, 2, 3).alpha(), 255);
        assert_eq!(Color::rgb(1, 2, 3), Color(0x010203ff));
    }

    #[test]
    fn faded_scales_only_the_alpha() {
        let color = Color::rgb(40, 40, 50).faded(0.5);
        assert_eq!(color.0 & !0xff, Color::rgb(40, 40, 50).0 & !0xff);
        assert_eq!(color.alpha(), 128);
    }

    #[test]
    fn faded_clamps_the_factor() {
        assert_eq!(WHITE.faded(2.0), WHITE);
        assert_eq!(WHITE.faded(-1.0).alpha(), 0);
    }

    #[test]
    fn opaque_card_fill_is_the_card_background() {
        assert_eq!(CardFill::Opaque.card_background(), CARD_BACKGROUND_COLOR);
    }

    #[test]
    fn translucent_card_fill_is_partly_clear() {
        let alpha = CardFill::Translucent.card_background().alpha();
        assert!(alpha > 0 && alpha < u8::MAX, "alpha = {alpha}");
    }

    #[test]
    fn fraction_of_a_zero_total_is_zero() {
        assert_eq!(fraction_of(5.0, 0.0), 0.0);
        assert_eq!(fraction_of(5.0, -1.0), 0.0);
    }

    #[test]
    fn dash_or_shows_a_dash_without_data() {
        assert_eq!(dash_or(false, || "1.0".into()), "-");
        assert_eq!(dash_or(true, || "1.0".into()), "1.0");
    }

    proptest! {
        #[test]
        fn fraction_of_stays_in_range(value in -1e6f32..1e6, total in -1e6f32..1e6) {
            let f = fraction_of(value, total);
            prop_assert!((0.0..=1.0).contains(&f));
        }

        #[test]
        fn faded_never_increases_alpha(level in 0u8..=255, factor in -2.0f32..2.0) {
            let color = Color::gray(level).faded(0.5);
            prop_assert!(color.faded(factor).alpha() <= color.alpha());
        }
    }
}
