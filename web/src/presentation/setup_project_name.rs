use super::*;

pub(crate) struct SetupProjectNameEdit {
    pub(crate) draft: Signal<Option<(String, String)>>,
    pub(crate) failure: Signal<Option<String>>,
    pub(crate) on_change: Callback<String>,
    pub(crate) on_commit: Callback<()>,
}

pub(crate) fn use_setup_project_name(runtime: Rc<Runtime>) -> SetupProjectNameEdit {
    let store = boardstudio_web_ui_model::use_app_store();
    let meta = *store.snapshot_meta.read();
    let doc = store.document.read().clone();
    let owner = meta
        .zip(doc.as_ref())
        .map(|(m, d)| (m.session_epoch, d.id.clone()));
    let accepted_name = doc.as_ref().map(|d| (d.id.clone(), d.name.clone()));
    let mut draft = use_signal(|| accepted_name.clone());
    let mut dirty = use_signal(|| false);
    let mut failure = use_signal(|| None::<String>);
    let mut prev_owner = use_signal(|| owner.clone());
    use_effect(use_reactive(
        (&owner, &accepted_name),
        move |(owner, name)| {
            let changed = *prev_owner.peek() != owner;
            prev_owner.set(owner);
            if changed || !*dirty.peek() {
                draft.set(name);
                dirty.set(false);
            }
            if changed {
                failure.set(None);
            }
        },
    ));
    let on_change = use_callback(move |name: String| {
        if let Some((_, id)) = prev_owner.peek().as_ref() {
            let id = id.clone();
            failure.set(None);
            dirty.set(true);
            draft.set(Some((id, name)));
        }
    });
    let on_commit = use_callback(move |_| {
        if !dirty() {
            return;
        }
        dirty.set(false);
        let Some((epoch, id)) = prev_owner.peek().as_ref().cloned() else {
            return;
        };
        let Some((cur_epoch, cur_id, cur_name)) = runtime.with_model(|m| {
            m.accepted
                .as_ref()
                .map(|a| (a.session_epoch, a.document.id.clone(), a.document.name.clone()))
        }) else {
            return;
        };
        if cur_epoch != epoch || cur_id != id {
            return;
        }
        let proposed = draft()
            .filter(|(pid, _)| pid == &id)
            .map(|(_, n)| n.trim().to_owned())
            .unwrap_or_default();
        if proposed.is_empty() {
            draft.set(Some((id, cur_name)));
            return;
        }
        let res = runtime.commit(
            "setup-project-name",
            boardstudio_application::EditResolver::rename_project("setup-project-name", proposed),
        );
        if let Some((acc_id, acc_name)) = runtime.with_model(|m| {
            m.accepted
                .as_ref()
                .map(|a| (a.document.id.clone(), a.document.name.clone()))
        }) {
            draft.set(Some((acc_id, acc_name)));
        }
        failure.set(res.err());
    });
    SetupProjectNameEdit {
        draft,
        failure,
        on_change,
        on_commit,
    }
}
