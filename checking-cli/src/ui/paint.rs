//! Drawing in a `canvas` element: shapes, lines and text at pixel positions.
//!
//! The charts, the minimap, the radar strips and the lap fuel scale need free drawing. This wrapper
//! keeps that code short and gives text an anchor point, so that a label can be centered or
//! right-aligned on a coordinate.

use gpui::{
    App, BorderStyle, Bounds, PathBuilder, Pixels, Point, SharedString, TextAlign, TextRun, Window,
    font, point, px, quad, size,
};

use super::Color;

/// The point of a text box that goes on the given position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    LeftTop,
    LeftCenter,
    LeftBottom,
    CenterTop,
    CenterCenter,
    RightTop,
    RightCenter,
    RightBottom,
}

impl Anchor {
    /// The top left corner of a `width` x `height` box whose anchor point is at `(x, y)`.
    pub fn origin(self, x: f32, y: f32, width: f32, height: f32) -> (f32, f32) {
        let left = match self {
            Anchor::LeftTop | Anchor::LeftCenter | Anchor::LeftBottom => x,
            Anchor::CenterTop | Anchor::CenterCenter => x - width / 2.0,
            Anchor::RightTop | Anchor::RightCenter | Anchor::RightBottom => x - width,
        };
        let top = match self {
            Anchor::LeftTop | Anchor::CenterTop | Anchor::RightTop => y,
            Anchor::LeftCenter | Anchor::CenterCenter | Anchor::RightCenter => y - height / 2.0,
            Anchor::LeftBottom | Anchor::RightBottom => y - height,
        };
        (left, top)
    }
}

/// Line height of painted text, as a multiple of the font size.
const LINE_HEIGHT_FACTOR: f32 = 1.2;

pub struct Painter<'a> {
    window: &'a mut Window,
    cx: &'a mut App,
}

impl<'a> Painter<'a> {
    pub fn new(window: &'a mut Window, cx: &'a mut App) -> Self {
        Self { window, cx }
    }

    pub fn rect_filled(&mut self, bounds: Bounds<Pixels>, radius: f32, color: Color) {
        self.window.paint_quad(quad(
            bounds,
            px(radius),
            color,
            px(0.0),
            Color::gray(0).faded(0.0),
            BorderStyle::default(),
        ));
    }

    pub fn rect_stroke(&mut self, bounds: Bounds<Pixels>, radius: f32, width: f32, color: Color) {
        self.window.paint_quad(quad(
            bounds,
            px(radius),
            Color::gray(0).faded(0.0),
            px(width),
            color,
            BorderStyle::default(),
        ));
    }

    pub fn circle(
        &mut self,
        center: Point<Pixels>,
        radius: f32,
        fill: Color,
        stroke: Option<(f32, Color)>,
    ) {
        let bounds = Bounds::new(
            point(center.x - px(radius), center.y - px(radius)),
            size(px(2.0 * radius), px(2.0 * radius)),
        );
        let (width, color) = stroke.unwrap_or((0.0, fill));
        self.window.paint_quad(quad(
            bounds,
            px(radius),
            fill,
            px(width),
            color,
            BorderStyle::default(),
        ));
    }

    pub fn line(&mut self, from: Point<Pixels>, to: Point<Pixels>, width: f32, color: Color) {
        self.polyline(&[from, to], width, color);
    }

    pub fn polyline(&mut self, points: &[Point<Pixels>], width: f32, color: Color) {
        self.stroke(PathBuilder::stroke(px(width)), points, color);
    }

    /// A polyline with dashes of `dash` px and gaps of the same length.
    pub fn dashed_polyline(
        &mut self,
        points: &[Point<Pixels>],
        width: f32,
        dash: f32,
        color: Color,
    ) {
        let builder = PathBuilder::stroke(px(width)).dash_array(&[px(dash)]);
        self.stroke(builder, points, color);
    }

    fn stroke(&mut self, mut builder: PathBuilder, points: &[Point<Pixels>], color: Color) {
        let [first, rest @ ..] = points else {
            return;
        };
        if rest.is_empty() {
            return;
        }
        builder.move_to(*first);
        for p in rest {
            builder.line_to(*p);
        }
        if let Ok(path) = builder.build() {
            self.window.paint_path(path, color);
        }
    }

    /// Draws one line of text whose `anchor` point is at `position`. Returns the width of the text.
    pub fn text(
        &mut self,
        position: Point<Pixels>,
        anchor: Anchor,
        content: impl Into<SharedString>,
        font_size: f32,
        color: Color,
    ) -> f32 {
        let content: SharedString = content.into();
        if content.is_empty() {
            return 0.0;
        }
        let run = TextRun {
            len: content.len(),
            font: font(super::ui_family()),
            color: color.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = self
            .window
            .text_system()
            .shape_line(content, px(font_size), &[run], None);
        let line_height = font_size * LINE_HEIGHT_FACTOR;
        let width = f32::from(shaped.width);
        let (left, top) = anchor.origin(
            f32::from(position.x),
            f32::from(position.y),
            width,
            line_height,
        );
        let _ = shaped.paint(
            point(px(left), px(top)),
            px(line_height),
            TextAlign::Left,
            None,
            self.window,
            self.cx,
        );
        width
    }
}

/// A point from `f32` pixel coordinates.
pub fn pt(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

/// A rectangle from its corners in `f32` pixel coordinates.
pub fn rect(left: f32, top: f32, right: f32, bottom: f32) -> Bounds<Pixels> {
    Bounds::new(
        pt(left, top),
        size(px((right - left).max(0.0)), px((bottom - top).max(0.0))),
    )
}

/// The left, top, right and bottom edges of `bounds`, in `f32`.
pub fn edges(bounds: Bounds<Pixels>) -> (f32, f32, f32, f32) {
    let left = f32::from(bounds.origin.x);
    let top = f32::from(bounds.origin.y);
    (
        left,
        top,
        left + f32::from(bounds.size.width),
        top + f32::from(bounds.size.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_origin_places_each_corner_on_the_point() {
        let (w, h) = (20.0, 10.0);
        assert_eq!(Anchor::LeftTop.origin(100.0, 50.0, w, h), (100.0, 50.0));
        assert_eq!(Anchor::CenterCenter.origin(100.0, 50.0, w, h), (90.0, 45.0));
        assert_eq!(Anchor::RightBottom.origin(100.0, 50.0, w, h), (80.0, 40.0));
        assert_eq!(Anchor::RightCenter.origin(100.0, 50.0, w, h), (80.0, 45.0));
        assert_eq!(Anchor::CenterTop.origin(100.0, 50.0, w, h), (90.0, 50.0));
        assert_eq!(Anchor::LeftBottom.origin(100.0, 50.0, w, h), (100.0, 40.0));
    }

    #[test]
    fn rect_never_has_a_negative_size() {
        let r = rect(10.0, 10.0, 5.0, 5.0);
        assert_eq!(r.size.width, px(0.0));
        assert_eq!(r.size.height, px(0.0));
    }

    #[test]
    fn edges_is_the_inverse_of_rect() {
        assert_eq!(edges(rect(1.0, 2.0, 30.0, 40.0)), (1.0, 2.0, 30.0, 40.0));
    }
}
