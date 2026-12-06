//! Saved assembly rows: open an assembly for editing or duplicate it into a new draft.
use super::*;

pub(super) fn saved_assembly_list(
    saved_assemblies: Vec<AssemblyDefinition>,
    state: EditorState,
    snapshot: &AcceptedSnapshot,
    scope: &Option<Scope>,
) -> Element {
    rsx! {
        div { class: "grid gap-px", role: "list", "aria-label": "Saved assemblies",
            ItemGroup {
                for assembly in saved_assemblies {
                    { let (open_snapshot, open_scope) = (snapshot.clone(), scope.clone());
                      let (duplicate_snapshot, duplicate_scope) = (snapshot.clone(), scope.clone());
                      let existing_assembly = assembly.clone(); let duplicate_assembly = assembly.clone();
                      rsx! {
                        Item { size: ItemSize::Xs, key: "{assembly.id}",
                            Button { variant: ButtonVariant::Ghost,
                                class: "flex-1 justify-start whitespace-normal text-left {TOUCH_CLS}",
                                onclick: move |_| state.open(Ok(AssemblyDraft::open(
                                    Some(existing_assembly.clone()),
                                    existing_assembly.clone(),
                                    &open_snapshot,
                                    open_scope.clone(),
                                ))), "{assembly.name}" }
                            Button { variant: ButtonVariant::Secondary,
                                class: TOUCH_CLS,
                                aria_label: "Duplicate {assembly.name}", onclick: move |_| state.open(duplicate_draft(&duplicate_assembly, &duplicate_snapshot, &duplicate_scope)), "Duplicate" }
                        }
                      }
                    }
                }
            }
        }
    }
}
