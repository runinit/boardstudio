use boardstudio_core_kernel::generators;
use boardstudio_core_kernel::hash::sha256_hex;
use boardstudio_model::model::{PartDefinition, PartKind, ProjectDoc};
use serde::Deserialize;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

// Fetched-source cache shared by both `imported_parts_json` backends below.
thread_local! {
    static IMPORTED_JSON: std::cell::OnceCell<Rc<String>> =
        const { std::cell::OnceCell::new() };
}

/// Native builds read the parts catalogue straight from the source tree (allowlisted:
/// the bundled-JSON-vs-fetch pair below is the only per-target split in this crate).
#[cfg(not(target_arch = "wasm32"))]
async fn imported_parts_json() -> Result<Rc<String>, String> {
    if let Some(cached) = IMPORTED_JSON.with(|cache| cache.get().cloned()) {
        return Ok(cached);
    }
    const BUNDLED: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../catalogue/parts/imported-parts.json"
    ));
    Ok(IMPORTED_JSON.with(|cache| cache.get_or_init(|| Rc::new(BUNDLED.to_owned())).clone()))
}

/// In-flight single-threaded fetch state so simultaneous callers share one request.
#[cfg(target_arch = "wasm32")]
struct InFlightJson {
    result: Option<Result<Rc<String>, String>>,
    aborted: bool,
    waiters: Vec<std::task::Waker>,
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static IMPORTED_JSON_IN_FLIGHT: RefCell<Option<Rc<RefCell<InFlightJson>>>> =
        const { RefCell::new(None) };
}

#[cfg(target_arch = "wasm32")]
struct FlightResetOnDrop(Option<Rc<RefCell<InFlightJson>>>);

#[cfg(target_arch = "wasm32")]
impl Drop for FlightResetOnDrop {
    fn drop(&mut self) {
        let Some(flight) = self.0.take() else {
            return;
        };
        IMPORTED_JSON_IN_FLIGHT.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(current, &flight))
            {
                *slot = None;
            }
        });
        let waiters = {
            let mut state = flight.borrow_mut();
            state.aborted = true;
            std::mem::take(&mut state.waiters)
        };
        for waker in waiters {
            waker.wake();
        }
    }
}

/// Fetch the staged `assets/imported-parts.min.json` once per page load through the
/// `host::dom` facade; concurrent in-flight and later calls reuse the single fetch/cache.
#[cfg(target_arch = "wasm32")]
async fn imported_parts_json() -> Result<Rc<String>, String> {
    use boardstudio_web_host::dom;
    use std::future::poll_fn;
    use std::task::Poll;

    loop {
        if let Some(cached) = IMPORTED_JSON.with(|cache| cache.get().cloned()) {
            return Ok(cached);
        }
        if let Some(existing) = IMPORTED_JSON_IN_FLIGHT.with(|slot| slot.borrow().clone()) {
            let result = poll_fn(|cx| {
                let mut state = existing.borrow_mut();
                if let Some(result) = state.result.clone() {
                    Poll::Ready(Some(result))
                } else if state.aborted {
                    Poll::Ready(None)
                } else {
                    if !state
                        .waiters
                        .iter()
                        .any(|waker| waker.will_wake(cx.waker()))
                    {
                        state.waiters.push(cx.waker().clone());
                    }
                    Poll::Pending
                }
            })
            .await;
            if let Some(result) = result {
                return result;
            }
            continue;
        }

        let flight = Rc::new(RefCell::new(InFlightJson {
            result: None,
            aborted: false,
            waiters: Vec::new(),
        }));
        IMPORTED_JSON_IN_FLIGHT.with(|slot| {
            *slot.borrow_mut() = Some(flight.clone());
        });
        let mut guard = FlightResetOnDrop(Some(flight.clone()));

        let outcome = async {
            let url = dom::resource_url("assets/imported-parts.min.json")?;
            let bytes = dom::fetch_bytes(&url).await?;
            let text = String::from_utf8(bytes)
                .map_err(|error| format!("Imported component definitions are invalid: {error}"))?;
            Ok(IMPORTED_JSON.with(|cache| cache.get_or_init(|| Rc::new(text)).clone()))
        }
        .await;

        let waiters = {
            let mut state = flight.borrow_mut();
            state.result = Some(outcome.clone());
            std::mem::take(&mut state.waiters)
        };
        IMPORTED_JSON_IN_FLIGHT.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(current, &flight))
            {
                *slot = None;
            }
        });
        guard.0 = None;
        for waker in waiters {
            waker.wake();
        }
        return outcome;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogueSource {
    Generator,
    Imported,
    Project,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogEntry {
    pub definition: Rc<PartDefinition>,
    pub source: CatalogueSource,
}

#[derive(Debug)]
pub struct CatalogGroup<'a> {
    pub label: &'static str,
    pub entries: Vec<&'a CatalogEntry>,
}

impl CatalogEntry {
    pub fn matches_library_search(&self, query: &str) -> bool {
        query.is_empty() || self.library_search_text().to_lowercase().contains(query)
    }

    pub fn matches(&self, query: &str, category_label: &'static str) -> bool {
        query.is_empty()
            || format!("{} {category_label}", self.library_search_text())
                .to_lowercase()
                .contains(query)
    }

    fn library_search_text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            preferred_label(&self.definition),
            self.definition.name,
            kind_search_label(&self.definition.kind),
            self.definition
                .generator
                .as_ref()
                .map(|generator| generator.source.as_str())
                .unwrap_or_default(),
            search_aliases(&self.definition),
        )
    }
}

fn kind_search_label(kind: &PartKind) -> &'static str {
    match kind {
        PartKind::Switch => "switch",
        PartKind::Controller => "controller",
        PartKind::Connector => "connector",
        PartKind::Encoder => "encoder",
        PartKind::Passive => "passive",
        PartKind::Utility => "utility",
        PartKind::Custom => "custom",
    }
}

#[derive(Deserialize)]
struct ImportedCatalogue {
    parts: Vec<ImportedPart>,
}

#[derive(Deserialize)]
struct ImportedPart {
    definition: PartDefinition,
}

struct CachedCatalogue {
    imported_source_hash: String,
    reversible: bool,
    entries: Rc<Vec<CatalogEntry>>,
}

struct CachedImported {
    source_hash: String,
    definitions: Rc<Vec<PartDefinition>>,
}

thread_local! {
    static BUNDLED_CACHE: RefCell<Vec<CachedCatalogue>> = const { RefCell::new(Vec::new()) };
    static IMPORTED_PARSED: RefCell<Option<CachedImported>> = const { RefCell::new(None) };
    static RAW_GENERATORS: RefCell<Option<Rc<Vec<PartDefinition>>>> = const { RefCell::new(None) };
    static GENERATED_CACHE: RefCell<HashMap<bool, Rc<Vec<PartDefinition>>>> = RefCell::new(HashMap::new());
    static SINGLE_GENERATOR_CACHE: RefCell<HashMap<(String, bool), Rc<PartDefinition>>> = RefCell::new(HashMap::new());
}

fn raw_generators() -> Result<Rc<Vec<PartDefinition>>, String> {
    if let Some(cached) = RAW_GENERATORS.with(|cache| cache.borrow().clone()) {
        return Ok(cached);
    }
    let generated = Rc::new(generators::catalogue()?);
    RAW_GENERATORS.with(|cache| {
        *cache.borrow_mut() = Some(generated.clone());
    });
    Ok(generated)
}

pub fn load_generator_definition(
    source: &str,
    reversible: bool,
) -> Result<Rc<PartDefinition>, String> {
    let key = (source.to_owned(), reversible);
    if let Some(cached) = SINGLE_GENERATOR_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return Ok(cached);
    }
    let raw = raw_generators()?;
    let mut matches = raw.iter().filter(|definition| {
        definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == source)
    });
    let template = matches
        .next()
        .ok_or_else(|| format!("Bundled generator template {source} is unavailable."))?;
    if matches.next().is_some() {
        return Err(format!("Bundled generator template {source} is ambiguous."));
    }
    let (normalized, _) = construction_definition_with_support(template.clone(), reversible)?;
    let definition = Rc::new(normalized);
    SINGLE_GENERATOR_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, definition.clone());
    });
    Ok(definition)
}

pub fn load_bundled_generators(reversible: bool) -> Result<Rc<Vec<PartDefinition>>, String> {
    if let Some(cached) = GENERATED_CACHE.with(|cache| cache.borrow().get(&reversible).cloned()) {
        return Ok(cached);
    }
    let raw = raw_generators()?;
    let generated: Result<Vec<PartDefinition>, String> = raw
        .iter()
        .cloned()
        .map(|definition| {
            construction_definition_with_support(definition, reversible).map(|(d, _)| d)
        })
        .collect();
    let generated = Rc::new(generated?);
    GENERATED_CACHE.with(|cache| {
        cache.borrow_mut().insert(reversible, generated.clone());
    });
    Ok(generated)
}

fn imported_parts_hash(source: &str) -> String {
    sha256_hex(source.as_bytes())
}

fn parsed_imported_definitions(
    imported_source: &str,
) -> Result<(String, Rc<Vec<PartDefinition>>), String> {
    if let Some(cached) = IMPORTED_PARSED.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .map(|c| (c.source_hash.clone(), c.definitions.clone()))
    }) {
        return Ok(cached);
    }
    let source_hash = imported_parts_hash(imported_source);
    let imported: ImportedCatalogue = serde_json::from_str(imported_source)
        .map_err(|error| format!("Imported component definitions are invalid: {error}"))?;
    let definitions = Rc::new(
        imported
            .parts
            .into_iter()
            .map(|part| part.definition)
            .collect::<Vec<_>>(),
    );
    IMPORTED_PARSED.with(|cache| {
        *cache.borrow_mut() = Some(CachedImported {
            source_hash: source_hash.clone(),
            definitions: definitions.clone(),
        });
    });
    Ok((source_hash, definitions))
}

/// Return the already-parsed bundled catalogue synchronously when warm.
/// Avoids an extra `None -> Some` async resource render cycle on warm tab re-entry.
pub fn cached_bundled(reversible: bool) -> Option<Rc<Vec<CatalogEntry>>> {
    let source_hash = IMPORTED_PARSED.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .map(|cached| cached.source_hash.clone())
    })?;
    BUNDLED_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|cached| {
                cached.reversible == reversible && cached.imported_source_hash == source_hash
            })
            .map(|cached| cached.entries.clone())
    })
}

pub async fn load_bundled(reversible: bool) -> Result<Rc<Vec<CatalogEntry>>, String> {
    let imported_source = imported_parts_json().await?;
    let (imported_source_hash, imported_raw) = parsed_imported_definitions(&imported_source)?;
    if let Some(entries) = BUNDLED_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|cached| {
                cached.reversible == reversible
                    && cached.imported_source_hash == imported_source_hash
            })
            .map(|cached| cached.entries.clone())
    }) {
        return Ok(entries);
    }

    let generated = load_bundled_generators(reversible)?;
    let imported = imported_raw
        .iter()
        .cloned()
        .map(|definition| {
            if definition.generator.is_none() {
                Ok(definition)
            } else {
                construction_definition_with_support(definition, reversible).map(|(d, _)| d)
            }
        })
        .collect::<Result<Vec<_>, String>>()?;
    let entries = Rc::new(merge_bundled_sources(&generated, &imported));
    BUNDLED_CACHE.with(|cache| {
        cache.borrow_mut().push(CachedCatalogue {
            imported_source_hash,
            reversible,
            entries: entries.clone(),
        });
    });
    Ok(entries)
}

fn upsert_entries(
    entries: &mut Vec<CatalogEntry>,
    positions: &mut HashMap<String, usize>,
    definitions: &[PartDefinition],
    source: CatalogueSource,
) {
    for definition in definitions {
        if let Some(index) = positions.get(&definition.id).copied() {
            entries[index] = CatalogEntry {
                definition: Rc::new(definition.clone()),
                source,
            };
        } else {
            positions.insert(definition.id.clone(), entries.len());
            entries.push(CatalogEntry {
                definition: Rc::new(definition.clone()),
                source,
            });
        }
    }
}

fn merge_bundled_sources(
    generated: &[PartDefinition],
    imported: &[PartDefinition],
) -> Vec<CatalogEntry> {
    let mut entries = Vec::with_capacity(generated.len() + imported.len());
    let mut positions = HashMap::<String, usize>::with_capacity(entries.capacity());
    upsert_entries(
        &mut entries,
        &mut positions,
        generated,
        CatalogueSource::Generator,
    );
    upsert_entries(
        &mut entries,
        &mut positions,
        imported,
        CatalogueSource::Imported,
    );
    entries
}

pub fn merge_project_overrides(
    bundled: &[CatalogEntry],
    project: &[PartDefinition],
) -> Vec<CatalogEntry> {
    let mut entries = bundled.to_vec();
    let mut positions = HashMap::<String, usize>::with_capacity(entries.len() + project.len());
    for (index, entry) in entries.iter().enumerate() {
        positions.insert(entry.definition.id.clone(), index);
    }
    upsert_entries(
        &mut entries,
        &mut positions,
        project,
        CatalogueSource::Project,
    );
    entries
}

pub fn catalogue_choices(entries: &[CatalogEntry]) -> Vec<&CatalogEntry> {
    entries
        .iter()
        .filter(|entry| is_catalogue_choice(entry))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogCategory {
    Switches,
    Controllers,
    Stabilizers,
    Displays,
    Connectors,
    Input,
    Led,
    Mounting,
    Utility,
}

impl CatalogCategory {
    pub const ALL: &'static [Self] = &[
        Self::Switches,
        Self::Controllers,
        Self::Stabilizers,
        Self::Displays,
        Self::Connectors,
        Self::Input,
        Self::Led,
        Self::Mounting,
        Self::Utility,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Switches => "Switches",
            Self::Controllers => "Controllers",
            Self::Stabilizers => "Stabilizers",
            Self::Displays => "Displays",
            Self::Connectors => "Connectors",
            Self::Input => "Input",
            Self::Led => "LED",
            Self::Mounting => "Mounting",
            Self::Utility => "Utility",
        }
    }
}

fn has_led_token(text: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|token| matches!(token, "led" | "leds" | "sk6812mini" | "ws2812" | "rgb"))
}

pub fn catalog_category(definition: &PartDefinition) -> CatalogCategory {
    let source = definition
        .generator
        .as_ref()
        .map(|generator| generator.source.as_str())
        .unwrap_or_default();
    let haystack = format!("{} {source} {}", definition.id, definition.name).to_ascii_lowercase();
    match definition.kind {
        PartKind::Switch => CatalogCategory::Switches,
        PartKind::Controller => CatalogCategory::Controllers,
        PartKind::Connector => CatalogCategory::Connectors,
        PartKind::Encoder => CatalogCategory::Input,
        PartKind::Passive | PartKind::Utility | PartKind::Custom => {
            if haystack.contains("stab") {
                CatalogCategory::Stabilizers
            } else if haystack.contains("display")
                || haystack.contains("ssd1306")
                || haystack.contains("nice_view")
                || haystack.contains("nice view")
                || haystack.contains("oled")
            {
                CatalogCategory::Displays
            } else if haystack.contains("trackpoint")
                || haystack.contains("encoder")
                || haystack.contains("reset")
                || haystack.contains("power_switch")
                || haystack.contains("switch_power")
                || haystack.contains("switch power")
                || haystack.contains("switch_reset")
                || haystack.contains("switch reset")
            {
                CatalogCategory::Input
            } else if has_led_token(&haystack) {
                CatalogCategory::Led
            } else if haystack.contains("mounting")
                || haystack.contains("gasket")
                || haystack.contains("slit")
            {
                CatalogCategory::Mounting
            } else {
                CatalogCategory::Utility
            }
        }
    }
}

pub fn group_choices(entries: &[CatalogEntry]) -> Vec<CatalogGroup<'_>> {
    let choices = catalogue_choices(entries);
    CatalogCategory::ALL
        .iter()
        .filter_map(|&category| {
            let entries = choices
                .iter()
                .copied()
                .filter(|entry| catalog_category(&entry.definition) == category)
                .collect::<Vec<_>>();
            (!entries.is_empty()).then_some(CatalogGroup {
                label: category.label(),
                entries,
            })
        })
        .collect()
}

pub fn preferred_label(definition: &PartDefinition) -> &str {
    match definition.id.as_str() {
        "generator:ceoloide/switch_mx" => "MX switch",
        "generator:ceoloide/switch_choc_v1_v2" => "Choc V1 / V2 switch",
        "generator:ceoloide/switch_gateron_ks27_ks33" => "Gateron KS27 / KS33 switch",
        "generator:ceoloide/diode_tht_sod123" => "Matrix diode (SOD-123 / THT)",
        "generator:ceoloide/led_sk6812mini-e" => "SK6812 MINI-E",
        _ => &definition.name,
    }
}

/// Whether a source is a built-in generator. Definition IDs are project-owned identities and
/// are not a reliable proxy for generator membership.
pub async fn is_generator_source(source: String) -> Result<bool, String> {
    Ok(generators::is_generator(&source))
}

pub async fn generator_parameter_schema(
    source: &str,
) -> Result<std::collections::BTreeMap<String, serde_json::Value>, String> {
    if !generators::is_generator(source) {
        return Ok(Default::default());
    }
    generators::parameter_schema(source)
}

/// Normalize a matrix-owned generator clone with the built-in generators.
pub async fn normalize_matrix_definition(
    definition: PartDefinition,
) -> Result<PartDefinition, String> {
    normalize_generator_definition(definition).await
}

/// Normalize a transient Parts generator candidate through the same service used for
/// construction. This does not edit the accepted document.
pub async fn normalize_generator_definition(
    definition: PartDefinition,
) -> Result<PartDefinition, String> {
    let Some(generator) = definition.generator.as_ref() else {
        return Err(format!(
            "Matrix component {} has no generator definition.",
            definition.id
        ));
    };
    let source = generator.source.clone();
    if !generators::is_generator(&source) {
        return Err(format!(
            "Matrix component {} does not use a supported footprint generator.",
            definition.id
        ));
    }
    let id = definition.id.clone();
    let normalized = generators::normalize_definition(definition)
        .map_err(|error| format!("Could not normalize {source}: {error}"))?;
    if normalized.id != id
        || normalized
            .generator
            .as_ref()
            .map(|item| item.source.as_str())
            != Some(source.as_str())
    {
        return Err(format!(
            "Normalizing matrix component {id} changed its identity or generator source."
        ));
    }
    Ok(normalized)
}

fn construction_definition_with_support(
    mut definition: PartDefinition,
    reversible: bool,
) -> Result<(PartDefinition, bool), String> {
    let Some(generator) = definition.generator.as_mut() else {
        return Ok((definition, false));
    };
    let source = generator.source.clone();
    if !generators::is_generator(&source)
        || !generators::parameter_schema(&source)?.contains_key("reversible")
    {
        return Ok((definition, false));
    }

    generator
        .parameters
        .insert("reversible".into(), serde_json::Value::Bool(reversible));
    if matches!(
        source.as_str(),
        "ceoloide/switch_mx" | "ceoloide/switch_choc_v1_v2"
    ) && !generator.parameters.contains_key("side")
    {
        // In Ergogen's switch_mx / switch_choc_v1_v2, `side` names the hotswap
        // socket side; defaulting to `"B"` places the switch on the front (top)
        // of the PCB and the hotswap socket underneath.
        generator
            .parameters
            .insert("side".into(), serde_json::Value::String("B".into()));
    }
    if reversible && source == "ceoloide/switch_gateron_ks27_ks33" {
        generator
            .parameters
            .insert("hotswap".into(), serde_json::Value::Bool(false));
        generator
            .parameters
            .insert("solder".into(), serde_json::Value::Bool(true));
    }

    let normalized = generators::normalize_definition(definition)
        .map_err(|error| format!("Could not normalize {source}: {error}"))?;
    Ok((normalized, true))
}

/// The generator normalizer for an intent: reversible layouts re-normalize
/// through the generators, everything else passes definitions through.
type SetupNormalize = fn(&PartDefinition, bool) -> Result<(PartDefinition, bool), String>;

fn normalize_for_intent(intent: &crate::physical_setup::SetupIntent) -> SetupNormalize {
    use crate::physical_setup::SetupIntent;
    match intent {
        SetupIntent::ReversibleLayout(_) => {
            |d, e| construction_definition_with_support(d.clone(), e)
        }
        _ => |d, _| Ok((d.clone(), false)),
    }
}

/// Prepare a project setup proposal through catalogue-owned helpers; callers receive
/// proposals, not access to the generators.
pub fn prepare_physical_setup_proposal(
    accepted: &ProjectDoc,
    intent: crate::physical_setup::SetupIntent,
) -> Result<ProjectDoc, String> {
    let normalize = normalize_for_intent(&intent);
    crate::physical_setup::propose(accepted, intent, normalize)
}

pub async fn prepare_physical_setup_proposal_from_package(
    accepted: &ProjectDoc,
    intent: crate::physical_setup::SetupIntent,
) -> Result<ProjectDoc, String> {
    prepare_physical_setup_proposal(accepted, intent)
}

/// Prepare a pair-aware setup proposal through catalogue-owned helpers.
///
/// The document-only [`prepare_physical_setup_proposal`] stays the view for callers
/// that never establish a pair; the physical-setup caller uses this one so an
/// eligible mirror pair is not discarded, and applies it through Core's typed
/// mechanical operation when Session executes the intent.
pub fn prepare_physical_setup_proposal_with_pair(
    accepted: &ProjectDoc,
    intent: crate::physical_setup::SetupIntent,
) -> Result<crate::physical_setup::PhysicalSetupProposal, String> {
    let normalize = normalize_for_intent(&intent);
    crate::physical_setup::propose_with_mirror_pair(accepted, intent, normalize)
}

#[cfg(test)]
mod generator_tests {
    use super::*;
    use crate::physical_setup::SetupIntent;
    use boardstudio_model::model::HardwareConfiguration;
    use serde_json::json;

    fn bundled_definition(source: &str) -> PartDefinition {
        generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|definition| {
                definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == source)
            })
            .unwrap_or_else(|| panic!("catalogue contains {source}"))
    }

    #[test]
    fn reversible_proposal_uses_gateron_normalizer() {
        let gateron = bundled_definition("ceoloide/switch_gateron_ks27_ks33");
        let original = gateron.clone();
        let mut document = ProjectDoc::empty("packaged-test", "Packaged module test");
        document.definitions = vec![gateron.clone()];
        document.parts.push(
            serde_json::from_value(json!({
                "id":"gateron-1","definitionId":gateron.id,"reference":"SW1",
                "pose":{"at":{"x":0,"y":0},"rotation":0},"side":"front",
                "generatorParameters":{"reversible":false,"custom":"keep"}
            }))
            .unwrap(),
        );
        document.hardware = Some(HardwareConfiguration::default());
        let accepted = document.clone();

        let proposal =
            prepare_physical_setup_proposal(&document, SetupIntent::ReversibleLayout(true))
                .expect("prepare reversible project proposal");

        assert_eq!(
            document, accepted,
            "proposal does not mutate accepted input"
        );
        assert_eq!(
            document.definitions[0], original,
            "source definition remains intact"
        );
        let generator = proposal.definitions[0].generator.as_ref().unwrap();
        assert_eq!(generator.parameters.get("reversible"), Some(&json!(true)));
        assert_eq!(generator.parameters.get("hotswap"), Some(&json!(false)));
        assert_eq!(generator.parameters.get("solder"), Some(&json!(true)));
        let part = &proposal.parts[0];
        assert_eq!(
            part.generator_parameters
                .as_ref()
                .unwrap()
                .get("reversible"),
            Some(&json!(true))
        );
        assert_eq!(
            part.generator_parameters.as_ref().unwrap().get("custom"),
            Some(&json!("keep"))
        );
        assert_eq!(
            proposal.parameters.get("reversibleLayout"),
            Some(&json!(true))
        );
    }

    #[test]
    fn matrix_definition_clone_normalizes_through_the_generator() {
        let mut matrix_switch = bundled_definition("ceoloide/switch_mx");
        matrix_switch.id = "assembly-preset-mx-solder-south-matrix-test-0/definition/switch".into();
        let generator = matrix_switch.generator.as_mut().unwrap();
        generator.parameters.insert("hotswap".into(), json!(true));
        generator.parameters.insert("solder".into(), json!(false));
        generator
            .parameters
            .insert("include_keycap".into(), json!(true));
        generator.parameters.insert("side".into(), json!("B"));
        let normalized = futures_lite_block_on(normalize_matrix_definition(matrix_switch))
            .expect("matrix definition clone normalizes");
        assert_eq!(
            normalized.id,
            "assembly-preset-mx-solder-south-matrix-test-0/definition/switch"
        );
        let generator = normalized.generator.as_ref().unwrap();
        assert_eq!(generator.parameters.get("hotswap"), Some(&json!(true)));
        assert_eq!(generator.parameters.get("solder"), Some(&json!(false)));
        assert_eq!(
            generator.parameters.get("include_keycap"),
            Some(&json!(true))
        );
        assert!(!normalized.pads.is_empty());
        assert!(!normalized.courtyard.is_empty());
    }

    #[test]
    fn hotswap_switch_generators_default_socket_to_back_side() {
        for source in ["ceoloide/switch_mx", "ceoloide/switch_choc_v1_v2"] {
            let def = load_generator_definition(source, false).expect("switch generator loads");
            let params = &def.generator.as_ref().unwrap().parameters;
            assert_eq!(params.get("side"), Some(&json!("B")), "{source}");
        }
    }

    /// The async wrappers do no asynchronous work, so one poll completes them.
    fn futures_lite_block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => value,
            std::task::Poll::Pending => panic!("generator wrapper suspended"),
        }
    }
}

fn search_aliases(definition: &PartDefinition) -> &'static str {
    match definition.id.as_str() {
        "generator:ceoloide/led_sk6812mini-e" => "RGB LED reverse mount",
        _ if matches!(&definition.kind, PartKind::Switch) => "solder hotswap",
        _ => "",
    }
}

fn is_catalogue_choice(entry: &CatalogEntry) -> bool {
    entry
        .definition
        .generator
        .as_ref()
        .is_none_or(|generator| generator.source != "infused-kim/nice_nano_pretty")
        && !is_assembly_snapshot(&entry.definition)
        && !is_vik_part(&entry.definition)
}

fn is_vik_part(definition: &PartDefinition) -> bool {
    // Retain imported definitions for saved-project resolution, but do not offer
    // their unfinished VIK connector/embedded-circuit parts as new v1 choices.
    let id = definition.id.to_ascii_lowercase();
    id.starts_with("vik:")
        || id.contains("/definition/vik:")
        || definition
            .hardware_profile
            .as_ref()
            .is_some_and(|profile| profile.vik_role.is_some())
}

pub fn is_assembly_snapshot(definition: &PartDefinition) -> bool {
    if definition.kicad_source.is_some() {
        return false;
    }
    const ASSEMBLY_PREFIX: &str = "assembly-";
    const MARKER: &[u8] = b"/definition/";
    let id = definition.id.as_str();
    let bytes = id.as_bytes();
    let has_assembly_prefix = id
        .get(..ASSEMBLY_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(ASSEMBLY_PREFIX));
    if has_assembly_prefix
        && bytes
            .windows(MARKER.len())
            .enumerate()
            .any(|(position, candidate)| {
                position > ASSEMBLY_PREFIX.len()
                    && candidate.eq_ignore_ascii_case(MARKER)
                    && id
                        .get(ASSEMBLY_PREFIX.len()..position)
                        .is_some_and(js_regex_dot_matches)
            })
    {
        return true;
    }
    bytes
        .windows(MARKER.len())
        .enumerate()
        .any(|(position, candidate)| {
            position == 36
                && candidate.eq_ignore_ascii_case(MARKER)
                && id.get(..position).is_some_and(is_uuid)
        })
}

fn js_regex_dot_matches(text: &str) -> bool {
    !text
        .chars()
        .any(|character| matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
}

fn is_uuid(value: &str) -> bool {
    if value.len() != 36 {
        return false;
    }
    value.bytes().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMPORTED_PARTS_JSON: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../catalogue/parts/imported-parts.json"
    ));

    #[test]
    fn saved_vik_parts_are_not_new_catalogue_choices() {
        let ordinary = imported_definitions().remove(0);
        let mut source_connector = ordinary.clone();
        source_connector.id = "vik:source:horizontal-host-connector".into();
        let mut embedded = ordinary.clone();
        embedded.id = "embedded/review/definition/vik:haptic/component/5".into();
        let entries = [ordinary, source_connector, embedded]
            .into_iter()
            .map(|definition| CatalogEntry {
                definition: Rc::new(definition),
                source: CatalogueSource::Project,
            })
            .collect::<Vec<_>>();

        let choices = catalogue_choices(&entries);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].definition.id, entries[0].definition.id);
    }

    fn imported_definitions() -> Vec<PartDefinition> {
        let catalogue: ImportedCatalogue =
            serde_json::from_str(IMPORTED_PARTS_JSON).expect("bundled imported definitions decode");
        catalogue
            .parts
            .into_iter()
            .map(|part| part.definition)
            .collect()
    }

    #[test]
    fn every_imported_static_definition_decodes_as_the_existing_core_type() {
        let definitions = imported_definitions();
        assert!(!definitions.is_empty());
        assert!(
            definitions
                .iter()
                .all(|definition| definition.kicad_source.is_some())
        );
    }

    #[test]
    fn reviewed_stabilizers_decode_with_authored_courtyards() {
        use boardstudio_model::model::EnvelopeOrigin;

        let definitions = imported_definitions();
        for id in [
            "kicad:marbastlib/STAB_MX_2u",
            "kicad:marbastlib/STAB_MX_6.25u",
        ] {
            let definition = definitions
                .iter()
                .find(|definition| definition.id == id)
                .unwrap_or_else(|| panic!("Missing bundled definition {id}"));
            assert_eq!(
                definition
                    .envelope_source
                    .as_ref()
                    .and_then(|source| source.courtyard.as_ref()),
                Some(&EnvelopeOrigin::Authored),
                "{id}"
            );
            assert!(definition.envelope_notice.is_none(), "{id}");
            assert!(definition.courtyard.len() >= 3, "{id}");
        }

        let mut unqualified = definitions
            .iter()
            .filter(|definition| definition.id.starts_with("thqwgd001:"))
            .peekable();
        assert!(unqualified.peek().is_some());
        for definition in unqualified {
            assert_eq!(
                definition
                    .envelope_source
                    .as_ref()
                    .and_then(|source| source.courtyard.as_ref()),
                Some(&EnvelopeOrigin::Generated),
                "{}",
                definition.id
            );
        }
    }

    #[test]
    fn imported_and_project_overrides_keep_the_first_id_position() {
        let actual = imported_definitions().remove(0);
        let id = actual.id.clone();
        let mut generated = actual.clone();
        generated.name = "Generator value".into();
        let mut imported = actual.clone();
        imported.name = "Imported value".into();
        let bundled = merge_bundled_sources(&[generated], &[imported]);
        assert_eq!(bundled.len(), 1);
        assert_eq!(bundled[0].definition.name, "Imported value");
        assert_eq!(bundled[0].source, CatalogueSource::Imported);

        let mut project = actual;
        project.name = "Project override".into();
        let entries = merge_project_overrides(&bundled, &[project]);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].definition.id, id);
        assert_eq!(entries[0].definition.name, "Project override");
        assert_eq!(entries[0].source, CatalogueSource::Project);
    }

    #[test]
    fn overlay_and_selected_handle_share_untouched_bundled_definitions() {
        let definitions = imported_definitions();
        let mut overridden = definitions[0].clone();
        overridden.name = "Bundled value".into();
        let untouched = definitions[1].clone();
        let bundled = merge_bundled_sources(&[overridden.clone(), untouched], &[]);
        let untouched_definition = Rc::clone(&bundled[1].definition);

        let mut project_override = overridden;
        project_override.name = "Project value".into();
        let merged = merge_project_overrides(&bundled, &[project_override]);
        assert!(Rc::ptr_eq(&untouched_definition, &merged[1].definition));
        let selected_handle = merged[1].clone();
        assert!(Rc::ptr_eq(
            &untouched_definition,
            &selected_handle.definition
        ));
    }

    #[test]
    fn category_remains_searchable_alongside_special_search_aliases() {
        let mut led = imported_definitions().remove(0);
        led.id = "generator:ceoloide/led_sk6812mini-e".into();
        led.kind = PartKind::Passive;
        let entry = CatalogEntry {
            definition: Rc::new(led),
            source: CatalogueSource::Generator,
        };
        assert!(entry.matches("passives & leds", "Passives & LEDs"));
        assert!(!entry.matches_library_search("passives & leds"));
        assert!(entry.matches("rgb led reverse mount", "Passives & LEDs"));
        assert!(entry.matches_library_search("rgb led reverse mount"));

        let mut switch = (*entry.definition).clone();
        switch.id = "generator:ceoloide/switch_mx".into();
        switch.kind = PartKind::Switch;
        let entry = CatalogEntry {
            definition: Rc::new(switch),
            source: CatalogueSource::Generator,
        };
        assert!(entry.matches("switches", "Switches"));
        assert!(!entry.matches_library_search("switches"));
        assert!(entry.matches("solder hotswap", "Switches"));
        assert!(entry.matches_library_search("solder hotswap"));
    }

    #[test]
    fn assembly_dot_matches_javascript_line_terminator_rules() {
        for terminator in ["\n", "\r", "\u{2028}", "\u{2029}"] {
            assert!(!js_regex_dot_matches(&format!("before{terminator}after")));
        }
        assert!(js_regex_dot_matches("parent/child"));
    }

    #[test]
    fn catalog_hides_retired_generator_and_unassigned_assembly_snapshots() {
        let mut definitions = imported_definitions();
        let mut snapshot = definitions[0].clone();
        snapshot.id = "assembly-preset-mx-rgb-south-matrix-0/definition/switch".into();
        snapshot.kicad_source = None;
        snapshot.generator = None;
        definitions.push(snapshot);
        let mut uppercase_snapshot = definitions[0].clone();
        uppercase_snapshot.id = "ASSEMBLY-x/DEFINITION/switch".into();
        uppercase_snapshot.kicad_source = None;
        uppercase_snapshot.generator = None;
        definitions.push(uppercase_snapshot);
        let mut nested_snapshot = definitions[0].clone();
        nested_snapshot.id = "ASSEMBLY-parent/child/DEFINITION/switch".into();
        nested_snapshot.kicad_source = None;
        nested_snapshot.generator = None;
        definitions.push(nested_snapshot);
        let mut later_marker_snapshot = definitions[0].clone();
        later_marker_snapshot.id = "assembly-/definition/x/definition/switch".into();
        later_marker_snapshot.kicad_source = None;
        later_marker_snapshot.generator = None;
        definitions.push(later_marker_snapshot);
        let mut line_terminator_snapshot = definitions[0].clone();
        line_terminator_snapshot.id = "assembly-parent\nchild/definition/switch".into();
        line_terminator_snapshot.kicad_source = None;
        line_terminator_snapshot.generator = None;
        definitions.push(line_terminator_snapshot);
        let mut uppercase_uuid_snapshot = definitions[0].clone();
        uppercase_uuid_snapshot.id =
            "A1B2C3D4-E5F6-A1B2-C3D4-E5F6A1B2C3D4/DEFINITION/switch".into();
        uppercase_uuid_snapshot.kicad_source = None;
        uppercase_uuid_snapshot.generator = None;
        definitions.push(uppercase_uuid_snapshot);
        let mut retired = definitions[0].clone();
        retired.id = "legacy-nice-nano".into();
        retired.generator = Some(boardstudio_model::model::PartGenerator {
            source: "infused-kim/nice_nano_pretty".into(),
            version: "legacy".into(),
            parameters: Default::default(),
        });
        definitions.push(retired);

        let entries = definitions
            .into_iter()
            .map(|definition| CatalogEntry {
                definition: Rc::new(definition),
                source: CatalogueSource::Project,
            })
            .collect::<Vec<_>>();
        let choices = group_choices(&entries);
        let visible = choices
            .iter()
            .flat_map(|group| &group.entries)
            .map(|entry| entry.definition.id.as_str())
            .collect::<Vec<_>>();
        assert!(visible.contains(&"assembly-parent\nchild/definition/switch"));
        assert!(!visible.iter().any(|id| {
            matches!(
                *id,
                "assembly-preset-mx-rgb-south-matrix-0/definition/switch"
                    | "ASSEMBLY-x/DEFINITION/switch"
                    | "ASSEMBLY-parent/child/DEFINITION/switch"
                    | "assembly-/definition/x/definition/switch"
                    | "A1B2C3D4-E5F6-A1B2-C3D4-E5F6A1B2C3D4/DEFINITION/switch"
            )
        }));
        assert!(
            choices
                .iter()
                .flat_map(|group| &group.entries)
                .all(|entry| {
                    entry
                        .definition
                        .generator
                        .as_ref()
                        .is_none_or(|generator| generator.source != "infused-kim/nice_nano_pretty")
                })
        );
    }

    #[test]
    fn bundled_catalogue_partitions_into_distinct_categories_without_hardware_bucket() {
        let mut entries = load_bundled_generators(false)
            .unwrap()
            .iter()
            .cloned()
            .map(|definition| CatalogEntry {
                definition: Rc::new(definition),
                source: CatalogueSource::Generator,
            })
            .collect::<Vec<_>>();
        entries.extend(
            imported_definitions()
                .into_iter()
                .map(|definition| CatalogEntry {
                    definition: Rc::new(definition),
                    source: CatalogueSource::Imported,
                }),
        );
        let groups = group_choices(&entries);
        let labels = groups.iter().map(|group| group.label).collect::<Vec<_>>();
        assert_eq!(
            labels,
            vec![
                "Switches",
                "Controllers",
                "Stabilizers",
                "Displays",
                "Connectors",
                "Input",
                "LED",
                "Mounting",
                "Utility",
            ]
        );
        let category_of = |id: &str| {
            entries
                .iter()
                .find(|entry| entry.definition.id == id)
                .map(|entry| catalog_category(&entry.definition))
                .unwrap_or_else(|| panic!("missing bundled entry {id}"))
        };
        assert_eq!(
            category_of("generator:ceoloide/switch_mx"),
            CatalogCategory::Switches
        );
        assert_eq!(
            category_of("generator:ceoloide/mcu_nice_nano"),
            CatalogCategory::Controllers
        );
        assert_eq!(
            category_of("kicad:marbastlib/STAB_MX_2u"),
            CatalogCategory::Stabilizers
        );
        assert_eq!(
            category_of("generator:ceoloide/display_nice_view"),
            CatalogCategory::Displays
        );
        assert_eq!(
            category_of("generator:ceoloide/trrs_pj320a"),
            CatalogCategory::Connectors
        );
        assert_eq!(
            category_of("generator:ceoloide/rotary_encoder_ec11_ec12"),
            CatalogCategory::Input
        );
        assert_eq!(
            category_of("generator:infused-kim/trackpoint_mount"),
            CatalogCategory::Input
        );
        assert_eq!(
            category_of("generator:ceoloide/led_sk6812mini-e"),
            CatalogCategory::Led
        );
        assert_eq!(
            category_of("generator:ceoloide/mounting_hole_npth"),
            CatalogCategory::Mounting
        );
        assert_eq!(
            category_of("generator:boardstudio/gasket_tab"),
            CatalogCategory::Mounting
        );
        assert_eq!(
            category_of("generator:ceoloide/utility_filled_zone"),
            CatalogCategory::Utility
        );
        assert_eq!(
            category_of("generator:ceoloide/diode_tht_sod123"),
            CatalogCategory::Utility
        );
    }
}
