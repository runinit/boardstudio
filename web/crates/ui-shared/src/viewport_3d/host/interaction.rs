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
    pub suppress_context_menu: Rc<Cell<bool>>,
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
        self.suppress_context_menu.set(false);
        if self.pointer.borrow().is_some() {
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
                    picked,
                }
            }
        };
        let pointer_id = event.pointer_id();
        *self.pointer.borrow_mut() = Some(PointerOwner {
            identity: self.identity.clone(),
            pointer_id,
            gesture,
        });
        if let Some(canvas) = self.canvas.borrow().as_ref()
            && let Err(error) = dom::try_capture_pointer(canvas, pointer_id)
        {
            self.fail(error);
        }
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
                self.camera_moved(host.orbit(dx, dy));
            }
            PointerGesture::Pan { drag, .. } => {
                // Accumulate from pointerdown until this is a drag. A click
                // within the tolerance must leave the camera in place.
                if let Some((dx, dy)) = drag.pan_delta(point) {
                    self.camera_moved(host.pan(dx, dy));
                }
            }
            PointerGesture::Handle { id, z, .. } => {
                if !self.can_select() {
                    release_pointer_capture(&self.canvas, event.pointer_id());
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
        if phase == HandleGesturePhase::End {
            if let PointerGesture::Pan { drag, .. } = &mut active.gesture
                && let Some((dx, dy)) = drag.pan_delta(point)
                && let Some(host) = &host
            {
                self.camera_moved(host.pan(dx, dy));
            }
            self.suppress_context_menu
                .set(active.gesture.right_dragged());
        }
        release_pointer_capture(&self.canvas, active.pointer_id);
        if !self.can_select() {
            return;
        }
        match active.gesture {
            PointerGesture::Orbit { drag, picked }
                if !drag.moved && phase == HandleGesturePhase::End =>
            {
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
        if self.current()
            && suppress_context_menu(
                event.trigger_button(),
                self.pointer.borrow().as_ref().map(|active| &active.gesture),
                &self.suppress_context_menu,
            )
        {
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
    gesture: PointerGesture,
}

enum PointerGesture {
    Orbit {
        drag: CameraDrag,
        picked: Option<String>,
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
}

impl PointerGesture {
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

    fn right_dragged(&self) -> bool {
        matches!(self, Self::Pan { drag, button: MouseButton::Secondary } if drag.moved)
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

fn suppress_context_menu(
    button: Option<MouseButton>,
    active: Option<&PointerGesture>,
    moved_on_pointerup: &Cell<bool>,
) -> bool {
    button == Some(MouseButton::Secondary)
        && (moved_on_pointerup.replace(false) || active.is_some_and(PointerGesture::right_dragged))
}

fn take_pointer_for_event(
    pointer: &RefCell<Option<PointerOwner>>,
    pointer_id: i32,
    identity: &ViewerIdentity,
) -> Option<PointerOwner> {
    let mut active = pointer.borrow_mut();
    active.take_if(|active| active.pointer_id == pointer_id && &active.identity == identity)
}

pub(super) fn cancel_superseded_pointer(
    pointer: &RefCell<Option<PointerOwner>>,
    canvas: &RefCell<Option<dom::Element>>,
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
        release_pointer_capture(canvas, active.pointer_id);
    }
}

pub(super) fn cancel_handle_capture(
    pointer: &RefCell<Option<PointerOwner>>,
    canvas: &RefCell<Option<dom::Element>>,
) -> Option<(ViewerIdentity, String)> {
    let active = release_capture(pointer, canvas)?;
    match active.gesture {
        PointerGesture::Handle { id, .. } => Some((active.identity, id)),
        PointerGesture::Orbit { .. } | PointerGesture::Pan { .. } => None,
    }
}

fn release_capture(
    pointer: &RefCell<Option<PointerOwner>>,
    canvas: &RefCell<Option<dom::Element>>,
) -> Option<PointerOwner> {
    let captured = pointer.borrow_mut().take();
    if let Some(captured) = &captured {
        release_pointer_capture(canvas, captured.pointer_id);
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
    fn context_menu_is_suppressed_only_for_a_moved_secondary_pan() {
        for (active, moved, released, button, suppress) in [
            (Some(Secondary), false, false, Some(Secondary), false),
            (Some(Secondary), true, false, Some(Secondary), true),
            (None, false, true, Some(Secondary), true),
            (None, false, false, Some(Secondary), false),
            (Some(Auxiliary), true, false, Some(Secondary), false),
            (Some(Primary), true, false, Some(Secondary), false),
            (None, false, true, Some(Primary), false),
            (None, false, true, None, false),
        ] {
            let active = active.map(|button| {
                let mut drag = CameraDrag::new((0.0, 0.0));
                if moved {
                    drag.pan_delta((5.0, 0.0));
                }
                PointerGesture::pan(drag, button, false, false, Pan).unwrap()
            });
            let pending = Cell::new(released);
            assert_eq!(
                suppress_context_menu(button, active.as_ref(), &pending),
                suppress
            );
            if released && button == Some(Secondary) {
                assert!(!suppress_context_menu(button, None, &pending));
            }
        }
    }
}
