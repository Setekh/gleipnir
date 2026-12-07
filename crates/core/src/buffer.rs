use anyhow::{Context as _, Result};
use gleipnir_packages::registry;
use gleipnir_syntax::{Language, Syntax};
use gleipnir_text::ops::{EditConfig, EditContext};
use gleipnir_text::{AppliedEdit, Bias, Buffer, SelectionSet, Snapshot};
use gpui::{AppContext as _, Context, Entity, EntityId, EventEmitter, Task};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

/// How the document relates to its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskStatus {
    /// Nothing unusual. The buffer may still have unsaved edits.
    InSync,
    /// The file changed on disk while the buffer had unsaved edits, so neither was overwritten.
    Conflict,
    /// The file no longer exists.
    Deleted,
}

#[derive(Clone, Debug)]
pub enum BufferEvent {
    /// The text changed. `origin` is the view that made the change, which has already updated its
    /// own selections; `None` means it came from outside, like a reload.
    Edited {
        edits: Arc<Vec<AppliedEdit>>,
        origin: Option<EntityId>,
        /// The buffer's version once these edits are applied.
        version: u64,
    },
    /// The text matches the file again: saved, or reloaded after another program changed it.
    Saved,
    DiskStatusChanged,
}

/// How many cross-file changes can be undone together; older ones undo file by file.
const LINKED_GROUPS: usize = 20;

struct LinkedMember {
    buffer: gpui::WeakEntity<BufferModel>,
    undo_id: u64,
    save: bool,
    /// Keeps a file that wasn't open in memory, so its part can be undone.
    _keep: Option<Entity<BufferModel>>,
}

struct LinkedGroup {
    members: Vec<LinkedMember>,
}

/// Changes across files that undo as one.
#[derive(Default)]
struct LinkedUndo {
    groups: Vec<LinkedGroup>,
}

impl gpui::Global for LinkedUndo {}

impl LinkedUndo {
    fn take(&mut self, buffer: EntityId, undo_id: u64) -> Option<LinkedGroup> {
        let index = self.groups.iter().position(|g| {
            g.members
                .iter()
                .any(|m| m.buffer.entity_id() == buffer && m.undo_id == undo_id)
        })?;
        Some(self.groups.remove(index))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

/// A problem a language server reported, positioned in this buffer. Ranges follow edits made
/// after it was reported, until the server sends fresh ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: std::ops::Range<usize>,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
}

/// One open document, shared by every view showing it.
pub struct BufferModel {
    buffer: Buffer,
    syntax: Option<Syntax>,
    edit_config: EditConfig,
    path: Option<PathBuf>,
    /// The file's modification time when we last read or wrote it.
    mtime: Option<SystemTime>,
    disk_status: DiskStatus,
    parsing: bool,
    checking_disk: bool,
    /// Hashes of the text of our latest saves. A watcher reports a save like any other change,
    /// sometimes before the save has finished or after more typing, and finding our own text on
    /// disk then isn't a change from somewhere else.
    written: std::collections::VecDeque<u64>,
    diagnostics: Vec<Diagnostic>,
    /// The buffer version the diagnostics were reported for.
    diagnostics_version: Option<u64>,
    /// How the text differs from the last commit.
    git: changes::GitMarks,
}

mod changes;

impl EventEmitter<BufferEvent> for BufferModel {}

impl BufferModel {
    pub fn new(text: &str, path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        Self::with_mtime(text, path, None, cx)
    }

    pub(crate) fn with_mtime(
        text: &str,
        path: Option<PathBuf>,
        mtime: Option<SystemTime>,
        cx: &mut Context<Self>,
    ) -> Self {
        let entry = path
            .as_deref()
            .and_then(|p| registry().language_for_path(p));
        let mut this = Self {
            buffer: Buffer::new(text),
            syntax: entry.map(|e| Syntax::new(e.grammar)),
            edit_config: entry
                .map(|e| styled(e.name.as_str(), path.as_deref(), e.edit_config.clone(), cx))
                .unwrap_or_default(),
            path,
            mtime,
            disk_status: DiskStatus::InSync,
            parsing: false,
            checking_disk: false,
            written: Default::default(),
            diagnostics: Vec::new(),
            diagnostics_version: None,
            git: Default::default(),
        };
        this.schedule_parse(cx);
        this.refresh_committed_text(cx);
        this
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn syntax(&self) -> Option<&Syntax> {
        self.syntax.as_ref()
    }

    pub fn language(&self) -> Option<Language> {
        self.syntax.as_ref().map(Syntax::language)
    }

    pub fn edit_config(&self) -> &EditConfig {
        &self.edit_config
    }

    /// Takes up the settings' indentation for the file's language, after they've changed.
    pub fn apply_code_style(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self
            .path
            .as_deref()
            .and_then(|p| registry().language_for_path(p))
        else {
            return;
        };
        let config = styled(
            entry.name.as_str(),
            self.path.as_deref(),
            entry.edit_config.clone(),
            cx,
        );
        if config.tab_size != self.edit_config.tab_size
            || config.hard_tabs != self.edit_config.hard_tabs
        {
            self.edit_config = config;
            cx.notify();
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn disk_status(&self) -> DiskStatus {
        self.disk_status
    }

    pub fn snapshot(&self) -> Snapshot {
        self.buffer.snapshot()
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Replaces the diagnostics, sorted by position, most severe first where they start together.
    pub fn set_diagnostics(&mut self, mut diagnostics: Vec<Diagnostic>, cx: &mut Context<Self>) {
        diagnostics.sort_by_key(|d| (d.range.start, d.severity, d.range.end));
        self.diagnostics = diagnostics;
        self.diagnostics_version = Some(self.buffer.version());
        cx.notify();
    }

    /// Whether the diagnostics were reported for the text as it is, rather than before the latest
    /// edits, which they only follow.
    pub fn diagnostics_are_current(&self) -> bool {
        self.diagnostics_version == Some(self.buffer.version())
    }

    /// Applies edits that don't come from a view, like a rename in another file, as one undo step.
    pub fn apply_external_edits(
        &mut self,
        edits: Vec<gleipnir_text::TextEdit>,
        cx: &mut Context<Self>,
    ) {
        let mut selections = gleipnir_text::SelectionSet::cursor(0);
        let applied = {
            let mut edit_cx = EditContext {
                buffer: &mut self.buffer,
                selections: &mut selections,
                config: &self.edit_config,
                now: Instant::now(),
            };
            edit_cx.apply_edits(edits, None, gleipnir_text::UndoGrouping::Distinct)
        };
        // Typing afterwards is its own step, not part of this change.
        self.buffer.break_undo_group();
        self.did_edit(applied, None, cx);
    }

    pub fn break_undo_group(&mut self) {
        self.buffer.break_undo_group();
    }

    /// Runs an editing command for the view `origin`, which owns `selections`.
    pub fn edit<R>(
        &mut self,
        selections: &mut SelectionSet,
        origin: EntityId,
        cx: &mut Context<Self>,
        command: impl FnOnce(&mut EditContext) -> (R, Vec<AppliedEdit>),
    ) -> R {
        let mut edit_cx = EditContext {
            buffer: &mut self.buffer,
            selections,
            config: &self.edit_config,
            now: Instant::now(),
        };
        let (result, applied) = command(&mut edit_cx);
        self.did_edit(applied, Some(origin), cx);
        result
    }

    /// Reverts the last change, returning the selections to restore in the view that asked.
    pub fn undo(&mut self, origin: EntityId, cx: &mut Context<Self>) -> Option<SelectionSet> {
        // A step that's part of a change across files, like a rename, takes the rest with it.
        let me = cx.entity_id();
        let top = self.buffer.undo_top_id();
        let linked = top.and_then(|top| {
            cx.has_global::<LinkedUndo>()
                .then(|| cx.global_mut::<LinkedUndo>().take(me, top))
                .flatten()
        });
        if let Some(group) = linked {
            for member in group.members {
                let Some(buffer) = member.buffer.upgrade() else {
                    continue;
                };
                if buffer.entity_id() == me
                    || buffer.read(cx).buffer.undo_top_id() != Some(member.undo_id)
                {
                    continue;
                }
                buffer.update(cx, |buffer, cx| {
                    if let Some((applied, _)) = buffer.buffer.undo() {
                        buffer.did_edit(applied, None, cx);
                    }
                    if member.save {
                        buffer.save(cx).detach();
                    }
                });
            }
        }
        let (applied, selections) = self.buffer.undo()?;
        self.did_edit(applied, Some(origin), cx);
        Some(selections)
    }

    /// The step each buffer last took, as one change that undoes together from any of them.
    /// Buffers marked to save are files nobody had open: they're kept in memory for this, and
    /// saved again when undone.
    pub fn link_last_edits(buffers: Vec<(Entity<BufferModel>, bool)>, cx: &mut gpui::App) {
        let members: Vec<LinkedMember> = buffers
            .into_iter()
            .filter_map(|(buffer, save)| {
                let undo_id = buffer.read(cx).buffer.undo_top_id()?;
                Some(LinkedMember {
                    buffer: buffer.downgrade(),
                    undo_id,
                    save,
                    _keep: save.then_some(buffer),
                })
            })
            .collect();
        if members.len() < 2 {
            return;
        }
        let linked = cx.default_global::<LinkedUndo>();
        linked.groups.push(LinkedGroup { members });
        if linked.groups.len() > LINKED_GROUPS {
            linked.groups.remove(0);
        }
    }

    pub fn redo(&mut self, origin: EntityId, cx: &mut Context<Self>) -> Option<SelectionSet> {
        let (applied, selections) = self.buffer.redo()?;
        self.did_edit(applied, Some(origin), cx);
        Some(selections)
    }

    fn did_edit(
        &mut self,
        applied: Vec<AppliedEdit>,
        origin: Option<EntityId>,
        cx: &mut Context<Self>,
    ) {
        if applied.is_empty() {
            return;
        }
        if let Some(syntax) = &mut self.syntax {
            syntax.edit(&applied, self.buffer.version());
        }
        for diagnostic in &mut self.diagnostics {
            for edit in &applied {
                let range = &mut diagnostic.range;
                // Text typed at either edge isn't part of the problem: the start moves along with
                // the text after it, and the end stays with the text before it.
                range.start = gleipnir_text::transform_offset(range.start, edit, Bias::Right);
                range.end =
                    gleipnir_text::transform_offset(range.end, edit, Bias::Left).max(range.start);
            }
        }
        self.schedule_parse(cx);
        self.edited_for_git(cx);
        cx.emit(BufferEvent::Edited {
            edits: Arc::new(applied),
            origin,
            version: self.buffer.version(),
        });
        cx.notify();
    }

    /// Parses on a background thread, at most one job at a time. A new parse starts when one
    /// finishes if edits arrived meanwhile, so a burst of typing collapses into few parses.
    fn schedule_parse(&mut self, cx: &mut Context<Self>) {
        if self.parsing {
            return;
        }
        let version = self.buffer.version();
        let Some(syntax) = self.syntax.as_ref().filter(|s| s.needs_parse(version)) else {
            return;
        };
        self.parsing = true;
        let job = syntax.start_parse(self.buffer.snapshot());
        let parse = cx.background_spawn(async move { job.run() });
        cx.spawn(async move |this, cx| {
            let parsed = parse.await;
            this.update(cx, |this, cx| {
                this.parsing = false;
                if let (Some(syntax), Some(parsed)) = (&mut this.syntax, parsed) {
                    syntax.install(parsed);
                    this.schedule_parse(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether a background parse is running or still needed. Lets tests wait for highlighting.
    pub fn is_parse_pending(&self) -> bool {
        self.parsing
            || self
                .syntax
                .as_ref()
                .is_some_and(|s| s.needs_parse(self.buffer.version()))
    }

    /// Writes the document to its file. On failure the buffer stays dirty and nothing is lost.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<()>> {
        let Some(path) = self.path.clone() else {
            return Task::ready(Err(anyhow::anyhow!("this buffer has no file path")));
        };
        let token = self.buffer.begin_save();
        let text = token.text.clone();
        self.written.push_back(text_hash(&text));
        if self.written.len() > 4 {
            self.written.pop_front();
        }
        let write = cx.background_spawn(async move { write_atomically(&path, &text) });
        cx.spawn(async move |this, cx| {
            let mtime = write.await?;
            this.update(cx, |this, cx| {
                this.buffer.finish_save(&token);
                this.mtime = Some(mtime);
                this.set_disk_status(DiskStatus::InSync, cx);
                cx.emit(BufferEvent::Saved);
                this.refresh_committed_text(cx);
                cx.notify();
            })
        })
    }

    /// Writes to a new path, which becomes this buffer's file. The language can change with it.
    pub fn save_as(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Task<Result<()>> {
        self.set_path(path, cx);
        self.save(cx)
    }

    /// Points the buffer at a file's new location after a rename or move, keeping its contents and
    /// any unsaved edits.
    pub fn file_moved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.set_path(path, cx);
        cx.emit(BufferEvent::DiskStatusChanged);
        cx.notify();
    }

    fn set_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let entry = registry().language_for_path(&path);
        if entry.map(|e| e.grammar) != self.language() {
            self.syntax = entry.map(|e| Syntax::new(e.grammar));
            self.edit_config = entry.map(|e| e.edit_config.clone()).unwrap_or_default();
            self.schedule_parse(cx);
        }
        self.path = Some(path);
    }

    /// Compares the buffer with its file. A clean buffer picks up changes silently. A dirty one
    /// keeps its edits and is flagged instead, since either side could be the one to keep.
    pub fn check_disk(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        if self.checking_disk {
            return;
        }
        self.checking_disk = true;
        let known = self.mtime;
        let read = cx.background_spawn(async move { read_if_changed(&path, known) });
        cx.spawn(async move |this, cx| {
            let change = read.await;
            this.update(cx, |this, cx| {
                this.checking_disk = false;
                this.apply_disk_change(change, cx);
            })
            .ok();
        })
        .detach();
    }

    fn apply_disk_change(&mut self, change: DiskChange, cx: &mut Context<Self>) {
        match change {
            DiskChange::Unchanged | DiskChange::Unreadable => {}
            DiskChange::Deleted => self.set_disk_status(DiskStatus::Deleted, cx),
            DiskChange::Modified { text, mtime } => {
                // A save of ours, which records its own time when it finishes.
                if self.written.contains(&text_hash(&text)) {
                    return;
                }
                let identical = self.buffer.text_for_save() == text;
                self.mtime = Some(mtime);
                if identical {
                    self.set_disk_status(DiskStatus::InSync, cx);
                } else if self.buffer.is_dirty() {
                    self.set_disk_status(DiskStatus::Conflict, cx);
                } else {
                    self.reload(&text, cx);
                }
            }
        }
    }

    /// Replaces the document with what's on disk, discarding unsaved edits. Called directly when
    /// the user resolves a conflict in favour of the file.
    pub fn reload_from_disk(&mut self, cx: &mut Context<Self>) -> Task<Result<()>> {
        let Some(path) = self.path.clone() else {
            return Task::ready(Ok(()));
        };
        let read = cx.background_spawn(async move { read_text_file(&path) });
        cx.spawn(async move |this, cx| {
            let (text, mtime) = read.await?;
            this.update(cx, |this, cx| {
                this.mtime = Some(mtime);
                this.reload(&text, cx);
            })
        })
    }

    fn reload(&mut self, text: &str, cx: &mut Context<Self>) {
        let edits = self.buffer.reset(text);
        self.set_disk_status(DiskStatus::InSync, cx);
        if edits.is_empty() {
            return;
        }
        if let Some(syntax) = &mut self.syntax {
            syntax.reset(self.buffer.version());
        }
        self.schedule_parse(cx);
        self.edited_for_git(cx);
        cx.emit(BufferEvent::Edited {
            edits: Arc::new(edits),
            origin: None,
            version: self.buffer.version(),
        });
        // It matches the file again, as after a save: language servers that only re-read a file
        // when it's saved, like ols, would otherwise keep what it declared before.
        cx.emit(BufferEvent::Saved);
        cx.notify();
    }

    fn set_disk_status(&mut self, status: DiskStatus, cx: &mut Context<Self>) {
        if self.disk_status != status {
            self.disk_status = status;
            cx.emit(BufferEvent::DiskStatusChanged);
            cx.notify();
        }
    }
}

enum DiskChange {
    Unchanged,
    /// A transient failure, or not valid text any more. Leave the buffer alone rather than guess.
    Unreadable,
    Deleted,
    Modified {
        text: String,
        mtime: SystemTime,
    },
}

fn read_if_changed(path: &Path, known: Option<SystemTime>) -> DiskChange {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return DiskChange::Deleted,
        Err(_) => return DiskChange::Unreadable,
    };
    if metadata.modified().ok() == known {
        return DiskChange::Unchanged;
    }
    match read_text_file(path) {
        Ok((text, mtime)) => DiskChange::Modified { text, mtime },
        Err(_) => DiskChange::Unreadable,
    }
}

/// The largest file we'll open. A rope could hold more, but language servers and tree-sitter
/// wouldn't cope, and it's far more often an accidental open of a data file.
const MAX_FILE_SIZE: u64 = 256 * 1024 * 1024;

/// Reads a file as UTF-8. Anything else is an error: loading it lossily and saving would silently
/// corrupt the file.
pub(crate) fn read_text_file(path: &Path) -> Result<(String, SystemTime)> {
    let metadata = fs::metadata(path).with_context(|| format!("can't read {}", path.display()))?;
    if metadata.is_dir() {
        anyhow::bail!("{} is a directory", path.display());
    }
    if metadata.len() > MAX_FILE_SIZE {
        anyhow::bail!(
            "{} is too large to open ({} bytes)",
            path.display(),
            metadata.len()
        );
    }
    let mtime = metadata.modified()?;
    let bytes = fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("{} is not UTF-8 text", path.display()))?;
    Ok((text, mtime))
}

/// Writes via a temporary file and rename, so a crash or full disk can't leave a half-written file.
/// Writes through symlinks rather than replacing them, and keeps the file's permissions.
fn write_atomically(path: &Path, text: &str) -> Result<SystemTime> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let directory = target
        .parent()
        .context("the path has no parent directory")?;
    let name = target
        .file_name()
        .context("the path has no file name")?
        .to_string_lossy();
    let temporary = directory.join(format!(".{name}.gleipnir-{}.tmp", std::process::id()));

    let result = (|| -> Result<SystemTime> {
        let mut file = fs::File::create(&temporary)
            .with_context(|| format!("can't write to {}", directory.display()))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if let Ok(existing) = fs::metadata(&target) {
            fs::set_permissions(&temporary, existing.permissions())?;
        }
        fs::rename(&temporary, &target)?;
        Ok(fs::metadata(&target)?.modified()?)
    })();
    if result.is_err() {
        fs::remove_file(&temporary).ok();
    }
    result
}

fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// A language's editing settings with the indentation they end up with: the language's own, then
/// the person's settings, then what the project says in `.editorconfig` or Prettier's config,
/// which wins, as the project's formatting is what the file will be held to.
fn styled(
    language: &str,
    path: Option<&std::path::Path>,
    mut config: EditConfig,
    cx: &gpui::App,
) -> EditConfig {
    let own = gleipnir_packages::settings::CodeStyle {
        tab_size: config.tab_size,
        hard_tabs: config.hard_tabs,
    };
    let style = crate::settings(cx).code_style_for(language, own);
    config.tab_size = style.tab_size;
    config.hard_tabs = style.hard_tabs;
    if let Some(path) = path {
        let project = gleipnir_packages::project_style::project_indent(path);
        if let Some(size) = project.tab_size {
            config.tab_size = size;
        }
        if let Some(tabs) = project.hard_tabs {
            config.hard_tabs = tabs;
        }
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_file_is_indented_as_its_project_says_and_follows_changes(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        // Rust's own is 4 spaces; the project's EditorConfig says tabs of 8, and Prettier, for
        // TypeScript, 2 spaces.
        std::fs::write(
            dir.path().join(".editorconfig"),
            "root = true\n[*]\nindent_style = tab\nindent_size = 8\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join(".prettierrc"),
            "{\"tabWidth\": 2, \"useTabs\": false}",
        )
        .unwrap();
        let rust = cx.new(|cx| BufferModel::new("", Some(dir.path().join("src/a.rs")), cx));
        let ts = cx.new(|cx| BufferModel::new("", Some(dir.path().join("src/a.ts")), cx));
        let style = |buffer: &Entity<BufferModel>, cx: &mut TestAppContext| {
            buffer.read_with(cx, |b, _| {
                (b.edit_config().tab_size, b.edit_config().hard_tabs)
            })
        };
        assert_eq!(style(&rust, cx), (8, true));
        assert_eq!(style(&ts, cx), (2, false));
        std::fs::write(dir.path().join(".prettierrc"), "{\"tabWidth\": 4}").unwrap();
        ts.update(cx, |b, cx| b.apply_code_style(cx));
        // Prettier now says only the width; tabs come from EditorConfig, as Prettier takes them.
        assert_eq!(style(&ts, cx), (4, true));
    }

    #[gpui::test]
    async fn a_save_seen_on_disk_before_it_finishes_is_not_a_conflict(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "old").unwrap();
        let buffer = cx.new(|cx| BufferModel::new("old", Some(path.clone()), cx));
        buffer.update(cx, |b, cx| {
            let mut selections = gleipnir_text::SelectionSet::cursor(3);
            b.edit(&mut selections, EntityId::from(1u64), cx, |e| {
                (
                    (),
                    e.apply_edits(
                        vec![gleipnir_text::TextEdit::new(3..3, " new")],
                        None,
                        gleipnir_text::UndoGrouping::Distinct,
                    ),
                )
            });
        });
        // The save starts, and typing carries on; then the watcher's check sees the saved text.
        let save = buffer.update(cx, |b, cx| b.save(cx));
        buffer.update(cx, |b, cx| {
            let mut selections = gleipnir_text::SelectionSet::cursor(7);
            b.edit(&mut selections, EntityId::from(1u64), cx, |e| {
                (
                    (),
                    e.apply_edits(
                        vec![gleipnir_text::TextEdit::new(7..7, "!")],
                        None,
                        gleipnir_text::UndoGrouping::Distinct,
                    ),
                )
            });
        });
        buffer.update(cx, |b, cx| {
            b.apply_disk_change(
                DiskChange::Modified {
                    text: "old new".into(),
                    mtime: SystemTime::now(),
                },
                cx,
            )
        });
        assert_eq!(
            buffer.read_with(cx, |b, _| b.disk_status()),
            DiskStatus::InSync
        );
        save.await.unwrap();
        // The typing after the save is still unsaved, and nothing calls it a conflict.
        assert!(buffer.read_with(cx, |b, _| b.buffer().is_dirty()));
        assert_eq!(
            buffer.read_with(cx, |b, _| b.disk_status()),
            DiskStatus::InSync
        );
    }
}
