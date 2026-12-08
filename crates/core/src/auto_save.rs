//! Saving files by themselves, as IntelliJ does: a changed file is saved once typing pauses, and
//! every changed file when Gleipnir loses focus. Optionally only a file free of errors: none in
//! its syntax, and none its language server reports.

use crate::buffer::{BufferModel, DiskStatus, Severity};
use crate::settings::settings;
use gpui::App;
use std::time::Duration;

/// How long typing must pause before a changed file saves.
pub const AUTO_SAVE_DELAY: Duration = Duration::from_millis(1000);

/// How much longer to wait for a language server to report on the latest text, when it hasn't
/// yet, before judging the file by its syntax alone. Some servers, like ols, report only on save.
pub const DIAGNOSTICS_GRACE: Duration = Duration::from_millis(2000);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Save,
    /// Nothing to save, or not now: a later change asks again.
    Skip,
    /// The language server hasn't reported on this text yet: ask again after the grace.
    WaitForDiagnostics,
}

/// Whether a buffer should be saved by auto-save now. `waited` says whether the grace for fresh
/// diagnostics has already passed.
pub fn verdict(buffer: &BufferModel, waited: bool, cx: &App) -> Verdict {
    let editor = &settings(cx).editor;
    let saveable = editor.auto_save
        && buffer.path().is_some()
        && buffer.buffer().is_dirty()
        && !matches!(
            buffer.disk_status(),
            DiskStatus::Conflict | DiskStatus::Deleted
        );
    if !saveable {
        return Verdict::Skip;
    }
    if !editor.auto_save_only_without_errors {
        return Verdict::Save;
    }
    if has_syntax_errors(buffer) {
        return Verdict::Skip;
    }
    if buffer.diagnostics_are_current() || waited {
        let errors = buffer.diagnostics_are_current()
            && buffer
                .diagnostics()
                .iter()
                .any(|d| d.severity == Severity::Error);
        if errors { Verdict::Skip } else { Verdict::Save }
    } else {
        Verdict::WaitForDiagnostics
    }
}

/// Whether the file doesn't parse. A parse still running counts, until it says otherwise.
fn has_syntax_errors(buffer: &BufferModel) -> bool {
    if buffer.is_parse_pending() {
        return true;
    }
    buffer
        .syntax()
        .and_then(|syntax| syntax.tree())
        .is_some_and(|tree| tree.root_node().has_error())
}
