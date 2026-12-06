//! Scene data assembly: which resolved assembly the viewer rows project from.
use super::*;
use crate::runtime::CadScene;

/// The current snapshot's assembly (resolved, else the exact scene's) and the
/// retained same-scope display geometry the rows fall back to.
pub(super) struct SceneAssemblies {
    current: Option<Rc<MechanicalAssembly>>,
    display: Option<Rc<MechanicalAssembly>>,
    previous_geometry: bool,
}

impl SceneAssemblies {
    pub(super) fn project(
        current: Option<&(AcceptedSnapshot, Scope)>,
        scene: Option<Rc<CadScene>>,
        resolution: Option<Rc<MechanicalAssembly>>,
        previous_resolution: Option<Rc<MechanicalAssembly>>,
    ) -> Self {
        let exact_scene = current.and_then(|(accepted, scope)| {
            scene.clone().filter(|scene| {
                scene.is_exact() && scene.scope == *scope && scene.token == accepted.token
            })
        });
        let display_scene = current.and_then(|(_, scope)| {
            scene.clone().filter(|scene| {
                crate::case_generation_lifecycle::same_owner_completed_scene_for_display(
                    scene.fidelity,
                    &scene.scope,
                    scope,
                )
            })
        });
        let previous_geometry = current
            .zip(display_scene.as_ref())
            .is_some_and(|((accepted, _), scene)| scene.token != accepted.token)
            || (resolution.is_none() && previous_resolution.is_some());
        let current = resolution.or_else(|| {
            exact_scene
                .as_ref()
                .and_then(|scene| scene.mechanical.clone())
        });
        let display = display_scene
            .as_ref()
            .and_then(|scene| scene.mechanical.clone())
            .or(previous_resolution);
        Self {
            current,
            display,
            previous_geometry,
        }
    }

    pub(super) fn scene_data(&self, internal_gasket: bool) -> MechanicalSceneData {
        let rows = project_scene_rows(
            self.display.as_deref(),
            self.current.as_deref(),
            internal_gasket,
            self.previous_geometry,
        )
        .unwrap_or_default();
        let supports_previous = self.current.is_none() && self.previous_geometry;
        let gasket_supports: Vec<_> = self
            .current
            .as_deref()
            .or(self.display.as_deref())
            .into_iter()
            .flat_map(|assembly| assembly.gasket_supports.iter())
            .cloned()
            .map(|support| MechanicalGasketSupportRow {
                support,
                is_previous: supports_previous,
            })
            .collect();
        let current = self.current.as_deref();
        MechanicalSceneData {
            layers: rows.layers.into(),
            gasket_supports: gasket_supports.into(),
            fit_parts: rows.fit_parts.into(),
            fit_parts_resolved: current.is_some(),
            hardware_mounts: rows.hardware_mounts.into(),
            suggested_mounts: current
                .map(|assembly| assembly.suggested_mounts.clone())
                .unwrap_or_default()
                .into(),
            suggested_suspension_mounts: current
                .map(|assembly| assembly.suggested_suspension_mounts.clone())
                .unwrap_or_default()
                .into(),
            findings: current
                .map(|assembly| assembly.diagnostics.clone())
                .unwrap_or_default()
                .into(),
            quick_fixes: current
                .map(|assembly| assembly.dfm_quick_fixes.clone())
                .unwrap_or_default()
                .into(),
            assembly: self.current.clone(),
        }
    }
}
