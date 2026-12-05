//! File › New Project…: IntelliJ's New Project dialog. The kinds of project are on the left; on the
//! right, the name and location, the kind's options, its SDK, which can be downloaded from here,
//! and whether to make a Git repository. What's created opens in a window of its own.
//!
//! The project kinds and writing them out are in `gleipnir_packages::templates`, and downloading
//! SDKs in `gleipnir_packages::sdk_install`, so this crate is only the dialog.

use gleipnir_workspace::{EmptyHint, Workspace};
use gpui::{App, Context, Entity, KeyBinding, Window, actions};
use std::path::Path;

mod wizard;
pub use wizard::{
    Cancel, Create, FocusNext, FocusPrevious, NewProjectView, Opened, ProjectOpener, ReleaseLister,
    SdkInstaller, open_created,
};

actions!(new_project, [NewProject]);

pub fn bind_keys(cx: &mut App) {
    let context = Some("NewProject");
    cx.bind_keys([
        KeyBinding::new("enter", Create, context),
        KeyBinding::new("escape", Cancel, context),
        KeyBinding::new("tab", FocusNext, context),
        KeyBinding::new("shift-tab", FocusPrevious, context),
    ]);
}

pub fn add_to_workspace(workspace: &mut Workspace, _: &mut Window, _: &mut Context<Workspace>) {
    workspace.register_action(|workspace, _: &NewProject, window, cx| {
        open(workspace, window, cx);
    });
    // A window with no project is where a new one is most likely to start.
    if workspace.root().is_none() {
        workspace.add_empty_hint("New project", EmptyHint::Text("File menu"));
    }
}

/// Opens the dialog, or closes it if it's open. New projects go beside the current one by default.
pub fn open(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<Entity<NewProjectView>> {
    let toolchains = workspace.toolchains().clone();
    let location = wizard::default_location(workspace.root().and_then(Path::parent));
    workspace.toggle_modal(window, cx, move |window, cx| {
        NewProjectView::new(toolchains, location, window, cx)
    })
}

#[cfg(test)]
mod tests;
