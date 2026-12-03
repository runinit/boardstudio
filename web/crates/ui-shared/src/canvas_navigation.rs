//! Shared canvas navigation state and the behavior that owns camera gestures.

use boardstudio_model::model::Vec2;
use boardstudio_web_ui_model::svg_coordinates::PointerLocation;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

use crate::dom::{self, SvgElement};

#[derive(Clone)]
pub struct CanvasNavigationState {
    surface_size: Signal<(f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomTarget {
    pub center: Vec2,
    pub zoom: f64,
}

pub fn use_canvas_navigation_state() -> CanvasNavigationState {
    CanvasNavigationState {
        surface_size: use_signal(|| (1.0, 1.0)),
    }
}

impl CanvasNavigationState {
    pub fn surface_size(&self) -> Signal<(f64, f64)> {
        self.surface_size
    }

    pub fn mount_handler(
        surface_size: Signal<(f64, f64)>,
        runtime: Rc<boardstudio_web_runtime::runtime::Runtime>,
        svg: Rc<RefCell<Option<SvgElement>>>,
        focus_placement: bool,
        measure_now: bool,
    ) -> impl FnMut(MountedEvent) {
        let mut surface_size = surface_size;
        move |event: MountedEvent| {
            if let Some(element) = dom::mounted_svg_element(&event.data()) {
                let handle = dom::Element::from(element.clone());
                runtime.surface(handle.clone());
                if focus_placement {
                    dom::focus_prevent_scroll(&handle);
                }
                if measure_now && let Some((_, _, width, height)) = dom::client_rect(&handle) {
                    let next = (width, height);
                    if *surface_size.peek() != next {
                        surface_size.set(next);
                    }
                }
                *svg.borrow_mut() = Some(element);
            }
        }
    }

    /// Apply a pan gesture's accumulated camera delta without ending it, so the
    /// canvas follows the pointer while it drags. The active pan payload lives in
    /// `CanvasInteraction`; navigation only applies the camera math here.
    pub fn step_pan(
        &self,
        runtime: &Rc<boardstudio_web_runtime::runtime::Runtime>,
        svg: &Rc<RefCell<Option<SvgElement>>>,
        start_camera: Vec2,
        origin_px: (f64, f64),
        client_px: (f64, f64),
        view_box: (f64, f64),
    ) {
        let Some(element) = svg.borrow().clone() else {
            return;
        };
        let handle = dom::Element::from(element);
        if let Some((_, _, width, height)) = dom::client_rect(&handle)
            && width > 0.0
            && height > 0.0
        {
            let scale = (width / view_box.0).min(height / view_box.1);
            if let Some(center) = Self::pan_center(
                start_camera,
                (client_px.0 - origin_px.0, client_px.1 - origin_px.1),
                scale,
            ) {
                let camera = runtime.model().camera;
                let _ = runtime.set_camera(center, camera.zoom);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PanStep {
    pub start_camera: Vec2,
    pub origin_px: (f64, f64),
    pub client_px: (f64, f64),
    pub view_box: (f64, f64),
}

impl CanvasNavigationState {
    /// Finish a pan gesture: apply its final camera delta and release the pointer.
    pub fn finish_pan(
        &self,
        runtime: &Rc<boardstudio_web_runtime::runtime::Runtime>,
        svg: &Rc<RefCell<Option<SvgElement>>>,
        pan: PanStep,
        pointer_id: i32,
    ) {
        self.step_pan(
            runtime,
            svg,
            pan.start_camera,
            pan.origin_px,
            pan.client_px,
            pan.view_box,
        );
        if let Some(element) = svg.borrow().as_ref() {
            dom::release_pointer(&dom::Element::from(element.clone()), pointer_id);
        }
    }

    pub fn pan_center(start: Vec2, client_delta: (f64, f64), scale: f64) -> Option<Vec2> {
        (scale.is_finite() && scale > 0.0).then_some(Vec2 {
            x: start.x - client_delta.0 / scale,
            y: start.y + client_delta.1 / scale,
        })
    }

    pub fn apply_zoom_target(
        runtime: &Rc<boardstudio_web_runtime::runtime::Runtime>,
        target: ZoomTarget,
    ) {
        let _ = runtime.set_camera(target.center, target.zoom);
    }

    pub fn zoom_center_at(
        (min_x, max_x, min_y, max_y): (f64, f64, f64, f64),
        location: PointerLocation,
        zoom: f64,
    ) -> Vec2 {
        // Single copy of the anchor math lives in layout_camera so burst
        // coalescing stays unit-testable on every target.
        super::layout_camera::zoom_center_for_anchor(
            (min_x, max_x, min_y, max_y),
            super::layout_camera::WheelAnchor {
                world: location.world,
                x_fraction: location.x_fraction,
                y_fraction: location.y_fraction,
            },
            zoom,
        )
    }
}

#[cfg(test)]
mod behavior_tests;
