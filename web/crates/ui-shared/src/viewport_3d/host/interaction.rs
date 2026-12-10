use super::*;
use crate::dom;
use crate::viewport_3d::camera::{CameraDragTool, crossed_drag_threshold, wheel_zoom};
use dioxus::html::input_data::MouseButton;

pub(super) struct ViewportInteraction {
    pub host: Rc<RefCell<Option<Rc<RendererPageHost>>>>,
    pub canvas: Rc<RefCell<Option<dom::Element>>>,
    pub pointer: Rc<RefCell<Option<PointerOwner>>>,
    pub drag_tool: Signal<CameraDragTool>,
    pub space_held: Rc<Cell<bool>>,
    pub owner: Rc<ViewerOwner>,
    pub identity: ViewerIdentity,
    pub source: SourceGuard,
    pub applied: Rc<RefCell<Option<ViewerIdentity>>>,
    pub handles: Vec<ViewportHandle>,
    pub handle_projection: Option<CaseHandleProjection>,
    pub on_signal: EventHandler<ScopedViewerSignal>,
    pub status: Signal<String>,
    pub bridge: Option<Viewport3dControlBridge>,
    pub enable_hover: bool,
    pub last_hovered: Rc<RefCell<Option<String>>>,
    /// Bumped by every user camera command so a running morph yields to it.
    pub morph_token: Rc<Cell<u64>>,
}

impl ViewportInteraction {
    pub(super) fn bind_pointer(
        self: &Rc<Self>,
        handle: impl Fn(&Self, &PointerEvent) + 'static,
    ) -> impl Fn(PointerEvent) + 'static {
        let interaction = self.clone();
        move |event: PointerEvent| {
            handle(&interaction, &event);
        }
    }

    pub(super) fn bind_key(
        self: &Rc<Self>,
        handle: impl Fn(&Self, &KeyboardEvent) + 'static,
    ) -> impl Fn(KeyboardEvent) + 'static {
        let interaction = self.clone();
        move |event: KeyboardEvent| {
            handle(&interaction, &event);
        }
    }

    pub(super) fn bind_wheel(
        self: &Rc<Self>,
        handle: impl Fn(&Self, &WheelEvent) + 'static,
    ) -> impl Fn(WheelEvent) + 'static {
        let interaction = self.clone();
        move |event: WheelEvent| {
            handle(&interaction, &event);
        }
    }

    pub(super) fn current(&self) -> bool {
        self.owner.is_current(&self.identity)
    }

    pub(super) fn can_select(&self) -> bool {
        (self.source.0)() && self.applied.borrow().as_ref() == Some(&self.identity)
    }

    pub(super) fn emit(&self, kind: ViewerSignalKind) {
        self.owner.emit(self.on_signal, &self.identity, kind, ());
    }

    pub(super) fn fail(&self, error: String) {
        let mut status = self.status;
        status.set(error.clone());
        if (self.source.0)() {
            self.emit(ViewerSignalKind::Failed(error));
        }
    }

    fn handle_event(&self, phase: HandleGesturePhase, handle_id: String, point: Option<[f32; 3]>) {
        self.emit(ViewerSignalKind::HandleGesture {
            phase,
            handle_id,
            point,
        });
    }

    pub(super) fn cancel_capture(&self) {
        release_capture(&self.pointer, &self.canvas);
        self.set_interactive(false);
    }

    /// Forward the renderer's interactive-camera mode, which skips 2x2 SSAA
    /// while a gesture is active. Every exit/cancel path must clear it.
    fn set_interactive(&self, interactive: bool) {
        if let Some(host) = self.host.borrow().as_ref()
            && let Err(error) = host.set_interactive(interactive)
        {
            self.fail(error);
        }
    }

    fn bump_camera_revision(&self) {
        if let Some(bridge) = &self.bridge {
            bridge.bump_camera_revision();
        }
    }

    fn camera_moved(&self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.morph_token.set(self.morph_token.get().wrapping_add(1));
                self.bump_camera_revision();
            }
            Err(error) => self.fail(error),
        }
    }

    fn pick_at(&self, host: &RendererPageHost, point: (f64, f64)) -> Option<String> {
        match host.pick_at_client(point.0, point.1) {
            Ok(id) => id.filter(|id| !id.is_empty()),
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    fn update_hover(&self, next: Option<String>) {
        let mut hovered = self.last_hovered.borrow_mut();
        if *hovered != next {
            *hovered = next.clone();
            drop(hovered);
            self.emit(ViewerSignalKind::Hovered(next));
        }
    }

    pub fn pointer_leave(&self, _event: &PointerEvent) {
        if self.enable_hover && self.current() {
            self.update_hover(None);
        }
    }

    pub fn pointer_move(&self, event: &PointerEvent) {
        if !self.current() {
            return;
        }
        if self.pointer.borrow().is_some() {
            self.drag(event);
            return;
        }
        if !self.enable_hover || !self.can_select() {
            return;
        }
        // Touch has no hover: skip the CPU ray-pick when no drag is active so a
        // tap does not pay a synchronous triangle walk before it is recognized.
        if event.pointer_type() == "touch" {
            return;
        }
        let Some(host) = self.host.borrow().as_ref().cloned() else {
            return;
        };
        let (x, y) = pointer_point(event);
        match host.pick_at_client(x, y) {
            Ok(id) => self.update_hover(id.filter(|id| !id.is_empty())),
            Err(_) => self.update_hover(None),
        }
    }

    pub fn down(&self, event: &PointerEvent) {
        if !self.current() {
            return;
        }
        let touch = event.pointer_type() == "touch";
        if self.pointer.borrow().is_some() {
            // A second touch promotes a single-finger orbit/pan into a pinch,
            // which is the only way mobile users can zoom or two-finger pan.
            if touch {
                self.promote_to_pinch(event);
            }
            return;
        }
        let Some(button @ (MouseButton::Primary | MouseButton::Auxiliary | MouseButton::Secondary)) =
            event.trigger_button()
        else {
            return;
        };
        event.prevent_default();
        let (x, y) = pointer_point(event);
        let Some(host) = self.host.borrow().as_ref().cloned() else {
            return;
        };
        let gesture = if let Some(pan) = PointerGesture::pan(
            CameraDrag::new((x, y)),
            button,
            event.modifiers().shift(),
            self.space_held.get(),
            *self.drag_tool.peek(),
        ) {
            pan
        } else if self.handles.is_empty() {
            // No handle can be hit, so a ray-pick on pointerdown only delays the
            // first camera frame. Defer it to a clean tap's `finish`.
            PointerGesture::Orbit {
                drag: CameraDrag::new((x, y)),
                pick: OrbitPick::Deferred,
            }
        } else {
            let picked = self
                .can_select()
                .then(|| self.pick_at(&host, (x, y)))
                .flatten();
            if let Some(handle) = picked
                .as_ref()
                .and_then(|id| self.handles.iter().find(|handle| &handle.id == id))
            {
                match host.point_on_plane_at_client(x, y, handle.z) {
                    Ok(point) => {
                        self.handle_event(HandleGesturePhase::Start, handle.id.clone(), point)
                    }
                    Err(error) => {
                        self.fail(error);
                        return;
                    }
                }
                PointerGesture::Handle {
                    projection: self.handle_projection.clone(),
                    z: handle.z,
                    id: handle.id.clone(),
                }
            } else {
                PointerGesture::Orbit {
                    drag: CameraDrag::new((x, y)),
                    pick: OrbitPick::Resolved(picked),
                }
            }
        };
        let pointer_id = event.pointer_id();
        *self.pointer.borrow_mut() = Some(PointerOwner {
            identity: self.identity.clone(),
            pointer_id,
            touch,
            gesture,
        });
        if let Some(canvas) = self.canvas.borrow().as_ref()
            && let Err(error) = dom::try_capture_pointer(canvas, pointer_id)
        {
            self.fail(error);
        }
    }

    /// Promote an active single-finger touch orbit/pan into a two-finger pinch.
    /// A second pointer on a mouse gesture, a handle drag, or a third/further
    /// touch is ignored so the 2-finger pair stays stable.
    fn promote_to_pinch(&self, event: &PointerEvent) {
        let pointer_id = event.pointer_id();
        let point = pointer_point(event);
        let Some(mut active) = self.pointer.borrow_mut().take() else {
            return;
        };
        if active.identity != self.identity || !active.touch {
            *self.pointer.borrow_mut() = Some(active);
            return;
        }
        let Some(existing_last) = active.single_touch_last() else {
            // Already pinching or dragging a handle: ignore the extra finger.
            if matches!(active.gesture, PointerGesture::TouchPinchPan(_)) {
                event.prevent_default();
            }
            *self.pointer.borrow_mut() = Some(active);
            return;
        };
        event.prevent_default();
        active.gesture = PointerGesture::TouchPinchPan(TouchPinch::new(
            (active.pointer_id, existing_last),
            (pointer_id, point),
        ));
        *self.pointer.borrow_mut() = Some(active);
        if let Some(canvas) = self.canvas.borrow().as_ref()
            && let Err(error) = dom::try_capture_pointer(canvas, pointer_id)
        {
            self.fail(error);
        }
        self.set_interactive(true);
    }

    pub fn drag(&self, event: &PointerEvent) {
        if !self.current() {
            return;
        }
        let Some(host) = self.host.borrow().as_ref().cloned() else {
            return;
        };
        let Some(mut active) =
            take_pointer_for_event(&self.pointer, event.pointer_id(), &self.identity)
        else {
            return;
        };
        let point = pointer_point(event);
        match &mut active.gesture {
            PointerGesture::Orbit { drag, .. } => {
                let (dx, dy) = drag.advance(point);
                self.set_interactive(true);
                self.camera_moved(host.orbit(dx, dy));
            }
            PointerGesture::Pan { drag, .. } => {
                // Accumulate from pointerdown until this is a drag. A click
                // within the tolerance must leave the camera in place.
                if let Some((dx, dy)) = drag.pan_delta(point) {
                    self.set_interactive(true);
                    self.camera_moved(host.pan(dx, dy));
                }
            }
            PointerGesture::TouchPinchPan(pinch) => {
                if let Some(((dx, dy), zoom)) = pinch.update(event.pointer_id(), point) {
                    let mut result = Ok(());
                    let moved = dx != 0.0 || dy != 0.0;
                    if moved || zoom.is_some() {
                        self.set_interactive(true);
                    }
                    if moved {
                        result = host.pan(dx, dy);
                    }
                    if result.is_ok()
                        && let Some(factor) = zoom
                    {
                        result = host.zoom(factor);
                    }
                    if moved || zoom.is_some() {
                        self.camera_moved(result);
                    } else if let Err(error) = result {
                        self.fail(error);
                    }
                }
            }
            PointerGesture::Handle { id, z, .. } => {
                if !self.can_select() {
                    release_pointer_capture(&self.canvas, event.pointer_id());
                    self.set_interactive(false);
                    return;
                }
                match host.point_on_plane_at_client(point.0, point.1, *z) {
                    Ok(point) => self.handle_event(HandleGesturePhase::Move, id.clone(), point),
                    Err(error) => self.fail(error),
                }
            }
        }
        *self.pointer.borrow_mut() = Some(active);
    }

    pub fn finish(&self, event: &PointerEvent, phase: HandleGesturePhase) {
        if !self.current() {
            return;
        }
        let Some(mut active) =
            take_pointer_for_event(&self.pointer, event.pointer_id(), &self.identity)
        else {
            return;
        };
        let point = pointer_point(event);
        let host = self.host.borrow().clone();
        if phase == HandleGesturePhase::End
            && let PointerGesture::Pan { drag, .. } = &mut active.gesture
            && let Some((dx, dy)) = drag.pan_delta(point)
            && let Some(host) = &host
        {
            self.camera_moved(host.pan(dx, dy));
        }
        // A cancelled camera gesture (pointercancel / lost capture) owns no
        // result: release every finger it captured and leave interactive mode.
        // Handle drags still fall through so `HandleGesturePhase::Cancel` emits.
        if phase == HandleGesturePhase::Cancel
            && !matches!(active.gesture, PointerGesture::Handle { .. })
        {
            for pointer_id in active.pointer_ids() {
                release_pointer_capture(&self.canvas, pointer_id);
            }
            self.set_interactive(false);
            return;
        }
        // Lifting one pinch finger keeps the other on an already-moved
        // orbit/pan drag: no camera jump, and lifting the last finger never
        // fires a bogus tap click.
        if let PointerGesture::TouchPinchPan(pinch) = &active.gesture {
            let ended = event.pointer_id();
            release_pointer_capture(&self.canvas, ended);
            if let Some((remaining_id, pos)) = pinch.remaining(ended) {
                active.pointer_id = remaining_id;
                active.gesture = if *self.drag_tool.peek() == CameraDragTool::Pan {
                    PointerGesture::Pan {
                        drag: CameraDrag::from_moved(pos),
                        button: MouseButton::Primary,
                    }
                } else {
                    PointerGesture::Orbit {
                        drag: CameraDrag::from_moved(pos),
                        pick: OrbitPick::Resolved(None),
                    }
                };
                *self.pointer.borrow_mut() = Some(active);
                return;
            }
            self.set_interactive(false);
            return;
        }
        release_pointer_capture(&self.canvas, active.pointer_id);
        if !self.can_select() {
            self.set_interactive(false);
            return;
        }
        match active.gesture {
            PointerGesture::Orbit { drag, pick }
                if !drag.moved && phase == HandleGesturePhase::End =>
            {
                let picked = pick.resolve(|| {
                    host.as_deref()
                        .and_then(|host| self.pick_at(host, drag.start))
                });
                self.emit_click(host.as_deref(), event, picked);
            }
            gesture @ PointerGesture::Pan { .. } if phase == HandleGesturePhase::End => {
                if let Some(start) = gesture.pan_click_at(point)
                    && let Some(host) = host.as_deref()
                {
                    self.emit_click(Some(host), event, self.pick_at(host, start));
                }
            }
            PointerGesture::Handle { id, z, .. } => {
                let (x, y) = point;
                let result = host
                    .map(|host| host.point_on_plane_at_client(x, y, z))
                    .transpose();
                match result {
                    Ok(point) => self.handle_event(phase, id, point.flatten()),
                    Err(error) => {
                        self.fail(error);
                        self.handle_event(HandleGesturePhase::Cancel, id, None);
                    }
                }
            }
            _ => {}
        }
        self.set_interactive(false);
    }

    fn emit_click(
        &self,
        host: Option<&RendererPageHost>,
        event: &PointerEvent,
        picked: Option<String>,
    ) {
        if picked.is_some()
            && let Some(host) = host
        {
            let _ = host.focus_objects(&[]);
        }
        let (client_x, client_y) = pointer_point(event);
        self.emit(ViewerSignalKind::StageClicked {
            reference: picked.clone(),
            client_x,
            client_y,
            modifiers: event.modifiers(),
        });
        self.emit(match picked {
            Some(id) => ViewerSignalKind::Picked(id),
            None => ViewerSignalKind::EmptyClicked,
        });
    }

    pub fn context_menu(&self, event: &MouseEvent) {
        if self.current() && suppress_context_menu(event.trigger_button()) {
            event.prevent_default();
        }
    }

    pub fn key(&self, event: &KeyboardEvent) {
        if event.key() != Key::Escape || !self.current() || !(self.source.0)() {
            return;
        }
        let is_handle = self.pointer.borrow().as_ref().is_some_and(|active| {
            active.identity == self.identity
                && matches!(active.gesture, PointerGesture::Handle { .. })
        });
        if !is_handle {
            return;
        }
        event.prevent_default();
        if let Some((_, id)) = cancel_handle_capture(&self.pointer, &self.canvas) {
            self.handle_event(HandleGesturePhase::Cancel, id, None);
        }
    }

    pub fn wheel(&self, event: &WheelEvent) {
        if !self.current() {
            return;
        }
        event.prevent_default();
        let delta_y = match event.delta() {
            dioxus::html::geometry::WheelDelta::Pixels(delta) => delta.y,
            dioxus::html::geometry::WheelDelta::Lines(delta) => delta.y,
            dioxus::html::geometry::WheelDelta::Pages(delta) => delta.y,
        };
        if let Some(host) = self.host.borrow().as_ref().cloned() {
            self.camera_moved(host.zoom(wheel_zoom(delta_y)));
        }
    }
}

pub(super) struct PointerOwner {
    identity: ViewerIdentity,
    pointer_id: i32,
    /// Whether `pointer_id` was a touch contact (only touches can start a pinch).
    touch: bool,
    gesture: PointerGesture,
}

impl PointerOwner {
    /// Whether `pointer_id` participates in this gesture. A pinch owns both of
    /// its fingers; every other gesture owns exactly its primary pointer.
    fn owns_pointer(&self, pointer_id: i32) -> bool {
        match &self.gesture {
            PointerGesture::TouchPinchPan(pinch) => pinch.contains(pointer_id),
            _ => self.pointer_id == pointer_id,
        }
    }

    /// Every pointer whose capture this gesture holds, so cancel paths release
    /// both pinch fingers.
    fn pointer_ids(&self) -> Vec<i32> {
        match &self.gesture {
            PointerGesture::TouchPinchPan(pinch) => pinch.ids().to_vec(),
            _ => vec![self.pointer_id],
        }
    }

    /// The last position of a single-finger touch orbit/pan, if this owner is
    /// still in one (handle drags and existing pinches yield `None`).
    fn single_touch_last(&self) -> Option<(f64, f64)> {
        match &self.gesture {
            PointerGesture::Orbit { drag, .. } | PointerGesture::Pan { drag, .. } => {
                Some(drag.last)
            }
            PointerGesture::Handle { .. } | PointerGesture::TouchPinchPan(_) => None,
        }
    }
}

/// Where an orbit's press-time pick came from.
enum OrbitPick {
    /// Picked on pointerdown (active handles or a selectable viewer).
    Resolved(Option<String>),
    /// Skipped on pointerdown and resolved only for a clean tap.
    Deferred,
}

impl OrbitPick {
    /// Pick to report for a clean tap. A press-time pick is reused; a deferred
    /// one runs the ray-pick now, so a drag never pays for it.
    fn resolve(self, deferred: impl FnOnce() -> Option<String>) -> Option<String> {
        match self {
            Self::Resolved(picked) => picked,
            Self::Deferred => deferred(),
        }
    }
}

enum PointerGesture {
    Orbit {
        drag: CameraDrag,
        pick: OrbitPick,
    },
    Pan {
        drag: CameraDrag,
        button: MouseButton,
    },
    Handle {
        projection: Option<CaseHandleProjection>,
        z: f32,
        id: String,
    },
    /// Two-finger touch pinch-zoom + pan.
    TouchPinchPan(TouchPinch),
}

/// The two active touch contacts of a pinch, by pointer id and last position.
struct TouchPinch {
    a: (i32, (f64, f64)),
    b: (i32, (f64, f64)),
}

/// Fingers closer than this (CSS px) cannot define a stable zoom ratio.
const MIN_PINCH_DISTANCE: f64 = 8.0;
/// Per-event zoom clamp so one jumpy `pointermove` cannot blow up/down the camera.
const PINCH_ZOOM_CLAMP: (f64, f64) = (0.5, 2.0);

impl TouchPinch {
    fn new(a: (i32, (f64, f64)), b: (i32, (f64, f64))) -> Self {
        Self { a, b }
    }

    fn contains(&self, pointer_id: i32) -> bool {
        self.a.0 == pointer_id || self.b.0 == pointer_id
    }

    fn ids(&self) -> [i32; 2] {
        [self.a.0, self.b.0]
    }

    /// The other finger, if `ended` is one of the pair.
    fn remaining(&self, ended: i32) -> Option<(i32, (f64, f64))> {
        if self.a.0 == ended {
            Some(self.b)
        } else if self.b.0 == ended {
            Some(self.a)
        } else {
            None
        }
    }

    /// Move `pointer_id` to `point` and return the CSS mid-point pan delta plus
    /// the optional clamped zoom factor for this step.
    fn update(&mut self, pointer_id: i32, point: (f64, f64)) -> Option<((f64, f64), Option<f64>)> {
        let previous = (self.a.1, self.b.1);
        let slot = if self.a.0 == pointer_id {
            Some(&mut self.a.1)
        } else if self.b.0 == pointer_id {
            Some(&mut self.b.1)
        } else {
            None
        }?;
        *slot = point;
        let current = (self.a.1, self.b.1);
        let prev_mid = pinch_midpoint(previous.0, previous.1);
        let curr_mid = pinch_midpoint(current.0, current.1);
        Some((
            (curr_mid.0 - prev_mid.0, curr_mid.1 - prev_mid.1),
            pinch_zoom_factor(
                pinch_distance(previous.0, previous.1),
                pinch_distance(current.0, current.1),
            ),
        ))
    }
}

fn pinch_midpoint(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
}

fn pinch_distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

/// `CameraRig::zoom` multiplies `distance` by this factor, so spreading fingers
/// apart (`curr > prev`) yields `< 1` and zooms in, matching `wheel_zoom`
/// (scroll up -> `wheel_zoom` grows -> camera distance moves the same way).
fn pinch_zoom_factor(prev_dist: f64, curr_dist: f64) -> Option<f64> {
    if prev_dist < MIN_PINCH_DISTANCE || curr_dist < MIN_PINCH_DISTANCE {
        return None;
    }
    Some((prev_dist / curr_dist).clamp(PINCH_ZOOM_CLAMP.0, PINCH_ZOOM_CLAMP.1))
}

impl PointerGesture {
    /// Whether this gesture drives the camera (and therefore toggles the
    /// renderer's interactive/SSAA-skipping mode).
    fn is_camera(&self) -> bool {
        matches!(
            self,
            Self::Orbit { .. } | Self::Pan { .. } | Self::TouchPinchPan(_)
        )
    }

    fn pan(
        drag: CameraDrag,
        button: MouseButton,
        shift: bool,
        space: bool,
        tool: CameraDragTool,
    ) -> Option<Self> {
        match button {
            MouseButton::Auxiliary | MouseButton::Secondary => Some(Self::Pan { drag, button }),
            MouseButton::Primary if shift || space || tool == CameraDragTool::Pan => {
                Some(Self::Pan { drag, button })
            }
            _ => None,
        }
    }

    fn pan_click_at(&self, end: (f64, f64)) -> Option<(f64, f64)> {
        match self {
            Self::Pan {
                drag,
                button: MouseButton::Primary,
            } if !drag.moved && !crossed_drag_threshold(drag.start, end) => Some(drag.start),
            _ => None,
        }
    }
}

struct CameraDrag {
    start: (f64, f64),
    last: (f64, f64),
    moved: bool,
}

impl CameraDrag {
    fn new(point: (f64, f64)) -> Self {
        Self {
            start: point,
            last: point,
            moved: false,
        }
    }

    /// A drag that already moved, for the finger left after a pinch. Its
    /// `moved` flag suppresses the tap click when the last finger lifts.
    fn from_moved(point: (f64, f64)) -> Self {
        Self {
            start: point,
            last: point,
            moved: true,
        }
    }

    fn advance(&mut self, point: (f64, f64)) -> (f64, f64) {
        self.moved |= crossed_drag_threshold(self.start, point);
        let last = std::mem::replace(&mut self.last, point);
        (point.0 - last.0, point.1 - last.1)
    }

    fn pan_delta(&mut self, point: (f64, f64)) -> Option<(f64, f64)> {
        (point != self.last && (self.moved || crossed_drag_threshold(self.start, point)))
            .then(|| self.advance(point))
    }
}

/// Suppress pointer-originated secondary `contextmenu` on the 3D canvas so
/// right-drag pan works on Linux/macOS (which fire `contextmenu` on press
/// before movement) as well as Windows (which fires on release), while
/// preserving keyboard-invoked context menus (`trigger_button == None`).
fn suppress_context_menu(button: Option<MouseButton>) -> bool {
    button == Some(MouseButton::Secondary)
}

fn take_pointer_for_event(
    pointer: &RefCell<Option<PointerOwner>>,
    pointer_id: i32,
    identity: &ViewerIdentity,
) -> Option<PointerOwner> {
    let mut active = pointer.borrow_mut();
    active.take_if(|active| active.owns_pointer(pointer_id) && &active.identity == identity)
}

pub(super) fn cancel_superseded_pointer(
    pointer: &RefCell<Option<PointerOwner>>,
    canvas: &RefCell<Option<dom::Element>>,
    host: Option<&Rc<RendererPageHost>>,
    owner: &ViewerOwner,
    handle_projection: Option<&CaseHandleProjection>,
    source_current: bool,
) {
    let stale_pointer = {
        let mut active = pointer.borrow_mut();
        let current_identity = owner.identity.borrow();
        if owner.active.get()
            && source_current
            && let Some(current) = current_identity.as_ref()
            && let Some(PointerOwner {
                identity,
                gesture:
                    PointerGesture::Handle {
                        projection: Some(previous),
                        ..
                    },
                ..
            }) = active.as_mut()
            && let Some(next) = handle_projection
            && identity.scope == current.scope
            && identity.snapshot_token == current.snapshot_token
            && identity.revision == current.revision
            && previous.continues_preview(next)
        {
            // Transfer this gesture to the new render; event admission remains
            // full-identity checked, so callbacks from the old render stay stale.
            *identity = current.clone();
            *previous = next.clone();
        }
        active.take_if(|active| {
            !owner.active.get()
                || (matches!(active.gesture, PointerGesture::Handle { .. }) && !source_current)
                || current_identity.as_ref() != Some(&active.identity)
        })
    };
    if let Some(active) = stale_pointer {
        for pointer_id in active.pointer_ids() {
            release_pointer_capture(canvas, pointer_id);
        }
        // Never leave the renderer stuck in interactive mode (SSAA off) when a
        // scene/identity swap cancels an in-flight camera gesture.
        if active.gesture.is_camera()
            && let Some(host) = host
        {
            let _ = host.set_interactive(false);
        }
    }
}

pub(super) fn cancel_handle_capture(
    pointer: &RefCell<Option<PointerOwner>>,
    canvas: &RefCell<Option<dom::Element>>,
) -> Option<(ViewerIdentity, String)> {
    let active = release_capture(pointer, canvas)?;
    match active.gesture {
        PointerGesture::Handle { id, .. } => Some((active.identity, id)),
        PointerGesture::Orbit { .. }
        | PointerGesture::Pan { .. }
        | PointerGesture::TouchPinchPan(_) => None,
    }
}

fn release_capture(
    pointer: &RefCell<Option<PointerOwner>>,
    canvas: &RefCell<Option<dom::Element>>,
) -> Option<PointerOwner> {
    let captured = pointer.borrow_mut().take();
    if let Some(captured) = &captured {
        for pointer_id in captured.pointer_ids() {
            release_pointer_capture(canvas, pointer_id);
        }
    }
    captured
}

fn release_pointer_capture(canvas: &RefCell<Option<dom::Element>>, pointer_id: i32) {
    if let Some(canvas) = canvas.borrow().as_ref() {
        dom::release_pointer(canvas, pointer_id);
    }
}

fn pointer_point(event: &PointerEvent) -> (f64, f64) {
    let point = event.client_coordinates();
    (point.x, point.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use CameraDragTool::{Orbit, Pan};
    use MouseButton::{Auxiliary, Primary, Secondary};

    #[test]
    fn pan_routes_before_handle_picking_and_retains_primary_clicks() {
        let start = (10.0, 20.0);
        // None leaves the unmodified Orbit path free to pick a handle first.
        for (button, shift, space, tool, expect_pan, expect_pick) in [
            (Auxiliary, false, false, Orbit, true, false),
            (Secondary, false, false, Orbit, true, false),
            (Primary, true, false, Orbit, true, true),
            (Primary, false, true, Orbit, true, true),
            (Primary, false, false, Pan, true, true),
            (Primary, false, false, Orbit, false, false),
        ] {
            let gesture = PointerGesture::pan(CameraDrag::new(start), button, shift, space, tool);
            assert_eq!(gesture.is_some(), expect_pan);
            let Some(mut gesture @ PointerGesture::Pan { .. }) = gesture else {
                continue;
            };
            assert_eq!(
                gesture.pan_click_at((12.0, 22.0)),
                expect_pick.then_some(start)
            );
            {
                let PointerGesture::Pan { drag, .. } = &mut gesture else {
                    unreachable!()
                };
                assert_eq!(drag.pan_delta((12.0, 22.0)), None);
                assert_eq!(drag.pan_delta((15.0, 23.0)), Some((5.0, 3.0)));
                assert_eq!(drag.pan_delta(start), Some((-5.0, -3.0)));
            }
            assert_eq!(
                gesture.pan_click_at(start),
                None,
                "returning to start is still a drag"
            );
        }
    }

    #[test]
    fn context_menu_is_suppressed_for_secondary_pointer_but_not_keyboard() {
        for (button, suppress) in [
            (Some(Secondary), true),
            (Some(Primary), false),
            (Some(Auxiliary), false),
            (None, false),
        ] {
            assert_eq!(suppress_context_menu(button), suppress);
        }
    }

    fn approx(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn pinch_zoom_matches_wheel_direction_and_clamps() {
        // Spreading fingers (distance grows) zooms in: `CameraRig::zoom`
        // multiplies distance by the factor, so `< 1` approaches like wheel-up.
        assert_eq!(pinch_zoom_factor(100.0, 200.0), Some(0.5));
        assert_eq!(pinch_zoom_factor(200.0, 100.0), Some(2.0));
        assert_eq!(pinch_zoom_factor(120.0, 120.0), Some(1.0));
        // One jumpy move is clamped into [0.5, 2.0].
        assert_eq!(pinch_zoom_factor(10.0, 4000.0), Some(0.5));
        assert_eq!(pinch_zoom_factor(4000.0, 10.0), Some(2.0));
        // Contacts closer than 8 CSS px cannot define a stable ratio.
        assert_eq!(pinch_zoom_factor(7.9, 300.0), None);
        assert_eq!(pinch_zoom_factor(300.0, 4.0), None);
    }

    #[test]
    fn pinch_update_pans_by_midpoint_and_zooms_by_distance() {
        let mut pinch = TouchPinch::new((1, (0.0, 0.0)), (2, (100.0, 0.0)));

        // Moving one finger about the stationary other shifts the midpoint by
        // half the delta and grows the span 100 -> 150.
        let ((dx, dy), zoom) = pinch.update(1, (-50.0, 0.0)).expect("active finger");
        approx(dx, -25.0);
        approx(dy, 0.0);
        approx(zoom.expect("far apart"), 100.0 / 150.0);

        // The other finger moving back out returns the midpoint and grows the
        // span 150 -> 200.
        let ((dx, dy), zoom) = pinch.update(2, (150.0, 0.0)).expect("active finger");
        approx(dx, 25.0);
        approx(dy, 0.0);
        approx(zoom.expect("far apart"), 150.0 / 200.0);

        // Translating both fingers by the same offset pans the midpoint without
        // a net zoom once both have moved.
        let mut pinch = TouchPinch::new((1, (0.0, 0.0)), (2, (100.0, 0.0)));
        let ((dx, _), _) = pinch.update(1, (10.0, 0.0)).expect("active finger");
        approx(dx, 5.0);
        let ((dx, _), zoom) = pinch.update(2, (110.0, 0.0)).expect("active finger");
        approx(dx, 5.0);
        // 90/100 cancels the previous 100/90 exactly.
        approx(zoom.expect("far apart"), 0.9);

        // An unknown pointer id is ignored.
        assert_eq!(pinch.update(99, (0.0, 0.0)), None);
    }

    #[test]
    fn pinch_transitions_back_to_one_finger_as_an_already_moved_drag() {
        let pinch = TouchPinch::new((7, (0.0, 0.0)), (9, (40.0, 0.0)));
        assert!(pinch.contains(7));
        assert!(pinch.contains(9));
        assert!(!pinch.contains(11));
        assert_eq!(pinch.ids(), [7, 9]);
        assert_eq!(pinch.remaining(7), Some((9, (40.0, 0.0))));
        assert_eq!(pinch.remaining(9), Some((7, (0.0, 0.0))));
        assert_eq!(pinch.remaining(11), None);

        // The surviving finger continues as an already-moved drag, so lifting it
        // never replays the deferred tap pick.
        let drag = CameraDrag::from_moved((40.0, 0.0));
        assert!(drag.moved);
        assert_eq!(drag.start, (40.0, 0.0));
    }

    #[test]
    fn deferred_orbit_pick_resolves_lazily_for_a_clean_tap() {
        let calls = std::cell::Cell::new(0_usize);
        let deferred = || {
            calls.set(calls.get() + 1);
            Some("part".to_owned())
        };
        // A press-time pick is reused without another ray-pick.
        assert_eq!(
            OrbitPick::Resolved(Some("handle".to_owned())).resolve(deferred),
            Some("handle".to_owned())
        );
        assert_eq!(calls.get(), 0);
        // Only a tap that never moved resolves the deferred pick.
        assert_eq!(
            OrbitPick::Deferred.resolve(|| {
                calls.set(calls.get() + 1);
                Some("part".to_owned())
            }),
            Some("part".to_owned())
        );
        assert_eq!(calls.get(), 1);
        // The pinch handoff drag is already moved, so the tap branch — guarded
        // by `!drag.moved` — skips that deferred pick entirely.
        assert!(CameraDrag::from_moved((3.0, 4.0)).moved);
    }
}
