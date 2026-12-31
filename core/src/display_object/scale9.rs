//! 9-slice scaling (`DisplayObject.scale9Grid` and the `DefineScalingGrid` tag).
//!
//! The grid splits an object into nine cells. When the object is scaled, the corners keep their
//! size, the edges stretch along one axis, and only the center stretches along both.
//!
//! This is implemented by moving the points of the object's shapes, instead of by drawing the
//! object once per cell. The object's own scale is baked into those points, so a sliced shape is
//! drawn with that scale taken out of its transform.
//!
//! As in Flash Player, only an object's own drawing and the static shapes placed directly in it
//! are sliced. Everything else in it scales normally, as does an object that is rotated or skewed.

use crate::display_object::{BoundsMode, DisplayObject, TDisplayObject};
use ruffle_render::matrix::Matrix;
use ruffle_render::shape_utils::{DistilledShape, DrawCommand, DrawPath};
use std::borrow::Cow;
use swf::{FillStyle, Gradient, Point, Rectangle, Twips};

/// A part of an axis on which the mapping is linear.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    source: f64,
    target: f64,
    slope: f64,
}

/// Maps one axis of an object to the same axis with the object's scale applied.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Axis([Segment; 3]);

impl Axis {
    /// All parameters except for the scale are in twips.
    /// Returns `None` if the grid isn't inside of the bounds.
    fn new(min: Twips, max: Twips, grid_min: Twips, grid_max: Twips, scale: f64) -> Option<Self> {
        let [min, max, grid_min, grid_max] =
            [min, max, grid_min, grid_max].map(|value| f64::from(value.get()));
        if !(min <= grid_min && grid_min < grid_max && grid_max <= max) {
            return None;
        }

        let size = (max - min) * scale;
        let borders = (grid_min - min) + (max - grid_max);
        // If there isn't enough space for the borders, shrink them and drop the center.
        let border_scale = if borders > size { size / borders } else { 1.0 };
        let center_scale = (size - borders * border_scale) / (grid_max - grid_min);

        let start = min * scale;
        let center = start + (grid_min - min) * border_scale;
        let end = center + (grid_max - grid_min) * center_scale;
        Some(Self([
            Segment {
                source: min,
                target: start,
                slope: border_scale,
            },
            Segment {
                source: grid_min,
                target: center,
                slope: center_scale,
            },
            Segment {
                source: grid_max,
                target: end,
                slope: border_scale,
            },
        ]))
    }

    fn map(&self, value: f64) -> f64 {
        let [first, center, last] = &self.0;
        let segment = if value < center.source {
            first
        } else if value < last.source {
            center
        } else {
            last
        };
        segment.target + (value - segment.source) * segment.slope
    }

    fn unmap(&self, value: f64) -> f64 {
        let [first, center, last] = &self.0;
        let segment = if value < center.target {
            first
        } else if value < last.target {
            center
        } else {
            last
        };
        if segment.slope == 0.0 {
            segment.source
        } else {
            segment.source + (value - segment.target) / segment.slope
        }
    }

    /// The scale and offset that map the given range like `map` does, at least at its ends.
    /// This is exact everywhere if the range is within one cell.
    fn linear(&self, min: Twips, max: Twips) -> (f64, f64) {
        let (min, max) = (f64::from(min.get()), f64::from(max.get()));
        let start = self.map(min);
        let scale = if max > min {
            (self.map(max) - start) / (max - min)
        } else {
            1.0
        };
        (scale, start - min * scale)
    }
}

/// How to slice a shape in an object that has a scaling grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Scale9 {
    x: Axis,
    y: Axis,

    /// The absolute scale of the object that has the grid.
    scale: (f32, f32),

    /// From the shape to the object that has the grid.
    shape_matrix: Matrix,
    inverse_shape_matrix: Matrix,
}

impl Scale9 {
    /// The slicing that applies to the drawing of `object`, if it has a grid.
    pub fn for_drawing(object: DisplayObject<'_>) -> Option<Self> {
        Self::new(object, Matrix::IDENTITY)
    }

    /// The slicing that applies to a static shape, if the object it's in has a grid.
    /// Also returns the object that has the grid.
    pub fn for_static_shape(shape: DisplayObject<'_>) -> Option<(DisplayObject<'_>, Self)> {
        let parent = shape.parent()?;
        Some((parent, Self::new(parent, shape.base().matrix())?))
    }

    fn new(owner: DisplayObject<'_>, shape_matrix: Matrix) -> Option<Self> {
        let grid = owner.scaling_grid();
        if !grid.is_valid() {
            return None;
        }

        let Matrix { a, b, c, d, .. } = owner.base().matrix();
        let scale = (a.abs(), d.abs());
        if b != 0.0 || c != 0.0 || scale == (1.0, 1.0) || scale.0 == 0.0 || scale.1 == 0.0 {
            return None;
        }
        if owner.scroll_rect().is_some() {
            // The bounds are those of the scroll rect, not of the content.
            return None;
        }

        let bounds = owner.bounds_with_transform(&Matrix::IDENTITY, BoundsMode::Engine);
        if !bounds.is_valid() {
            return None;
        }

        Some(Self {
            x: Axis::new(
                bounds.x_min,
                bounds.x_max,
                grid.x_min,
                grid.x_max,
                scale.0.into(),
            )?,
            y: Axis::new(
                bounds.y_min,
                bounds.y_max,
                grid.y_min,
                grid.y_max,
                scale.1.into(),
            )?,
            scale,
            shape_matrix,
            inverse_shape_matrix: shape_matrix.inverse()?,
        })
    }

    /// The matrix to draw the sliced shape with, given the one for the original shape.
    pub fn render_matrix(&self, matrix: Matrix) -> Matrix {
        matrix
            * self.inverse_shape_matrix
            * Matrix::scale(self.scale.0.recip(), self.scale.1.recip())
    }

    /// Finds the point of the original shape that is drawn where `point` would be without slicing.
    pub fn unslice(&self, point: Point<Twips>) -> Point<Twips> {
        let point = self.shape_matrix * point;
        let x = f64::from(point.x.get()) * f64::from(self.scale.0);
        let y = f64::from(point.y.get()) * f64::from(self.scale.1);
        self.inverse_shape_matrix * Point::new(round(self.x.unmap(x)), round(self.y.unmap(y)))
    }

    pub fn slice(&self, shape: DistilledShape<'_>) -> DistilledShape<'static> {
        DistilledShape {
            paths: shape
                .paths
                .into_iter()
                .map(|path| self.slice_path(path))
                .collect(),
            shape_bounds: self.slice_rectangle(shape.shape_bounds),
            edge_bounds: self.slice_rectangle(shape.edge_bounds),
            id: shape.id,
        }
    }

    fn slice_point(&self, point: Point<Twips>) -> Point<Twips> {
        let point = self.shape_matrix * point;
        Point::new(
            round(self.x.map(point.x.get().into())),
            round(self.y.map(point.y.get().into())),
        )
    }

    fn slice_rectangle(&self, rectangle: Rectangle<Twips>) -> Rectangle<Twips> {
        if !rectangle.is_valid() {
            return rectangle;
        }
        let bounds = self.shape_matrix * rectangle;
        Rectangle {
            x_min: round(self.x.map(bounds.x_min.get().into())),
            x_max: round(self.x.map(bounds.x_max.get().into())),
            y_min: round(self.y.map(bounds.y_min.get().into())),
            y_max: round(self.y.map(bounds.y_max.get().into())),
        }
    }

    fn slice_path(&self, path: DrawPath<'_>) -> DrawPath<'static> {
        match path {
            DrawPath::Stroke {
                style,
                is_closed,
                commands,
            } => {
                // Slicing doesn't change the width of strokes.
                let shape_scale = self.shape_matrix.determinant().abs().sqrt();
                let width = Twips::from_pixels(style.width().to_pixels() * f64::from(shape_scale));
                let fill = self.slice_fill(style.fill_style(), &commands);
                DrawPath::Stroke {
                    style: Cow::Owned(style.into_owned().with_width(width).with_fill_style(fill)),
                    is_closed,
                    commands: self.slice_commands(commands),
                }
            }
            DrawPath::Fill {
                style,
                commands,
                winding_rule,
            } => DrawPath::Fill {
                style: Cow::Owned(self.slice_fill(&style, &commands)),
                commands: self.slice_commands(commands),
                winding_rule,
            },
        }
    }

    fn slice_commands(&self, commands: Vec<DrawCommand>) -> Vec<DrawCommand> {
        commands
            .into_iter()
            .map(|command| match command {
                DrawCommand::MoveTo(point) => DrawCommand::MoveTo(self.slice_point(point)),
                DrawCommand::LineTo(point) => DrawCommand::LineTo(self.slice_point(point)),
                DrawCommand::QuadraticCurveTo { control, anchor } => {
                    DrawCommand::QuadraticCurveTo {
                        control: self.slice_point(control),
                        anchor: self.slice_point(anchor),
                    }
                }
                DrawCommand::CubicCurveTo {
                    control_a,
                    control_b,
                    anchor,
                } => DrawCommand::CubicCurveTo {
                    control_a: self.slice_point(control_a),
                    control_b: self.slice_point(control_b),
                    anchor: self.slice_point(anchor),
                },
            })
            .collect()
    }

    /// Gradients and bitmaps can't be bent, so they stretch evenly over the path they fill. The
    /// skins made by Flex's compiler have a path for each cell, so that they are sliced exactly.
    fn slice_fill(&self, style: &FillStyle, commands: &[DrawCommand]) -> FillStyle {
        let slice_gradient = |gradient: &Gradient| Gradient {
            matrix: self.slice_fill_matrix(gradient.matrix, commands),
            ..gradient.clone()
        };
        match style {
            FillStyle::Color(color) => FillStyle::Color(*color),
            FillStyle::LinearGradient(gradient) => {
                FillStyle::LinearGradient(slice_gradient(gradient))
            }
            FillStyle::RadialGradient(gradient) => {
                FillStyle::RadialGradient(slice_gradient(gradient))
            }
            FillStyle::FocalGradient {
                gradient,
                focal_point,
            } => FillStyle::FocalGradient {
                gradient: slice_gradient(gradient),
                focal_point: *focal_point,
            },
            FillStyle::Bitmap {
                id,
                matrix,
                is_smoothed,
                is_repeating,
            } => FillStyle::Bitmap {
                id: *id,
                matrix: self.slice_fill_matrix(*matrix, commands),
                is_smoothed: *is_smoothed,
                is_repeating: *is_repeating,
            },
        }
    }

    fn slice_fill_matrix(&self, matrix: swf::Matrix, commands: &[DrawCommand]) -> swf::Matrix {
        let bounds =
            commands
                .iter()
                .fold(Rectangle::default(), |bounds: Rectangle<Twips>, command| {
                    bounds.encompass(self.shape_matrix * command.end_point())
                });
        if !bounds.is_valid() {
            return matrix;
        }

        let (scale_x, x) = self.x.linear(bounds.x_min, bounds.x_max);
        let (scale_y, y) = self.y.linear(bounds.y_min, bounds.y_max);
        let slice = Matrix::create_box(scale_x as f32, scale_y as f32, round(x), round(y));
        (slice * self.shape_matrix * Matrix::from(matrix)).into()
    }
}

fn round(twips: f64) -> Twips {
    Twips::new(twips.round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An axis from 0 to 18 pixels, of which the pixel from 9 to 10 stretches.
    fn axis(scale: f64) -> Axis {
        let [min, max, grid_min, grid_max] = [0, 18, 9, 10].map(Twips::from_pixels_i32);
        Axis::new(min, max, grid_min, grid_max, scale).unwrap()
    }

    #[test]
    fn borders_keep_their_size() {
        let axis = axis(5.0);
        assert_eq!(axis.map(0.0), 0.0);
        assert_eq!(axis.map(180.0), 180.0);
        assert_eq!(axis.map(200.0), 1800.0 - 160.0);
        assert_eq!(axis.map(360.0), 1800.0);
    }

    #[test]
    fn borders_shrink_if_there_is_no_space() {
        let axis = axis(0.5);
        assert_eq!(axis.map(0.0), 0.0);
        assert!((axis.map(180.0) - axis.map(200.0)).abs() < 1e-9);
        assert!((axis.map(360.0) - 180.0).abs() < 1e-9);
    }

    #[test]
    fn unmap_reverses_map() {
        let axis = axis(5.0);
        for value in [-20.0, 0.0, 100.0, 180.0, 190.0, 200.0, 300.0, 400.0] {
            assert!((axis.unmap(axis.map(value)) - value).abs() < 1e-9);
        }
    }

    #[test]
    fn grid_must_be_inside_bounds() {
        let new = |grid_min, grid_max| {
            let [min, max, grid_min, grid_max] =
                [0, 18, grid_min, grid_max].map(Twips::from_pixels_i32);
            Axis::new(min, max, grid_min, grid_max, 2.0)
        };
        assert!(new(0, 18).is_some());
        assert!(new(9, 9).is_none());
        assert!(new(-1, 9).is_none());
        assert!(new(9, 19).is_none());
    }
}
