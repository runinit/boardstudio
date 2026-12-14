//! Center-workspace manual mechanical profile draft and accepted edit.

use boardstudio_application::{AcceptedSnapshot, EditResolver, Scope};
use boardstudio_core_mechanical_base::mechanical::{
    default_plate_thickness, generator_switch_family, mounting_datum,
};
use boardstudio_model::model::{
    McuPinPreset, MechanicalBuiltinProfile, MechanicalPartProfile, MechanicalSwitchFamily,
    PartDefinition, PcbSocketPreset,
};

use crate::parts_custom_definition::{
    CapturedPartsOwner, replace_document_resolver, upsert_definition,
};

pub(crate) const PROFILE_GONE: &str = "This part definition no longer exists.";

/// DOM anchor of the fit-profile editor's Clearance section.
pub(crate) const CLEARANCE_SECTION_ID: &str = "parts-clearance-home";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileDefinitionSource {
    Generator,
    Imported,
    Project,
}

pub fn standard_profile_source_and_gap(
    family: MechanicalSwitchFamily,
) -> (MechanicalBuiltinProfile, f64) {
    (
        family.builtin_profile(),
        mounting_datum(family) - default_plate_thickness(family),
    )
}

/// Keep the selector and the reusable built-in action's eligibility separate:
/// any switch can select a family, while any saved family can reload its fit.
pub fn standard_profile_controls(
    definition: &PartDefinition,
    profile: &MechanicalPartProfile,
) -> (bool, bool) {
    (
        definition.kind == boardstudio_model::model::PartKind::Switch,
        profile.switch_family.is_some(),
    )
}

pub fn merge_standard_profile(
    draft: &mut MechanicalPartProfile,
    mut loaded: MechanicalPartProfile,
    family: MechanicalSwitchFamily,
    plate_to_pcb: f64,
) {
    // Core's optional fields are sparse: a missing value means retain the
    // user's current draft, including manually entered provenance and details.
    if loaded.source_geometry.is_some() {
        draft.source_geometry = loaded.source_geometry.take();
    }
    if loaded.pcb_holes.is_some() {
        draft.pcb_holes = loaded.pcb_holes.take();
    }
    if loaded.clearance_volumes.is_some() {
        draft.clearance_volumes = loaded.clearance_volumes.take();
    }
    if loaded.openings.is_some() {
        draft.openings = loaded.openings.take();
    }
    if loaded.clearances.is_some() {
        draft.clearances = loaded.clearances.take();
    }
    if loaded.supported_thickness.is_some() {
        draft.supported_thickness = loaded.supported_thickness.take();
    }
    draft.cutouts = loaded.cutouts;
    draft.source = loaded.source;
    draft.definition_id = loaded.definition_id;
    draft.switch_family = Some(family);
    draft.plate_to_pcb = plate_to_pcb;
}

/// Resolve one manual profile save against the accepted document at execution: a
/// project-owned definition must still exist, a catalogue definition materializes as a
/// project override (or updates one that appeared meanwhile), and the replacement is
/// cloned from the accepted document, so a save queued behind another edit never
/// reverts it. `port_interfaces` replaces the definition's port list only when
/// `Some` (cable opt-in/overrides); `None` preserves the accepted list, so
/// untouched definitions keep legacy receptacle-only behavior byte-identical.
pub fn mechanical_profile_resolver(
    source: ProfileDefinitionSource,
    definition_id: String,
    definition: PartDefinition,
    profile: MechanicalPartProfile,
    port_interfaces: Option<Vec<boardstudio_model::model::PortInterface>>,
) -> EditResolver {
    replace_document_resolver("parts-mechanical-profile", move |_, replacement| {
        // The captured catalogue definition is only the seed: if the project gained
        // this definition while the editor was open, the accepted one wins and only
        // the profile is set on it. A project-owned definition must still exist.
        let existing = replacement
            .definitions
            .iter()
            .find(|item| item.id == definition_id);
        let mut target = match (source, existing) {
            (_, Some(existing)) => existing.clone(),
            (ProfileDefinitionSource::Project, None) => return Err(PROFILE_GONE.into()),
            (_, None) => definition.clone(),
        };
        target.mechanical_profile = Some(profile.clone());
        if let Some(interfaces) = &port_interfaces {
            target.port_interfaces = interfaces.clone();
        }
        upsert_definition(replacement, target);
        Ok(vec![definition_id.clone()])
    })
}

pub fn initial_profile(
    definition: &PartDefinition,
    existing: Option<&MechanicalPartProfile>,
) -> MechanicalPartProfile {
    if let Some(profile) = existing {
        return profile.clone();
    }
    let switch_family = generator_switch_family(definition, None);
    let plate_to_pcb = switch_family.map_or(0.0, |family| {
        mounting_datum(family) - default_plate_thickness(family)
    });
    MechanicalPartProfile {
        source_geometry: None,
        pcb_holes: None,
        clearance_volumes: None,
        openings: None,
        clearances: None,
        supported_thickness: None,
        switch_family,
        socket: None,
        socket_layout: None,
        underside_purpose: None,
        definition_id: definition.id.clone(),
        source: "Parts library".into(),
        cutouts: Vec::new(),
        plate_to_pcb,
    }
}

/// The fit-profile editor is the single editable home of a part's production
/// Clearance (socket standoff plus clearance contours). Catalog opens it from
/// the placement footer and Customize links straight to its Clearance section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileEditRequest {
    pub scope: Option<Scope>,
    pub definition_id: String,
    /// Scroll the Clearance section into view when the editor mounts.
    pub clearance: bool,
}

impl ProfileEditRequest {
    fn targets(&self, scope: &Option<Scope>, definition_id: &str) -> bool {
        self.scope == *scope && self.definition_id == definition_id
    }
}

/// Root-owned so the Catalog, Customize and center-stage siblings share one
/// open editor; requests carry the session-scoped `Scope`, so a stale one
/// never opens an editor in another project or visit.
#[derive(Clone, Copy)]
pub struct ProfileEditorTarget(dioxus::prelude::Signal<Option<ProfileEditRequest>>);

impl ProfileEditorTarget {
    pub fn open(mut self, scope: Option<Scope>, definition_id: String, clearance: bool) {
        dioxus::prelude::WritableExt::set(
            &mut self.0,
            Some(ProfileEditRequest {
                scope,
                definition_id,
                clearance,
            }),
        );
    }

    fn close(mut self) {
        dioxus::prelude::WritableExt::set(&mut self.0, None);
    }

    fn request_for(self, scope: &Option<Scope>, definition_id: &str) -> Option<ProfileEditRequest> {
        (self.0)().filter(|request| request.targets(scope, definition_id))
    }
}

pub fn use_profile_editor_target() -> ProfileEditorTarget {
    use dioxus::prelude::*;
    use_root_context(|| ProfileEditorTarget(Signal::new_in_scope(None, ScopeId::ROOT)))
}

/// One-line summary of a definition's production Clearance for Customize.
pub fn clearance_summary(definition: &PartDefinition) -> (String, String) {
    let profile = definition.mechanical_profile.as_ref();
    let (_, draft) = LibrarySocketChoice::from_socket(profile.and_then(|profile| profile.socket));
    let contours = profile
        .and_then(|profile| profile.clearances.as_ref())
        .map_or(0, Vec::len);
    let socket = if profile.is_some_and(|profile| profile.socket.is_some()) {
        format!("{:.1} mm", draft.height_mm)
    } else {
        "Direct (0 mm)".to_owned()
    };
    let contours = match (profile.is_some(), contours) {
        (false, _) => "Not defined".to_owned(),
        (true, 1) => "1 contour".to_owned(),
        (true, count) => format!("{count} contours"),
    };
    (socket, contours)
}

// The library choice omits the Case selector's `Inherit`: this editor owns
// the library default itself, so `Direct` is the default choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibrarySocketChoice {
    Direct,
    MillMaxLow,
    PinHeader,
    Custom,
    AssemblyMillMax315,
    AssemblyLowProfile45,
    AssemblyFemaleHeader,
    AssemblyCustom,
}

/// Conditional field drafts carried alongside the library socket selector.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LibrarySocketDraft {
    height_mm: f64,
    pin: McuPinPreset,
    housing_mm: f64,
    datum_mm: f64,
}

impl LibrarySocketChoice {
    fn from_socket(
        socket: Option<boardstudio_model::model::SocketKind>,
    ) -> (Self, LibrarySocketDraft) {
        use boardstudio_model::model::SocketKind;
        let kind = socket.unwrap_or(SocketKind::Direct);
        let standoff = kind.standoff_height_mm();
        let (choice, pin, housing_mm, datum_mm) = match kind {
            SocketKind::Direct => (Self::Direct, McuPinPreset::MachinedRoundPin, 1.8, standoff),
            SocketKind::MillMaxLow => (
                Self::MillMaxLow,
                McuPinPreset::MachinedRoundPin,
                1.8,
                standoff,
            ),
            SocketKind::PinHeader => (
                Self::PinHeader,
                McuPinPreset::MachinedRoundPin,
                1.8,
                standoff,
            ),
            SocketKind::Custom { .. } => {
                (Self::Custom, McuPinPreset::MachinedRoundPin, 1.8, standoff)
            }
            SocketKind::Assembly { pcb, mcu_pin } => {
                let choice = match pcb {
                    PcbSocketPreset::MillMax315 => Self::AssemblyMillMax315,
                    PcbSocketPreset::LowProfile45 => Self::AssemblyLowProfile45,
                    PcbSocketPreset::FemaleHeader254 => Self::AssemblyFemaleHeader,
                    PcbSocketPreset::Custom { .. } => Self::AssemblyCustom,
                };
                let housing = match pcb {
                    PcbSocketPreset::MillMax315 => 1.8,
                    PcbSocketPreset::LowProfile45 => 4.5,
                    PcbSocketPreset::FemaleHeader254 => 5.0,
                    PcbSocketPreset::Custom {
                        housing_height_mm, ..
                    } => housing_height_mm.max(0.0),
                };
                (choice, mcu_pin, housing, pcb.seating_datum_mm())
            }
        };
        (
            choice,
            LibrarySocketDraft {
                height_mm: standoff,
                pin,
                housing_mm,
                datum_mm,
            },
        )
    }

    fn is_assembly(self) -> bool {
        matches!(
            self,
            Self::AssemblyMillMax315
                | Self::AssemblyLowProfile45
                | Self::AssemblyFemaleHeader
                | Self::AssemblyCustom
        )
    }

    fn to_socket(
        self,
        draft: LibrarySocketDraft,
        original: Option<boardstudio_model::model::SocketKind>,
    ) -> Option<boardstudio_model::model::SocketKind> {
        use boardstudio_model::model::SocketKind;
        if Self::from_socket(original) == (self, draft) {
            return original;
        }
        match self {
            Self::Direct => None,
            Self::MillMaxLow => Some(SocketKind::MillMaxLow),
            Self::PinHeader => Some(SocketKind::PinHeader),
            Self::Custom => Some(SocketKind::Custom {
                height_mm: draft.height_mm,
            }),
            Self::AssemblyMillMax315 => Some(SocketKind::Assembly {
                pcb: PcbSocketPreset::MillMax315,
                mcu_pin: draft.pin,
            }),
            Self::AssemblyLowProfile45 => Some(SocketKind::Assembly {
                pcb: PcbSocketPreset::LowProfile45,
                mcu_pin: draft.pin,
            }),
            Self::AssemblyFemaleHeader => Some(SocketKind::Assembly {
                pcb: PcbSocketPreset::FemaleHeader254,
                mcu_pin: draft.pin,
            }),
            Self::AssemblyCustom => Some(SocketKind::Assembly {
                pcb: PcbSocketPreset::Custom {
                    housing_height_mm: draft.housing_mm,
                    seating_datum_mm: draft.datum_mm,
                },
                mcu_pin: draft.pin,
            }),
        }
    }
}

#[test]
fn unchanged_socket_draft_preserves_the_paired_hardware() {
    use boardstudio_model::model::SocketKind;
    let original = Some(SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    });
    let (choice, draft) = LibrarySocketChoice::from_socket(original);
    assert_eq!(choice.to_socket(draft, original), original);
    assert_eq!(
        choice.to_socket(
            LibrarySocketDraft {
                pin: McuPinPreset::BarePin,
                ..draft
            },
            original
        ),
        Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: McuPinPreset::BarePin,
        })
    );
}

pub(crate) mod ui {
    use super::*;
    use crate::parts::cable_access::{
        CableInterfaceRow, cable_rows, library_port_interfaces, set_cable, update_cable,
        validate_interfaces,
    };
    use crate::parts::preview::PartsPreviewPanel;
    use crate::parts::socket_layout::{
        LayoutSource, add_group_for_pad, add_pad_to_group, effective_layout, materialize_layout,
        next_group_id, populated_pins, remove_group, remove_pad_from_group, set_group_construction,
        set_group_populated, set_group_requirement, ungrouped_pads,
    };
    use crate::parts::state::{GeneratorPreviewDraft, PartsSelectionGeneration};
    use crate::{WorkspaceState, runtime::Runtime};
    use boardstudio_model::model::{
        CableAccessSpec, CableOvermoldSpec, McuPinPreset, MechanicalGeometry, MechanicalPurpose,
        MechanicalPurposeMapping, PartKind, PortInterface, SocketConstruction, SocketLayout,
        SocketRequirement, Vec2,
    };
    use boardstudio_web_ui_model::Workspace;
    use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
    use boardstudio_web_ui_shared::inspector_primitives::{
        ItemCard, KeyValueRow, PanelAccordion, SubSection,
    };
    use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, ScopedCommit, use_scoped_commit};
    use boardstudio_web_ui_shared::ui::{
        alert::{Alert, AlertVariant},
        button::{Button, ButtonSize, ButtonVariant},
        spinner::Spinner,
    };
    use dioxus::prelude::*;
    use std::{collections::BTreeMap, rc::Rc};

    #[component]
    pub fn PartsMechanicalProfileWorkspace(
        snapshot: AcceptedSnapshot,
        scope: Option<Scope>,
        selection: Signal<Option<(Option<Scope>, String)>>,
        definition: PartDefinition,
        preview_definition: Option<PartDefinition>,
        generator_draft: Option<GeneratorPreviewDraft>,
        recipe: Vec<crate::parts_preview::PartsPreviewRecipeMember>,
        recipe_error: Option<String>,
        recipe_pending: bool,
        recipe_identity: String,
        preview_title: Option<String>,
        #[props(default)] preset_cutout: Option<String>,
        source: ProfileDefinitionSource,
    ) -> Element {
        let editor = use_profile_editor_target();
        let profile_defined = definition.mechanical_profile.is_some();
        if let Some(request) = editor.request_for(&scope, &definition.id) {
            return rsx! {
                ProfileEditor {
                    key: "{snapshot.session_epoch.0}:{definition.id}:{scope:?}",
                    snapshot, scope, selection, definition, source,
                    focus_clearance: request.clearance,
                    on_close: move |_| editor.close(),
                }
            };
        }
        let header_action = rsx! {
            Button {
                variant: ButtonVariant::Secondary,
                size: ButtonSize::Sm,
                onclick: {
                    let scope = scope.clone();
                    let id = definition.id.clone();
                    move |_| {
                        let mut selection = selection;
                        selection.set(Some((scope.clone(), id.clone())));
                        editor.open(scope.clone(), id.clone(), false);
                    }
                },
                if profile_defined { "Edit profile" } else { "Define profile" }
            }
        };
        rsx! {
            PartsPreviewPanel {
                definition: Some(Rc::new(preview_definition.unwrap_or_else(|| definition.clone()))),
                recipe, recipe_error, recipe_pending, recipe_identity, preview_title,
                scope, snapshot_token: snapshot.token, generator_draft,
                header_action: Some(header_action),
                preset_cutout,
            }
        }
    }

    enum GeometryRequest {
        Standard(MechanicalSwitchFamily),
        KiCad { source: String, apply: bool },
    }

    #[component]
    fn ProfileEditor(
        snapshot: AcceptedSnapshot,
        scope: Option<Scope>,
        selection: Signal<Option<(Option<Scope>, String)>>,
        definition: PartDefinition,
        source: ProfileDefinitionSource,
        focus_clearance: bool,
        on_close: EventHandler<()>,
    ) -> Element {
        let runtime = use_context::<Rc<Runtime>>();
        let workspace = use_context::<WorkspaceState>().0;
        let selection_generation = use_context::<PartsSelectionGeneration>().0;
        let captured = CapturedPartsOwner::capture(
            &snapshot,
            scope.clone(),
            Some((scope.clone(), definition.id.clone())),
            Some(selection_generation()),
        );
        // ADR-0005 document-scoped commit owner: checks session + document +
        // scope/workspace lineage only.
        let save_scoped = captured.owner.clone().with_workspace(Workspace::Parts);
        let commit: ScopedCommit = use_scoped_commit(runtime.clone());
        let save_commit = commit.clone();
        let current = {
            let runtime = runtime.clone();
            let captured = captured.clone();
            move || {
                runtime.model().accepted.as_ref().is_some_and(|snapshot| {
                    captured.scope.is_some()
                        && captured.is_current(
                            runtime.scope().as_ref(),
                            snapshot,
                            selection(),
                            selection_generation(),
                            Some(workspace()),
                        )
                })
            }
        };
        let mut draft =
            use_signal(|| initial_profile(&definition, definition.mechanical_profile.as_ref()));
        // Cable opt-in/override draft: `None` preserves the accepted port list.
        let ports = use_signal(|| None::<Vec<PortInterface>>);
        let mut busy = use_signal(|| false);
        let mut error = use_signal(|| None::<String>);
        let mut geometry = use_signal(|| None::<MechanicalGeometry>);
        let mut purposes = use_signal(|| {
            draft()
                .source_geometry
                .into_iter()
                .flat_map(|source| source.mappings)
                .filter_map(|mapping| Some((mapping.source_id?, mapping.purpose)))
                .collect::<BTreeMap<_, _>>()
        });

        let load = EventHandler::new({
            let runtime = runtime.clone();
            let current = current.clone();
            let definition_id = definition.id.clone();
            let name = definition.name.clone();
            move |request: GeometryRequest| {
                if busy() || !current() {
                    return;
                }
                busy.set(true);
                error.set(None);
                let runtime = runtime.clone();
                let current = current.clone();
                let definition_id = definition_id.clone();
                let name = name.clone();
                spawn(async move {
                    let result = match request {
                        GeometryRequest::Standard(family) => {
                            let (_, gap) = standard_profile_source_and_gap(family);
                            runtime
                                .standard_switch_profile(definition_id, family, gap)
                                .map(|loaded| {
                                    if current() {
                                        merge_standard_profile(
                                            &mut draft.write(),
                                            loaded,
                                            family,
                                            gap,
                                        );
                                    }
                                })
                        }
                        GeometryRequest::KiCad { source, apply } => {
                            let mappings = if apply {
                                purposes()
                                    .into_iter()
                                    .map(|(id, purpose)| MechanicalPurposeMapping {
                                        source_id: Some(id),
                                        kind: None,
                                        layer: None,
                                        purpose,
                                    })
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            runtime
                                .extract_mechanical_profile(source, mappings, 0.005)
                                .map(|extraction| {
                                    if !current() {
                                        return;
                                    }
                                    geometry.set(Some(extraction.geometry));
                                    if apply {
                                        draft.with_mut(|profile| {
                                            profile.source = format!("KiCad {name}");
                                            profile.source_geometry =
                                                Some(extraction.source_geometry);
                                            profile.pcb_holes = Some(extraction.pcb_holes);
                                            profile.cutouts = extraction.plate_cutouts;
                                            profile.clearances =
                                                Some(extraction.clearance_envelopes);
                                        });
                                    }
                                })
                        }
                    };
                    busy.set(false);
                    if current() {
                        error.set(result.err());
                    }
                });
            }
        });
        let profile = draft();
        let (show_family, show_standard) = standard_profile_controls(&definition, &profile);
        let read_only = busy().then(|| "Loading fit geometry".to_owned());
        // Socket layout display: the draft layout while customizing, else the
        // effective authored/generator/automatic layout.
        let (effective_socket_layout, layout_source) = effective_layout(&definition);
        let draft_layout = profile.socket_layout.clone();
        let shown_layout = draft_layout
            .clone()
            .or_else(|| effective_socket_layout.clone());
        let authored_saved = definition
            .mechanical_profile
            .as_ref()
            .and_then(|profile| profile.socket_layout.as_ref())
            .is_some();
        let layout_source_label = if draft_layout.is_some() && !authored_saved {
            "Customized".to_owned()
        } else {
            match layout_source {
                LayoutSource::Authored => "Authored",
                LayoutSource::Generator => "Generator",
                LayoutSource::Automatic => "Automatic",
                LayoutSource::None => "None",
            }
            .to_owned()
        };
        // Cable display: the ports draft once touched, else the merged
        // authored/registry interfaces.
        let shown_ports = ports().unwrap_or_else(|| library_port_interfaces(&definition));
        let mut cabled_definition = definition.clone();
        cabled_definition.port_interfaces = shown_ports.clone();
        let cable_interface_rows = cable_rows(&cabled_definition);
        let footprint = definition
            .kicad_source
            .as_ref()
            .map(|source| source.source.clone());
        let save_id = definition.id.clone();
        rsx! {
            PanelAccordion { title: format!("{} fit", definition.name), default_open: true,
                Button { onclick: move |_| on_close.call(()), "Cancel" }
                if show_family {
                    SelectField::<Option<MechanicalSwitchFamily>> {
                        label: "Switch fit family", value: profile.switch_family, disabled_reason: read_only.clone(),
                        placeholder: "Select a standard family",
                        options: [(MechanicalSwitchFamily::Mx, "MX"), (MechanicalSwitchFamily::ChocV1, "Choc v1"),
                            (MechanicalSwitchFamily::ChocV2, "Choc v2"),
                            (MechanicalSwitchFamily::GateronLowProfile, "Gateron low profile")].map(|(family, label)| (Some(family), label.to_owned())).to_vec(),
                        on_commit: move |family| if let Some(family) = family { load.call(GeometryRequest::Standard(family)); },
                    }
                }
                if let Some(family) = profile.switch_family {
                    p { "Plate underside to PCB top: {profile.plate_to_pcb:.2} mm" }
                    if show_standard {
                        Button { disabled: busy(), onclick: move |_| load.call(GeometryRequest::Standard(family)), "Use standard cutout" }
                    }
                } else {
                    NumericField { label: "Plate underside to PCB top", unit: "mm", value: profile.plate_to_pcb,
                        min: Some(0.0), step: Some(0.01), disabled_reason: read_only.clone(),
                        on_commit: move |value| draft.with_mut(|profile| profile.plate_to_pcb = value),
                    }
                }
                if let Some(footprint) = footprint {
                    SubSection { title: "Footprint geometry",
                        Button { disabled: busy(),
                            onclick: { let footprint = footprint.clone(); move |_| load.call(GeometryRequest::KiCad { source: footprint.clone(), apply: false }) },
                            "Read KiCad layers"
                        }
                        if let Some(geometry) = geometry() {
                            for primitive in geometry.primitives {
                                SelectField::<Option<MechanicalPurpose>> { key: "{primitive.id}",
                                    label: format!("{} · {}", primitive.layer.as_deref().unwrap_or("Geometry"), primitive.id),
                                    value: purposes().get(&primitive.id).copied(), disabled_reason: read_only.clone(),
                                    options: [(None, "Unused"), (Some(MechanicalPurpose::PlateCutout), "Plate cutout"),
                                        (Some(MechanicalPurpose::ElectricalPcbMountingHole), "PCB mounting hole"),
                                        (Some(MechanicalPurpose::ClearanceEnvelope), "Clearance envelope"),
                                        (Some(MechanicalPurpose::DrawingGuide), "Drawing guide")]
                                        .map(|(purpose, label)| (purpose, label.to_owned())).to_vec(),
                                    on_commit: move |purpose| purposes.with_mut(|mappings| {
                                        if let Some(purpose) = purpose { mappings.insert(primitive.id.clone(), purpose); }
                                        else { mappings.remove(&primitive.id); }
                                    }),
                                }
                            }
                            Button { disabled: busy() || purposes().is_empty(),
                                onclick: move |_| load.call(GeometryRequest::KiCad { source: footprint.clone(), apply: true }),
                                "Apply selected geometry"
                            }
                        }
                    }
                }
                SubSection { title: "Plate cutouts", {contours(draft, false)} }
                div {
                    id: CLEARANCE_SECTION_ID,
                    onmounted: move |event: MountedEvent| {
                        if focus_clearance {
                            spawn(async move {
                                let _ = event.scroll_to(ScrollBehavior::Smooth).await;
                            });
                        }
                    },
                    SubSection { title: "Clearance",
                        p { class: "od-hint", "Production clearance for this part: socket standoff and keep-clear contours used by Case and PCB." }
                        if definition.kind == boardstudio_model::model::PartKind::Controller
                            || !definition.top_interfaces.is_empty()
                            || !definition.port_interfaces.is_empty()
                            || profile.socket.is_some()
                        {
                            {
                                let (socket_choice, socket_draft) = super::LibrarySocketChoice::from_socket(profile.socket);
                                rsx! {
                                    SelectField::<super::LibrarySocketChoice> {
                                        label: "Socket standoff",
                                        value: socket_choice,
                                        disabled_reason: read_only.clone(),
                                        options: vec![
                                            (super::LibrarySocketChoice::Direct, "Direct (0 mm)".to_owned()),
                                            (super::LibrarySocketChoice::MillMaxLow, "Mill-Max low-profile, legacy (2.5 mm)".to_owned()),
                                            (super::LibrarySocketChoice::PinHeader, "Pin header, legacy (5.0 mm)".to_owned()),
                                            (super::LibrarySocketChoice::Custom, "Custom height".to_owned()),
                                            (super::LibrarySocketChoice::AssemblyMillMax315, "Mill-Max 315 + pins (2.41 mm)".to_owned()),
                                            (super::LibrarySocketChoice::AssemblyLowProfile45, "4.5 mm machined + pins".to_owned()),
                                            (super::LibrarySocketChoice::AssemblyFemaleHeader, "Female header + pins (5.0 mm)".to_owned()),
                                            (super::LibrarySocketChoice::AssemblyCustom, "Custom assembly".to_owned()),
                                        ],
                                        on_commit: move |choice: super::LibrarySocketChoice| {
                                            draft.with_mut(|profile| profile.socket = choice.to_socket(socket_draft, profile.socket));
                                        },
                                    }
                                    if socket_choice == super::LibrarySocketChoice::Custom {
                                        NumericField {
                                            label: "Socket height",
                                            unit: "mm",
                                            value: socket_draft.height_mm,
                                            min: Some(0.0),
                                            step: Some(0.5),
                                            disabled_reason: read_only.clone(),
                                            on_commit: move |height| {
                                                draft.with_mut(|profile| {
                                                    profile.socket = super::LibrarySocketChoice::Custom.to_socket(
                                                        super::LibrarySocketDraft { height_mm: height, ..socket_draft },
                                                        profile.socket,
                                                    );
                                                });
                                            },
                                        }
                                    }
                                    if socket_choice.is_assembly() {
                                        SelectField::<McuPinPreset> {
                                            label: "Mating pins",
                                            value: socket_draft.pin,
                                            disabled_reason: read_only.clone(),
                                            options: vec![
                                                (McuPinPreset::MachinedRoundPin, "Machined round pins".to_owned()),
                                                (McuPinPreset::BarePin, "Bare pins".to_owned()),
                                                (McuPinPreset::SquareHeaderPin, "Square header + carrier".to_owned()),
                                                (McuPinPreset::SpringPin, "Spring pins".to_owned()),
                                                (McuPinPreset::DirectSolder, "Direct solder".to_owned()),
                                            ],
                                            on_commit: move |pin: McuPinPreset| {
                                                draft.with_mut(|profile| {
                                                    profile.socket = socket_choice.to_socket(
                                                        super::LibrarySocketDraft { pin, ..socket_draft },
                                                        profile.socket,
                                                    );
                                                });
                                            },
                                        }
                                    }
                                    if socket_choice == super::LibrarySocketChoice::AssemblyCustom {
                                        NumericField {
                                            label: "Housing height",
                                            unit: "mm",
                                            value: socket_draft.housing_mm,
                                            min: Some(0.0),
                                            step: Some(0.1),
                                            disabled_reason: read_only.clone(),
                                            on_commit: move |housing| {
                                                draft.with_mut(|profile| {
                                                    profile.socket = super::LibrarySocketChoice::AssemblyCustom.to_socket(
                                                        super::LibrarySocketDraft { housing_mm: housing, ..socket_draft },
                                                        profile.socket,
                                                    );
                                                });
                                            },
                                        }
                                        NumericField {
                                            label: "Seating datum",
                                            unit: "mm",
                                            value: socket_draft.datum_mm,
                                            min: Some(0.0),
                                            step: Some(0.1),
                                            disabled_reason: read_only.clone(),
                                            on_commit: move |datum| {
                                                draft.with_mut(|profile| {
                                                    profile.socket = super::LibrarySocketChoice::AssemblyCustom.to_socket(
                                                        super::LibrarySocketDraft { datum_mm: datum, ..socket_draft },
                                                        profile.socket,
                                                    );
                                                });
                                            },
                                        }
                                    }
                                }
                            }
                        }
                        {contours(draft, true)}
                    }
                }
                {socket_layout_section(
                    &definition,
                    draft_layout.clone(),
                    shown_layout.clone(),
                    layout_source_label.clone(),
                    read_only.clone(),
                    busy(),
                    draft,
                )}
                {cable_openings_section(
                    cable_interface_rows.clone(),
                    shown_ports.clone(),
                    read_only.clone(),
                    ports,
                )}
                if busy() { div { role: "status", Spinner {} "Loading fit geometry…" } }
                if let Some(message) = error().or_else(|| commit.error()) { Alert { variant: AlertVariant::Destructive, "{message}" } }
                Button { disabled: busy(), onclick: move |_| {
                    if current() {
                        if let Some(layout) = draft().socket_layout.as_ref()
                            && let Err(message) = layout.validate()
                        {
                            error.set(Some(format!("Socket contact groups: {message}")));
                            return;
                        }
                        if let Some(interfaces) = ports().as_ref()
                            && let Err(message) = validate_interfaces(interfaces)
                        {
                            error.set(Some(format!("USB cable openings: {message}")));
                            return;
                        }
                        error.set(None);
                        let resolver = mechanical_profile_resolver(source, save_id.clone(), definition.clone(), draft(), ports());
                        // ADR-0005: the profile save resolves against whatever document is
                        // accepted when it runs, surviving revision advances.
                        let outcome = save_commit.commit_for(
                            &save_scoped,
                            LiveOwner::document(runtime.scope().as_ref())
                                .with_workspace(workspace()),
                            "parts-mechanical-profile",
                            None,
                            || resolver,
                        );
                        if outcome.is_some_and(|result| result.is_ok()) {
                            on_close.call(());
                        }
                    }
                }, "Save fit profile" }
            }
        }
    }

    fn cable_status_text(row: &CableInterfaceRow) -> String {
        match row.effective {
            None => "Receptacle only".to_owned(),
            Some(spec) => {
                let (width, height) = spec.effective_overmold_mm();
                let custom = if spec.overmold.is_some() {
                    "custom"
                } else {
                    "default"
                };
                format!("Pluggable · {custom} {width:.2} × {height:.2} mm overmold")
            }
        }
    }

    fn group_summary_text(group: &boardstudio_model::model::SocketContactGroup) -> String {
        let construction = match group.construction {
            SocketConstruction::Strip => "strip",
            SocketConstruction::Individual => "individual",
        };
        let optional = if group.requirement == SocketRequirement::Optional {
            " · optional"
        } else {
            ""
        };
        format!(
            "{} of {} · {construction}{optional}",
            group.populated_count,
            group.positions.len(),
        )
    }

    /// Socket contact-group editor: read-only effective groups with a
    /// customize action, or explicit per-group construction, requirement,
    /// population and pad membership once customized.
    #[allow(clippy::too_many_arguments)]
    fn socket_layout_section(
        definition: &PartDefinition,
        draft_layout: Option<SocketLayout>,
        shown_layout: Option<SocketLayout>,
        source_label: String,
        read_only: Option<String>,
        busy: bool,
        mut draft: Signal<MechanicalPartProfile>,
    ) -> Element {
        if definition.kind != PartKind::Controller && shown_layout.is_none() {
            return rsx! {};
        }
        let customizing = draft_layout.is_some();
        rsx! {
            SubSection { title: "Socket contact groups",
                p { class: "od-hint", "Mounting contact groups for socket strips. Generator layouts stay fixed unless customized; automatic grouping follows the through-hole pads." }
                if let Some(layout) = shown_layout.clone() {
                    KeyValueRow {
                        label: "Grouping".to_owned(),
                        value: format!(
                            "{source_label} · {} groups · {} pins",
                            layout.groups.len(),
                            populated_pins(&layout),
                        ),
                    }
                }
                if !customizing {
                    if let Some(layout) = shown_layout.clone() {
                        for group in layout.groups.clone() {
                            KeyValueRow {
                                key: "{group.id}",
                                label: group.id.clone(),
                                value: group_summary_text(&group),
                            }
                        }
                        Button {
                            disabled: busy,
                            onclick: {
                                let definition = definition.clone();
                                move |_| {
                                    if let Some(materialized) = materialize_layout(&definition) {
                                        draft.with_mut(|profile| {
                                            profile.socket_layout = Some(materialized);
                                        });
                                    }
                                }
                            },
                            "Customize grouping"
                        }
                    } else {
                        p { class: "od-hint", "No mounting contacts: controllers auto-group through-hole pads." }
                    }
                } else if let Some(layout) = draft_layout.clone() {
                    for group in layout.groups.clone() {
                        ItemCard { key: "{group.id}", title: group.id.clone(),
                            SelectField::<SocketConstruction> {
                                label: "Construction",
                                value: group.construction,
                                disabled_reason: read_only.clone(),
                                options: vec![
                                    (SocketConstruction::Strip, "Continuous strip".to_owned()),
                                    (SocketConstruction::Individual, "Individual receptacles".to_owned()),
                                ],
                                on_commit: {
                                    let group_id = group.id.clone();
                                    move |value: SocketConstruction| {
                                        draft.with_mut(|profile| {
                                            if let Some(layout) = profile.socket_layout.clone() {
                                                profile.socket_layout = Some(set_group_construction(
                                                    &layout, &group_id, value,
                                                ));
                                            }
                                        });
                                    }
                                },
                            }
                            SelectField::<SocketRequirement> {
                                label: "Requirement",
                                value: group.requirement,
                                disabled_reason: read_only.clone(),
                                options: vec![
                                    (SocketRequirement::Required, "Required".to_owned()),
                                    (SocketRequirement::Optional, "Optional".to_owned()),
                                ],
                                on_commit: {
                                    let group_id = group.id.clone();
                                    move |value: SocketRequirement| {
                                        draft.with_mut(|profile| {
                                            if let Some(layout) = profile.socket_layout.clone() {
                                                profile.socket_layout = Some(set_group_requirement(
                                                    &layout, &group_id, value,
                                                ));
                                            }
                                        });
                                    }
                                },
                            }
                            NumericField {
                                label: "Populated positions",
                                value: f64::from(group.populated_count),
                                min: Some(0.0),
                                max: Some(group.positions.len() as f64),
                                step: Some(1.0),
                                precision: 0,
                                disabled_reason: read_only.clone(),
                                on_commit: {
                                    let group_id = group.id.clone();
                                    move |value: f64| {
                                        draft.with_mut(|profile| {
                                            if let Some(layout) = profile.socket_layout.clone() {
                                                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                                                let count = value.round().max(0.0) as u32;
                                                profile.socket_layout = Some(set_group_populated(
                                                    &layout, &group_id, count,
                                                ));
                                            }
                                        });
                                    }
                                },
                            }
                            for (index, pad_id) in group.pad_ids.iter().cloned().enumerate() {
                                div { key: "{pad_id}", class: "od-field-row",
                                    span {
                                        class: "text-xs tabular-nums",
                                        {
                                            let position = group.positions.get(index).copied().unwrap_or(Vec2 { x: 0.0, y: 0.0 });
                                            format!("{pad_id} · ({:.2}, {:.2})", position.x, position.y)
                                        }
                                    }
                                    Button {
                                        variant: ButtonVariant::Ghost,
                                        size: ButtonSize::Sm,
                                        aria_label: "Remove pad {pad_id} from group {group.id}",
                                        onclick: {
                                            let (group_id, pad_id) = (group.id.clone(), pad_id.clone());
                                            move |_| {
                                                draft.with_mut(|profile| {
                                                    if let Some(layout) = profile.socket_layout.clone()
                                                        && let Some(next) = remove_pad_from_group(&layout, &group_id, &pad_id)
                                                    {
                                                        profile.socket_layout = Some(next);
                                                    }
                                                });
                                            }
                                        },
                                        "Remove"
                                    }
                                }
                            }
                            SelectField::<String> {
                                label: "Add a pad",
                                value: String::new(),
                                placeholder: "Select a pad",
                                disabled_reason: read_only.clone(),
                                options: ungrouped_pads(definition, &layout)
                                    .iter()
                                    .map(|pad| (pad.id.clone(), pad.id.clone()))
                                    .collect(),
                                on_commit: {
                                    let group_id = group.id.clone();
                                    let pads_definition = definition.clone();
                                    move |pad_id: String| {
                                        if let Some(pad) = pads_definition
                                            .pads
                                            .iter()
                                            .find(|pad| pad.id == pad_id)
                                        {
                                            draft.with_mut(|profile| {
                                                if let Some(layout) = profile.socket_layout.clone()
                                                    && let Some(next) = add_pad_to_group(&layout, &group_id, pad)
                                                {
                                                    profile.socket_layout = Some(next);
                                                }
                                            });
                                        }
                                    }
                                },
                            }
                            Button {
                                variant: ButtonVariant::Ghost,
                                size: ButtonSize::Sm,
                                disabled: layout.groups.len() <= 1,
                                aria_label: "Remove group {group.id}",
                                onclick: {
                                    let group_id = group.id.clone();
                                    move |_| {
                                        draft.with_mut(|profile| {
                                            if let Some(layout) = profile.socket_layout.clone() {
                                                profile.socket_layout =
                                                    Some(remove_group(&layout, &group_id));
                                            }
                                        });
                                    }
                                },
                                "Remove group"
                            }
                        }
                    }
                    div { class: "flex flex-wrap gap-2",
                        Button {
                            variant: ButtonVariant::Secondary,
                            disabled: busy || ungrouped_pads(definition, &layout).is_empty(),
                            onclick: {
                                let pads_definition = definition.clone();
                                move |_| {
                                    draft.with_mut(|profile| {
                                        if let Some(layout) = profile.socket_layout.clone()
                                            && let Some(pad) = ungrouped_pads(&pads_definition, &layout)
                                                .into_iter()
                                                .next()
                                            && let Some(next) =
                                                add_group_for_pad(&layout, &next_group_id(&layout), pad)
                                        {
                                            profile.socket_layout = Some(next);
                                        }
                                    });
                                }
                            },
                            "Add group"
                        }
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| {
                                draft.with_mut(|profile| profile.socket_layout = None);
                            },
                            "Reset to automatic"
                        }
                    }
                }
            }
        }
    }

    /// USB cable opening editor: per-interface pluggable opt-in plus plug,
    /// overmold, seating and recess overrides.
    fn cable_openings_section(
        rows: Vec<CableInterfaceRow>,
        shown_ports: Vec<PortInterface>,
        read_only: Option<String>,
        mut ports: Signal<Option<Vec<PortInterface>>>,
    ) -> Element {
        if shown_ports.is_empty() {
            return rsx! {};
        }
        rsx! {
            SubSection { title: "USB cable openings",
                p { class: "od-hint", "Pluggable openings sweep the plug nose plus the USB-C overmold/boot envelope. Bundled MCU ports include the practical default; imported ports opt in explicitly." }
                for row in rows {
                    ItemCard {
                        key: "{row.interface.id}",
                        title: format!("{} · {}", row.interface.label, row.interface.id),
                        KeyValueRow {
                            label: "Opening".to_owned(),
                            value: cable_status_text(&row),
                        }
                        ToggleField {
                            label: "Pluggable cable opening",
                            checked: row.recognized,
                            disabled_reason: {
                                let bundled_default = row.recognized
                                    && row.interface.cable_access.is_none();
                                read_only.clone().or_else(|| {
                                    bundled_default.then(|| {
                                        "Bundled default; customize below to override."
                                            .to_owned()
                                    })
                                })
                            },
                            on_commit: {
                                let (interface_id, shown) =
                                    (row.interface.id.clone(), shown_ports.clone());
                                move |enabled: bool| {
                                    ports.set(Some(set_cable(
                                        &shown,
                                        &interface_id,
                                        enabled.then(CableAccessSpec::usb_c_default),
                                    )));
                                }
                            },
                        }
                        if row.recognized && row.interface.cable_access.is_none() {
                            Button {
                                variant: ButtonVariant::Secondary,
                                onclick: {
                                    let (interface_id, shown) =
                                        (row.interface.id.clone(), shown_ports.clone());
                                    move |_| {
                                        ports.set(Some(set_cable(
                                            &shown,
                                            &interface_id,
                                            Some(CableAccessSpec::usb_c_default()),
                                        )));
                                    }
                                },
                                "Customize opening"
                            }
                        }
                        if let Some(cable) = row.interface.cable_access {
                            NumericField {
                                label: "Plug nose width",
                                unit: "mm",
                                value: cable.plug_nose_width_mm,
                                min: Some(0.1),
                                step: Some(0.1),
                                disabled_reason: read_only.clone(),
                                on_commit: {
                                    let (interface_id, shown) =
                                        (row.interface.id.clone(), shown_ports.clone());
                                    move |value: f64| {
                                        if let Some(next) = update_cable(&shown, &interface_id, |cable| {
                                            cable.plug_nose_width_mm = value;
                                        }) {
                                            ports.set(Some(next));
                                        }
                                    }
                                },
                            }
                            NumericField {
                                label: "Plug nose height",
                                unit: "mm",
                                value: cable.plug_nose_height_mm,
                                min: Some(0.1),
                                step: Some(0.1),
                                disabled_reason: read_only.clone(),
                                on_commit: {
                                    let (interface_id, shown) =
                                        (row.interface.id.clone(), shown_ports.clone());
                                    move |value: f64| {
                                        if let Some(next) = update_cable(&shown, &interface_id, |cable| {
                                            cable.plug_nose_height_mm = value;
                                        }) {
                                            ports.set(Some(next));
                                        }
                                    }
                                },
                            }
                            NumericField {
                                label: "Overmold width",
                                unit: "mm",
                                value: cable.effective_overmold_mm().0,
                                min: Some(0.1),
                                step: Some(0.1),
                                disabled_reason: read_only.clone(),
                                on_commit: {
                                    let (interface_id, shown) =
                                        (row.interface.id.clone(), shown_ports.clone());
                                    move |value: f64| {
                                        if let Some(next) = update_cable(&shown, &interface_id, |cable| {
                                            let (_, height) = cable.effective_overmold_mm();
                                            cable.overmold = Some(CableOvermoldSpec {
                                                width_mm: value,
                                                height_mm: height,
                                            });
                                        }) {
                                            ports.set(Some(next));
                                        }
                                    }
                                },
                            }
                            NumericField {
                                label: "Overmold height",
                                unit: "mm",
                                value: cable.effective_overmold_mm().1,
                                min: Some(0.1),
                                step: Some(0.1),
                                disabled_reason: read_only.clone(),
                                on_commit: {
                                    let (interface_id, shown) =
                                        (row.interface.id.clone(), shown_ports.clone());
                                    move |value: f64| {
                                        if let Some(next) = update_cable(&shown, &interface_id, |cable| {
                                            let (width, _) = cable.effective_overmold_mm();
                                            cable.overmold = Some(CableOvermoldSpec {
                                                width_mm: width,
                                                height_mm: value,
                                            });
                                        }) {
                                            ports.set(Some(next));
                                        }
                                    }
                                },
                            }
                            if cable.overmold.is_some() {
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    onclick: {
                                        let (interface_id, shown) =
                                            (row.interface.id.clone(), shown_ports.clone());
                                        move |_| {
                                            if let Some(next) = update_cable(&shown, &interface_id, |cable| {
                                                cable.overmold = None;
                                            }) {
                                                ports.set(Some(next));
                                            }
                                        }
                                    },
                                    "Reset overmold to default"
                                }
                            }
                            NumericField {
                                label: "Seating offset",
                                unit: "mm",
                                value: cable.seating_offset_mm,
                                min: Some(0.1),
                                step: Some(0.1),
                                disabled_reason: read_only.clone(),
                                on_commit: {
                                    let (interface_id, shown) =
                                        (row.interface.id.clone(), shown_ports.clone());
                                    move |value: f64| {
                                        if let Some(next) = update_cable(&shown, &interface_id, |cable| {
                                            cable.seating_offset_mm = value;
                                        }) {
                                            ports.set(Some(next));
                                        }
                                    }
                                },
                            }
                            NumericField {
                                label: "Max recess",
                                unit: "mm",
                                value: cable.max_recess_mm,
                                min: Some(0.1),
                                step: Some(0.5),
                                disabled_reason: read_only.clone(),
                                on_commit: {
                                    let (interface_id, shown) =
                                        (row.interface.id.clone(), shown_ports.clone());
                                    move |value: f64| {
                                        if let Some(next) = update_cable(&shown, &interface_id, |cable| {
                                            cable.max_recess_mm = value;
                                        }) {
                                            ports.set(Some(next));
                                        }
                                    }
                                },
                            }
                        }
                    }
                }
            }
        }
    }

    fn profile_contours(
        profile: &mut MechanicalPartProfile,
        clearance: bool,
    ) -> &mut Vec<Vec<Vec2>> {
        if clearance {
            profile.clearances.get_or_insert_with(Vec::new)
        } else {
            &mut profile.cutouts
        }
    }

    fn contours(mut draft: Signal<MechanicalPartProfile>, clearance: bool) -> Element {
        let data = if clearance {
            draft().clearances.unwrap_or_default()
        } else {
            draft().cutouts
        };

        rsx! {
                Button { onclick: move |_| draft.with_mut(|profile| {
                    profile_contours(profile, clearance).push([(-2.5, -2.5), (2.5, -2.5), (2.5, 2.5), (-2.5, 2.5)].map(|(x, y)| Vec2 { x, y }).into());
                }), if clearance { "Add clearance" } else { "Add cutout" } }
                for (index, contour) in data.into_iter().enumerate() {
                    fieldset { key: "{index}",
                        legend { "Contour {index + 1}" }
                        for (point_index, point) in contour.into_iter().enumerate() {
                            div { class: "grid grid-cols-2 gap-2",
                                for (axis, value) in [("X", point.x), ("Y", point.y)] {
                                    NumericField { key: "{axis}", label: "Vertex {point_index + 1} {axis}", unit: "mm", value,
                                        on_commit: move |value| draft.with_mut(|profile| {
                                            if let Some(point) = profile_contours(profile, clearance).get_mut(index).and_then(|contour| contour.get_mut(point_index)) {
                                                if axis == "X" { point.x = value; } else { point.y = value; }
                                            }
                                        }),
                                    }
                                }
                            }
                        }
                        Button { onclick: move |_| draft.with_mut(|profile| {
                            if let Some(contour) = profile_contours(profile, clearance).get_mut(index)
                                && let Some(point) = contour.last().copied() { contour.push(point); }
                        }), "Add vertex" }
                        Button { onclick: move |_| draft.with_mut(|profile| {
                            let contours = profile_contours(profile, clearance);
                            if index < contours.len() { contours.remove(index); }
                        }), "Remove contour" }
                    }
                }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn switch() -> PartDefinition {
        serde_json::from_value(serde_json::json!({
            "id": "switch", "name": "Switch", "kind": "switch", "courtyard": [], "pads": []
        }))
        .expect("switch fixture")
    }

    #[test]
    fn standard_fit_controls_distinguish_switches_from_saved_family() {
        let mut definition = switch();
        let mut draft = initial_profile(&definition, None);
        draft.switch_family = None;
        assert_eq!(
            standard_profile_controls(&definition, &draft),
            (true, false)
        );
        draft.switch_family = Some(MechanicalSwitchFamily::ChocV1);
        assert_eq!(standard_profile_controls(&definition, &draft), (true, true));
        definition.kind = boardstudio_model::model::PartKind::Passive;
        assert_eq!(
            standard_profile_controls(&definition, &draft),
            (false, true)
        );
    }

    #[test]
    fn clearance_summary_reports_socket_and_contours() {
        let mut definition = switch();
        assert_eq!(
            clearance_summary(&definition),
            ("Direct (0 mm)".to_owned(), "Not defined".to_owned())
        );
        let mut profile = initial_profile(&definition, None);
        profile.socket = Some(boardstudio_model::model::SocketKind::MillMaxLow);
        profile.clearances = Some(vec![Vec::new(), Vec::new()]);
        definition.mechanical_profile = Some(profile);
        assert_eq!(
            clearance_summary(&definition),
            ("2.5 mm".to_owned(), "2 contours".to_owned())
        );
        let request = ProfileEditRequest {
            scope: None,
            definition_id: "switch".into(),
            clearance: true,
        };
        assert!(request.targets(&None, "switch"));
        assert!(!request.targets(&None, "other"));
    }

    #[test]
    fn delayed_geometry_requires_the_same_live_profile_editor() {
        use boardstudio_web_ui_model::Workspace;
        let scene = serde_json::from_value(serde_json::json!({"revision":0,"transactionId":"t","changedIds":[],"transforms":[],"matrixScenes":[],"contours":[],"boardContours":[],"boardReadiness":[],"findings":[],"readiness":{"layout":true,"outline":false,"pcb":false,"case":false}})).unwrap();
        let snapshot = AcceptedSnapshot {
            token: boardstudio_application::SnapshotToken(1),
            session_epoch: boardstudio_application::SessionEpoch(4),
            document: std::sync::Arc::new(boardstudio_model::model::ProjectDoc::empty(
                "project-1",
                "Fixture",
            )),
            scene: std::sync::Arc::new(scene),
        };
        let scope = Scope {
            session_epoch: boardstudio_application::SessionEpoch(4),
            scope_epoch: 2,
            document_id: "project-1".into(),
            board_id: "board-1".into(),
            instance_id: None,
        };
        let owner = CapturedPartsOwner::capture(
            &snapshot,
            Some(scope.clone()),
            Some((Some(scope.clone()), "switch".to_owned())),
            Some(3),
        );
        let selected = Some((Some(scope.clone()), "switch".to_owned()));
        let cur = |live_scope: &Scope, sel, sg, ws| {
            owner.is_current(Some(live_scope), &snapshot, sel, sg, Some(ws))
        };
        assert!(cur(&scope, selected.clone(), 3, Workspace::Parts));
        assert!(!cur(&scope, selected.clone(), 3, Workspace::Layout));
        assert!(!cur(&scope, selected.clone(), 4, Workspace::Parts));
        let mut stale_scope = scope.clone();
        stale_scope.scope_epoch = 3;
        assert!(!cur(&stale_scope, selected.clone(), 3, Workspace::Parts));
    }

    #[test]
    fn loading_a_standard_fit_updates_geometry_and_retains_optional_authored_data() {
        let definition = switch();
        let mut draft = initial_profile(&definition, None);
        draft.clearances = Some(vec![vec![boardstudio_model::model::Vec2 {
            x: 1.0,
            y: 2.0,
        }]]);
        let mut loaded = initial_profile(&definition, None);
        loaded.cutouts = vec![vec![boardstudio_model::model::Vec2 { x: -2.0, y: 3.0 }]];
        let cutouts = loaded.cutouts.clone();

        merge_standard_profile(&mut draft, loaded, MechanicalSwitchFamily::ChocV1, 2.2);

        assert_eq!(draft.switch_family, Some(MechanicalSwitchFamily::ChocV1));
        assert_eq!(draft.plate_to_pcb, 2.2);
        assert_eq!(draft.cutouts, cutouts);
        assert_eq!(draft.clearances.unwrap()[0][0].x, 1.0);
    }
}
