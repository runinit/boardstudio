use super::header_actions::dismiss_browser;
use super::*;
use boardstudio_model::model::{Part, PartDefinition, PartKind};
use boardstudio_web_ui_model::AppStore;
use boardstudio_web_ui_shared::dom;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ListStatus {
    Loading,
    Ready,
    Failed,
}

#[derive(Clone, PartialEq)]
pub(super) struct PreviewKey {
    pub(super) id: String,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) angle: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct Preview {
    pub(super) keys: Vec<PreviewKey>,
    pub(super) left: f64,
    pub(super) top: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

#[derive(Clone)]
pub(super) struct KeyboardCardSource(pub(super) Arc<ProjectDoc>);

impl PartialEq for KeyboardCardSource {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct SavedProjectsState {
    pub(super) saved: Signal<Vec<Arc<ProjectDoc>>>,
    pub(super) unreadable: Signal<Vec<UnreadableProject>>,
    pub(super) status: Signal<ListStatus>,
    pub(super) retry: Signal<u64>,
    pub(super) generation: Rc<Cell<u64>>,
    pub(super) mounted: Rc<Cell<bool>>,
}

impl SavedProjectsState {
    pub(super) fn reload(&self) {
        let mut retry = self.retry;
        if let Some(next_gen) = self.generation.get().checked_add(1) {
            self.generation.set(next_gen);
            retry += 1;
        }
    }
}

pub(super) fn use_mounted() -> Rc<Cell<bool>> {
    let mounted = use_hook(|| Rc::new(Cell::new(true)));
    use_drop({
        let m = mounted.clone();
        move || m.set(false)
    });
    mounted
}

pub(super) fn project_display_name(doc: &ProjectDoc) -> String {
    if doc.name.trim().is_empty() {
        "Untitled keyboard".into()
    } else {
        doc.name.clone()
    }
}

pub(super) fn matches_project_search(doc: &ProjectDoc, query: &str) -> bool {
    let q = query.trim();
    q.is_empty()
        || project_display_name(doc)
            .to_lowercase()
            .contains(&q.to_lowercase())
}

pub(super) fn focus_element_by_selector(selector: &'static str) {
    spawn(async move {
        boardstudio_web_runtime::platform::sleep(0).await;
        if let Some(el) = dom::query(selector) {
            dom::focus(&el);
        }
    });
}

fn switch_part_definition<'a>(doc: &'a ProjectDoc, part: &Part) -> Option<&'a PartDefinition> {
    doc.definitions
        .iter()
        .find(|d| d.id == part.definition_id && d.kind == PartKind::Switch)
}

pub(super) fn count_switch_keys(doc: &ProjectDoc) -> usize {
    doc.parts
        .iter()
        .filter(|part| switch_part_definition(doc, part).is_some())
        .count()
}

pub(super) fn preview(doc: &ProjectDoc) -> Option<Preview> {
    let mut keys = Vec::new();
    for part in &doc.parts {
        let Some(def) = switch_part_definition(doc, part) else {
            continue;
        };
        let (w, h) = part
            .keycap
            .or(def.keycap)
            .map_or((18.0, 18.0), |s| (s.x, s.y));
        let (x, y, angle) = (part.pose.at.x, -part.pose.at.y, -part.pose.rotation);
        if ![x, y, angle, w, h].into_iter().all(f64::is_finite) || w <= 0.0 || h <= 0.0 {
            return None;
        }
        keys.push(PreviewKey {
            id: part.id.clone(),
            x,
            y,
            angle,
            width: w,
            height: h,
        });
    }
    if keys.is_empty() {
        return Some(Preview::default());
    }
    let (mut l, mut t) = (f64::INFINITY, f64::INFINITY);
    let (mut r, mut b) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for k in &keys {
        let a = k.angle.to_radians();
        let dx = (a.cos().abs() * k.width + a.sin().abs() * k.height) / 2.0;
        let dy = (a.sin().abs() * k.width + a.cos().abs() * k.height) / 2.0;
        (l, t, r, b) = (
            l.min(k.x - dx),
            t.min(k.y - dy),
            r.max(k.x + dx),
            b.max(k.y + dy),
        );
    }
    let (left, top, width, height) = (l - 8.0, t - 8.0, r - l + 16.0, b - t + 16.0);
    ([left, top, width, height].into_iter().all(f64::is_finite) && width > 0.0 && height > 0.0)
        .then_some(Preview {
            keys,
            left,
            top,
            width,
            height,
        })
}

pub(super) fn sort_saved(docs: &mut [ProjectDoc]) {
    docs.sort_unstable_by(|l, r| {
        project_display_name(l)
            .to_lowercase()
            .cmp(&project_display_name(r).to_lowercase())
            .then_with(|| l.id.cmp(&r.id))
    });
}

pub(super) fn ordered_projects(
    current: Option<&Arc<ProjectDoc>>,
    saved: &[Arc<ProjectDoc>],
) -> Vec<(KeyboardCardSource, bool)> {
    let mut items = Vec::with_capacity(saved.len() + usize::from(current.is_some()));
    if let Some(cur) = current {
        items.push((KeyboardCardSource(Arc::clone(cur)), true));
    }
    items.extend(
        saved
            .iter()
            .filter(|d| current.is_none_or(|cur| d.id != cur.id))
            .map(|d| (KeyboardCardSource(Arc::clone(d)), false)),
    );
    items
}

pub(super) fn open_saved_project(
    runtime: &Rc<Runtime>,
    is_current: bool,
    doc_id: &str,
    browser: Option<ProjectBrowserState>,
) {
    if !is_current {
        runtime.open_saved(doc_id.to_owned());
    }
    dismiss_browser(browser);
}

pub(super) fn open_rename_bar(mut rename_open: Signal<bool>) {
    rename_open.set(true);
    focus_element_by_selector("[aria-label='Project name']");
}

pub(super) fn use_project_tool_effect(
    store: AppStore,
    rename_open: Signal<bool>,
    mut demo_open: Signal<bool>,
) {
    let tool_request = try_use_context::<ProjectToolRequest>();
    use_effect(move || {
        if let Some(mut req) = tool_request
            && let Some(tool) = req.0()
        {
            req.0.set(None);
            match tool {
                ProjectTool::Rename(id) => {
                    let cur = store.document.peek().as_ref().map(|d| d.0.clone());
                    if let Some(cur) = cur
                        && cur.id == id
                        && store.runtime().with_model(|m| {
                            m.accepted.as_ref().is_some_and(|s| s.document.id == id)
                        })
                    {
                        open_rename_bar(rename_open);
                    }
                }
                ProjectTool::Demo => demo_open.set(true),
            }
        }
    });
}

pub(super) async fn load_sorted_projects(
    rt: &Runtime,
) -> Result<(Vec<Arc<ProjectDoc>>, Vec<UnreadableProject>), ()> {
    let mut listing = rt.store.list_projects().await.map_err(|_| ())?;
    sort_saved(&mut listing.documents);
    Ok((
        listing.documents.into_iter().map(Arc::new).collect(),
        listing.unreadable,
    ))
}

pub(super) fn use_saved_projects(
    store: AppStore,
    current_id: Option<String>,
    mut demo_open: Signal<bool>,
) -> SavedProjectsState {
    let shared_saved = try_use_context::<LibrarySavedProjects>();
    let saved_local = use_signal(Vec::<Arc<ProjectDoc>>::new);
    let mut saved = shared_saved.map(|s| s.0).unwrap_or(saved_local);
    let mut unreadable = use_signal(Vec::<UnreadableProject>::new);
    let mut status = use_signal(|| ListStatus::Loading);
    let retry = use_signal(|| 0_u64);
    let retry_value = retry();
    let generation = use_hook(|| Rc::new(Cell::new(0_u64)));
    let mounted = use_mounted();
    let auto_opened_demos = use_hook(|| Rc::new(Cell::new(false)));

    let (list_gen, list_m) = (generation.clone(), mounted.clone());
    use_effect(use_reactive!(|current_id, retry_value| {
        let _ = (&current_id, retry_value);
        let Some(g) = list_gen.get().checked_add(1) else {
            status.set(ListStatus::Failed);
            return;
        };
        list_gen.set(g);
        status.set(ListStatus::Loading);
        let (m, gens, req_id, auto_demos) = (
            list_m.clone(),
            list_gen.clone(),
            current_id.clone(),
            auto_opened_demos.clone(),
        );
        spawn(async move {
            let rt = store.runtime();
            let res = load_sorted_projects(&rt).await;
            let latest = rt.with_model(|m| m.accepted.as_ref().map(|s| s.document.id.clone()));
            if !m.get() || gens.get() != g || latest != req_id {
                return;
            }
            match res {
                Ok((docs, unr)) => {
                    unreadable.set(unr);
                    let empty = docs.is_empty() && req_id.is_none();
                    saved.set(docs);
                    if empty && !auto_demos.replace(true) {
                        demo_open.set(true);
                    }
                    status.set(ListStatus::Ready);
                }
                Err(()) => status.set(ListStatus::Failed),
            }
        });
    }));

    SavedProjectsState {
        saved,
        unreadable,
        status,
        retry,
        generation,
        mounted,
    }
}
