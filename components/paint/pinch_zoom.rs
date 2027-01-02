/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use embedder_traits::Scroll;
use euclid::{Point2D, Rect, Scale, Transform2D, Vector2D};
use paint_api::PinchZoomInfos;
use style_traits::CSSPixel;
use webrender_api::units::{DevicePixel, DevicePoint, DeviceRect, DeviceSize, DeviceVector2D};

/// A [`PinchZoom`] describes the pinch zoom viewport of a `WebView`. This is used to
/// track the current pinch zoom transformation and to clamp all pinching and panning
/// to the unscaled `WebView` viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PinchZoom {
    zoom_factor: f32,
    transform: Transform2D<f32, DevicePixel, DevicePixel>,
    unscaled_viewport_size: DeviceSize,
}

impl PinchZoom {
    pub(crate) fn new(webview_rect: DeviceRect) -> Self {
        Self {
            zoom_factor: 1.0,
            unscaled_viewport_size: webview_rect.size(),
            transform: Transform2D::identity(),
        }
    }

    pub(crate) fn transform(&self) -> Transform2D<f32, DevicePixel, DevicePixel> {
        self.transform
    }

    pub(crate) fn zoom_factor(&self) -> Scale<f32, DevicePixel, DevicePixel> {
        Scale::new(self.zoom_factor)
    }

    pub(crate) fn resize_unscaled_viewport(&mut self, webview_rect: DeviceRect) {
        self.unscaled_viewport_size = webview_rect.size();
        // A smaller viewport may leave the offset outside of it.
        self.set_transform(self.transform);
    }

    /// The boundary of the pinch zoom viewport relative to the unscaled viewport. For the
    /// script's `VisualViewport` interface and calculations (such as scroll).
    fn pinch_zoom_rect_relative_to_unscaled_viewport(&self) -> Rect<f32, DevicePixel> {
        let rect = Rect::new(
            Point2D::origin(),
            self.unscaled_viewport_size.to_vector().to_size(),
        )
        .cast_unit();
        let mut rect = self
            .transform
            .inverse()
            .expect("Should always be able to invert provided transform")
            .outer_transformed_rect(&rect);
        rect.size = self.viewport_size();
        rect
    }

    /// The size of the pinch zoom viewport, relative to the unscaled viewport. It follows from
    /// the zoom alone: taken from transformed corners, its last digits would change with the
    /// offset, and script would get a `resize` or a `scroll` when only the page moved.
    fn viewport_size(&self) -> DeviceSize {
        self.unscaled_viewport_size / self.zoom_factor
    }

    fn set_transform(&mut self, transform: Transform2D<f32, DevicePixel, DevicePixel>) {
        let origin = transform
            .inverse()
            .expect("Should always be able to invert provided transform")
            .transform_point(Point2D::origin())
            .clamp(
                Point2D::origin(),
                (self.unscaled_viewport_size - self.viewport_size())
                    .to_vector()
                    .to_point(),
            );
        self.transform = Transform2D::identity()
            .then_translate(Vector2D::new(-origin.x, -origin.y))
            .then_scale(self.zoom_factor, self.zoom_factor);
    }

    pub(crate) fn set_zoom(&mut self, new_factor: f32, new_center: DevicePoint) {
        if new_factor <= 1.0 {
            self.zoom_factor = 1.0; // Update the zoom factor to 1.0 to avoid precision issues when zooming back in after zooming out fully.
            self.transform = Transform2D::identity();
            return;
        }

        let old_factor = std::mem::replace(&mut self.zoom_factor, new_factor);

        let magnification = self.zoom_factor / old_factor;
        let transform = self
            .transform
            .then_translate(Vector2D::new(-new_center.x, -new_center.y))
            .then_scale(magnification, magnification)
            .then_translate(Vector2D::new(new_center.x, new_center.y));
        self.set_transform(transform);
    }

    /// Pan the pinch zoom viewoprt by the given [`Scroll`] and if it is a delta,
    /// modify the delta to reflect the remaining unused scroll delta.
    pub(crate) fn pan(&mut self, scroll: &mut Scroll, scale: Scale<f32, CSSPixel, DevicePixel>) {
        let remaining = self.pan_with_device_scroll(*scroll, scale);

        if let Scroll::Delta(delta) = scroll {
            *delta = remaining.into();
        }
    }

    /// Pan the pinch zoom viewport by the given delta and return the remaining device
    /// pixel value that was unused.
    pub(crate) fn pan_with_device_scroll(
        &mut self,
        scroll: Scroll,
        scale: Scale<f32, CSSPixel, DevicePixel>,
    ) -> DeviceVector2D {
        let current_viewport = Rect::new(
            Point2D::origin(),
            self.unscaled_viewport_size.to_vector().to_size(),
        );
        let layout_viewport_in_device_pixels =
            self.transform.outer_transformed_rect(&current_viewport);
        let max_viewport_offset = -(layout_viewport_in_device_pixels.size -
            self.unscaled_viewport_size.to_vector().to_size());
        let max_delta = layout_viewport_in_device_pixels.origin - max_viewport_offset;

        let delta = match scroll {
            Scroll::Delta(delta) => delta.as_device_vector(scale),
            Scroll::Start => DeviceVector2D::new(0.0, max_delta.y),
            Scroll::End => DeviceVector2D::new(0.0, -layout_viewport_in_device_pixels.origin.y),
        };

        let mut remaining = Vector2D::zero();
        if delta.x < 0.0 {
            remaining.x = (delta.x - layout_viewport_in_device_pixels.origin.x).min(0.0);
        }
        if delta.y < 0.0 {
            remaining.y = (delta.y - layout_viewport_in_device_pixels.origin.y).min(0.0);
        }
        if delta.x > 0.0 {
            remaining.x = (delta.x - max_delta.x).max(0.0);
        }
        if delta.y > 0.0 {
            remaining.y = (delta.y - max_delta.y).max(0.0);
        }

        self.set_transform(
            self.transform
                .then_translate(Vector2D::new(-delta.x, -delta.y)),
        );

        remaining
    }

    /// Get the [`PinchZoomInfos`] from this [`PinchZoom`] state.
    pub(crate) fn get_pinch_zoom_infos_for_script(
        &self,
        viewport_scale: Scale<f32, CSSPixel, DevicePixel>,
    ) -> PinchZoomInfos {
        PinchZoomInfos {
            zoom_factor: Scale::new(self.zoom_factor),
            rect: self.pinch_zoom_rect_relative_to_unscaled_viewport() / viewport_scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use embedder_traits::WebViewVector;

    use super::*;

    /// A scroll that only moves the page, with the pinch zoom viewport at its end, changes
    /// nothing that script reads of the `VisualViewport`, not even in the last digits.
    #[test]
    fn test_pan_at_the_end_leaves_the_visual_viewport_as_it_is() {
        for (width, height) in [(1900., 1000.), (1280., 940.), (1280., 720.)] {
            for zoom in [1.0, 1.5, 3.0] {
                let rect = DeviceRect::from_size(DeviceSize::new(width, height));
                let mut pinch_zoom = PinchZoom::new(rect);
                pinch_zoom.set_zoom(zoom, DevicePoint::zero());
                let css_scale = Scale::new(1.0);
                let mut pan = |x, y| {
                    pinch_zoom.pan_with_device_scroll(
                        Scroll::Delta(WebViewVector::Device(DeviceVector2D::new(x, y))),
                        css_scale,
                    );
                    pinch_zoom.get_pinch_zoom_infos_for_script(css_scale)
                };

                let at_end = pan(100000., 100000.);
                for step in 0..1000 {
                    let delta = 0.1 + (step % 97) as f32 * 0.613;
                    let infos = pan(delta, delta);
                    assert_eq!(
                        (infos.rect, infos.zoom_factor),
                        (at_end.rect, at_end.zoom_factor),
                        "{width}x{height} at {zoom}, step {step}"
                    );
                }
            }
        }
    }
}
