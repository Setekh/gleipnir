use super::*;
use gleipnir_test_support::{isolate_state, project, resolve, run_until};
use gleipnir_workspace::Workspace;
use gpui::{Modifiers, TestAppContext, VisualTestContext, size};
use std::fs;
use std::process::Command;
use std::sync::Mutex;

fn init(cx: &mut TestAppContext) {
    isolate_state();
    cx.update(|cx| {
        gleipnir_ui::init_theme(cx);
        gleipnir_ui::bind_text_input_keys(cx);
        gleipnir_ui::bind_context_menu_keys(cx);
        gleipnir_editor::bind_keys(cx);
        gleipnir_workspace::bind_keys(cx);
        bind_keys(cx);
    });
}

struct Setup<'a> {
    workspace: Entity<Workspace>,
    panel: Entity<ProjectPanel>,
    cx: &'a mut VisualTestContext,
    /// What went to the Trash, instead of the real one.
    trashed: Arc<Mutex<Vec<PathBuf>>>,
}

fn setup<'a>(root: &Path, cx: &'a mut TestAppContext) -> Setup<'a> {
    init(cx);
    // The project is watched by a real thread, whose news can arrive at any point in a test.
    cx.executor().allow_parking();
    let store = cx.new(|_| BufferStore::new());
    let root = root.to_path_buf();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(store, Some(root), window, cx);
        add_to_workspace(&mut workspace, window, cx);
        workspace
    });
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.update(|window, cx| workspace.update(cx, |w, cx| w.toggle_panel(PANEL_ID, window, cx)));
    let panel = cx.update(|_, cx| {
        let snapshot_panel = workspace.read(cx);
        find_panel(snapshot_panel, cx)
    });
    let trashed = Arc::new(Mutex::new(Vec::new()));
    let log = trashed.clone();
    cx.update(|_, cx| {
        panel.update(cx, |panel, _| {
            panel.set_trash(move |path| {
                fs::remove_file(path).or_else(|_| fs::remove_dir_all(path))?;
                log.lock().unwrap().push(path.to_path_buf());
                Ok(())
            })
        })
    });
    let mut setup = Setup {
        workspace,
        panel,
        cx,
        trashed,
    };
    setup.settle();
    setup
}

/// Finds the panel inside a workspace by focusing it, which avoids exposing the docks for tests.
fn find_panel(workspace: &Workspace, cx: &App) -> Entity<ProjectPanel> {
    workspace
        .panel::<ProjectPanel>(cx)
        .expect("the project panel is added")
}

impl Setup<'_> {
    fn settle(&mut self) {
        let panel = self.panel.clone();
        run_until(self.cx, |cx| {
            cx.update(|_, cx| !panel.read(cx).is_loading())
        });
    }

    fn rows(&mut self) -> Vec<String> {
        self.settle();
        self.cx.update(|_, cx| self.panel.read(cx).visible_names())
    }

    fn wait_for_rows(&mut self, check: impl Fn(&[String]) -> bool) {
        let panel = self.panel.clone();
        run_until(self.cx, |cx| {
            let rows = cx.update(|_, cx| panel.read(cx).visible_names());
            check(&rows)
        });
    }

    fn selected(&mut self) -> Option<PathBuf> {
        self.cx
            .update(|_, cx| self.panel.read(cx).selected().map(Path::to_path_buf))
    }

    fn focus_panel(&mut self) {
        let panel = self.panel.clone();
        self.cx.update(|window, cx| {
            let handle = panel.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        });
    }

    fn keys(&mut self, keys: &str) {
        let keys = keys.replace(
            "mod-",
            if cfg!(target_os = "macos") {
                "cmd-"
            } else {
                "ctrl-"
            },
        );
        self.cx.simulate_keystrokes(&keys);
        self.settle();
    }

    fn tabs(&mut self) -> Vec<String> {
        let workspace = self.workspace.clone();
        self.cx.update(|window, cx| {
            workspace
                .read(cx)
                .snapshot(window, cx)
                .panes
                .into_iter()
                .flat_map(|p| p.tabs)
                .collect()
        })
    }

    fn debug(&mut self) -> serde_json::Value {
        self.cx.update(|_, cx| self.panel.read(cx).debug_state(cx))
    }
}

#[gpui::test]
fn the_tree_starts_with_the_root_open_and_folders_closed(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("src/main.rs", ""), ("README.md", "")]);
    let mut s = setup(&root, cx);
    let name = root.file_name().unwrap().to_string_lossy().to_string();
    assert_eq!(
        s.rows(),
        [name, "  src".to_string(), "  README.md".to_string()]
    );
}

#[gpui::test]
fn arrow_keys_walk_the_tree_and_open_folders(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("src/main.rs", ""), ("z.txt", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down");
    assert_eq!(s.selected(), Some(root.clone()));
    s.keys("down");
    assert_eq!(s.selected(), Some(root.join("src")));
    s.keys("right");
    assert!(s.rows().contains(&"    main.rs".to_string()));
    s.keys("right");
    assert_eq!(s.selected(), Some(root.join("src/main.rs")));
    s.keys("left");
    assert_eq!(s.selected(), Some(root.join("src")));
    s.keys("left");
    assert!(!s.rows().contains(&"    main.rs".to_string()));
}

#[gpui::test]
fn enter_on_a_file_opens_it_and_focuses_the_editor(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", "fn a() {}")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down down enter");
    let workspace = s.workspace.clone();
    run_until(s.cx, |cx| {
        cx.update(|_, cx| workspace.read(cx).active_editor(cx).is_some())
    });
    assert_eq!(s.tabs(), ["a.rs"]);
    s.cx.simulate_input("x");
    let text =
        s.cx.update(|_, cx| workspace.read(cx).editor_state(cx).unwrap().text);
    assert_eq!(text, "xfn a() {}");
}

#[gpui::test]
fn double_clicking_a_file_opens_it(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", "")]);
    let mut s = setup(&root, cx);
    let row = s.cx.debug_bounds("row-a.rs").expect("the row is drawn");
    s.cx.simulate_click(row.center(), Modifiers::none());
    assert!(s.tabs().is_empty(), "a single click only selects");
    s.cx.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: row.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    s.cx.simulate_event(gpui::MouseUpEvent {
        button: MouseButton::Left,
        position: row.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    let workspace = s.workspace.clone();
    run_until(s.cx, |cx| {
        cx.update(|_, cx| workspace.read(cx).active_editor(cx).is_some())
    });
}

#[gpui::test]
fn opening_a_file_elsewhere_reveals_it_in_the_tree(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a/b/deep.rs", "")]);
    let mut s = setup(&root, cx);
    let workspace = s.workspace.clone();
    let path = root.join("a/b/deep.rs");
    let task = s
        .cx
        .update(|window, cx| workspace.update(cx, |w, cx| w.open_path(path.clone(), window, cx)));
    resolve(s.cx, task).unwrap();
    s.wait_for_rows(|rows| rows.iter().any(|r| r.trim() == "deep.rs"));
    let panel = s.panel.clone();
    run_until(s.cx, |cx| {
        cx.update(|_, cx| panel.read(cx).selected() == Some(path.as_path()))
    });
}

#[gpui::test]
fn a_new_file_is_created_inline_and_opened(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("src/", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down down");
    s.cx.dispatch_action(NewFile);
    s.settle();
    assert_eq!(s.debug()["editing"], true);
    s.cx.simulate_input("lib.rs");
    s.keys("enter");
    assert!(root.join("src/lib.rs").is_file());
    s.wait_for_rows(|rows| rows.iter().any(|r| r.trim() == "lib.rs"));
    let workspace = s.workspace.clone();
    run_until(s.cx, |cx| {
        cx.update(|window, cx| workspace.read(cx).snapshot(window, cx).panes[0].tabs == ["lib.rs"])
    });
}

#[gpui::test]
fn a_new_folder_can_be_created_with_nested_names(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("x.txt", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down");
    s.cx.dispatch_action(NewFolder);
    s.cx.simulate_input("a/b");
    s.keys("enter");
    assert!(root.join("a/b").is_dir());
    assert!(s.tabs().is_empty(), "folders don't open as tabs");
}

#[gpui::test]
fn a_bad_name_keeps_the_input_open_to_fix(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("taken.rs", "keep")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down");
    s.cx.dispatch_action(NewFile);
    s.cx.simulate_input("taken.rs");
    s.keys("enter");
    assert_eq!(s.debug()["editing"], true);
    assert_eq!(fs::read_to_string(root.join("taken.rs")).unwrap(), "keep");
    let message =
        s.cx.update(|window, cx| s.workspace.read(cx).snapshot(window, cx).message);
    assert!(message.unwrap_or_default().contains("already exists"));
    s.keys("escape");
    assert_eq!(s.debug()["editing"], false);
}

#[gpui::test]
fn renaming_an_open_file_keeps_its_tab_and_unsaved_edits(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("old.rs", "text")]);
    let mut s = setup(&root, cx);
    let workspace = s.workspace.clone();
    let path = root.join("old.rs");
    let task =
        s.cx.update(|window, cx| workspace.update(cx, |w, cx| w.open_path(path, window, cx)));
    resolve(s.cx, task).unwrap();
    s.cx.simulate_input("unsaved ");

    s.focus_panel();
    s.cx.dispatch_action(Rename);
    s.cx.simulate_input("new.rs");
    s.keys("enter");
    assert!(root.join("new.rs").is_file() && !root.join("old.rs").exists());
    assert_eq!(s.tabs(), ["new.rs"]);
    let state =
        s.cx.update(|_, cx| workspace.read(cx).editor_state(cx).unwrap());
    assert_eq!(state.text, "unsaved text");
    assert!(state.dirty);
}

#[gpui::test]
fn the_rename_input_starts_with_the_current_name_selected(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("name.rs", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down down");
    s.cx.dispatch_action(Rename);
    // Typing replaces the whole name.
    s.cx.simulate_input("other.rs");
    s.keys("enter");
    assert!(root.join("other.rs").exists());
}

#[gpui::test]
fn deleting_asks_then_uses_the_trash(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", ""), ("b.rs", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down down");
    s.keys("delete");
    assert!(s.cx.has_pending_prompt());
    s.cx.simulate_prompt_answer("Cancel");
    s.settle();
    assert!(root.join("a.rs").exists());

    s.keys("delete");
    s.cx.simulate_prompt_answer("Move to Trash");
    let trashed = s.trashed.clone();
    run_until(s.cx, |_| !trashed.lock().unwrap().is_empty());
    assert_eq!(*s.trashed.lock().unwrap(), [root.join("a.rs")]);
    s.wait_for_rows(|rows| !rows.iter().any(|r| r.trim() == "a.rs"));
}

#[gpui::test]
fn the_root_cannot_be_deleted_or_renamed(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down");
    s.keys("delete");
    assert!(!s.cx.has_pending_prompt());
    s.cx.dispatch_action(Rename);
    assert_eq!(s.debug()["editing"], false);
}

#[gpui::test]
fn moving_an_entry_into_a_folder_carries_open_buffers_along(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", "x"), ("dest/", "")]);
    let mut s = setup(&root, cx);
    let workspace = s.workspace.clone();
    let path = root.join("a.rs");
    let task =
        s.cx.update(|window, cx| workspace.update(cx, |w, cx| w.open_path(path, window, cx)));
    resolve(s.cx, task).unwrap();

    let (from, onto) = (root.join("a.rs"), root.join("dest"));
    s.cx.update(|_, cx| s.panel.update(cx, |p, cx| p.move_entry(&from, &onto, cx)));
    assert!(root.join("dest/a.rs").is_file());
    s.wait_for_rows(|rows| rows.iter().any(|r| r == "    a.rs"));
    let path =
        s.cx.update(|_, cx| workspace.read(cx).editor_state(cx).unwrap().path);
    assert_eq!(path, Some(root.join("dest/a.rs").display().to_string()));
}

#[gpui::test]
fn a_folder_cannot_be_dropped_into_itself(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a/inner/", "")]);
    let s = setup(&root, cx);
    let (from, onto) = (root.join("a"), root.join("a/inner"));
    s.cx.update(|_, cx| s.panel.update(cx, |p, cx| p.move_entry(&from, &onto, cx)));
    assert!(root.join("a/inner").is_dir());
}

#[gpui::test]
fn files_created_outside_the_app_appear(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", "")]);
    let mut s = setup(&root, cx);
    // Give the watcher a moment to start before changing anything.
    std::thread::sleep(std::time::Duration::from_millis(200));
    fs::write(root.join("external.rs"), "").unwrap();
    s.wait_for_rows(|rows| rows.iter().any(|r| r.trim() == "external.rs"));
    fs::remove_file(root.join("a.rs")).unwrap();
    s.wait_for_rows(|rows| !rows.iter().any(|r| r.trim() == "a.rs"));
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
}

#[gpui::test]
fn git_changes_and_ignored_files_are_marked(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[
        ("tracked.rs", "1"),
        ("clean.rs", "same"),
        (".gitignore", "target/\n"),
    ]);
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    git(&root, &["config", "user.name", "T"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "init"]);
    fs::write(root.join("tracked.rs"), "2").unwrap();
    fs::write(root.join("new.rs"), "").unwrap();
    fs::create_dir(root.join("target")).unwrap();

    let mut s = setup(&root, cx);
    let panel = s.panel.clone();
    run_until(s.cx, |cx| {
        let state = cx.update(|_, cx| panel.read(cx).debug_state(cx));
        state["git"]["tracked.rs"] == "Modified" && state["git"]["new.rs"] == "Untracked"
    });
    let state = s.debug();
    assert!(state["git"].get("clean.rs").is_none());
    let ignored = s.cx.update(|_, cx| {
        panel
            .read(cx)
            .rows
            .iter()
            .find(|r| r.entry.name == "target")
            .map(|r| r.entry.ignored)
    });
    assert_eq!(ignored, Some(true));
}

#[gpui::test]
fn the_tree_state_is_saved_and_restored(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a/b/c.rs", ""), ("z.rs", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    // One at a time: moving into a folder needs its contents loaded first.
    for key in ["down", "down", "right", "right", "right", "right"] {
        s.keys(key);
    }
    let saved = s.cx.update(|_, cx| s.panel.read(cx).save_state(cx));
    assert_eq!(saved["expanded"], serde_json::json!(["", "a", "a/b"]));

    let workspace = s.workspace.clone();
    let panel = s.cx.update(|window, cx| {
        let store = workspace.read(cx).store().clone();
        let project = workspace.read(cx).project().cloned();
        let weak = workspace.downgrade();
        cx.new(|cx| ProjectPanel::new(weak, workspace.clone(), store, project, window, cx))
    });
    s.cx.update(|window, cx| {
        panel.update(cx, |p, cx| p.restore_state(saved.clone(), window, cx));
    });
    run_until(s.cx, |cx| {
        cx.update(|_, cx| {
            panel
                .read(cx)
                .visible_names()
                .iter()
                .any(|r| r.trim() == "c.rs")
        })
    });
    let selected =
        s.cx.update(|_, cx| panel.read(cx).selected().map(Path::to_path_buf));
    assert_eq!(selected, Some(root.join("a/b/c.rs")));
}

#[gpui::test]
fn right_clicking_opens_a_menu_whose_items_run_actions(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("src/", "")]);
    let mut s = setup(&root, cx);
    let row = s.cx.debug_bounds("row-src").expect("the row is drawn");
    s.cx.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
    s.cx.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::none());
    s.settle();
    assert!(s.cx.update(|_, cx| s.panel.read(cx).menu.is_some()));
    // The first item is New File, which starts an inline edit in the clicked folder. The menu
    // closing hands focus back to the tree, which mustn't happen after the edit takes it, or the
    // edit would be cancelled straight away.
    s.keys("down enter");
    assert_eq!(s.debug()["editing"], true);
    let focused_input = s.cx.update(|window, cx| {
        let panel = s.panel.read(cx);
        panel
            .edit
            .as_ref()
            .is_some_and(|e| e.input.read(cx).focus_handle(cx).is_focused(window))
    });
    assert!(focused_input);
    s.cx.simulate_input("made.rs");
    s.keys("enter");
    assert!(root.join("src/made.rs").is_file());
}

#[gpui::test]
fn escape_returns_to_the_editor(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", "")]);
    let mut s = setup(&root, cx);
    let workspace = s.workspace.clone();
    let path = root.join("a.rs");
    let task =
        s.cx.update(|window, cx| workspace.update(cx, |w, cx| w.open_path(path, window, cx)));
    resolve(s.cx, task).unwrap();
    s.focus_panel();
    s.keys("escape");
    s.cx.simulate_input("typed");
    let text =
        s.cx.update(|_, cx| workspace.read(cx).editor_state(cx).unwrap().text);
    assert_eq!(text, "typed");
}

#[gpui::test]
fn a_large_folder_only_reads_what_is_shown(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    for folder in 0..50 {
        let path = root.join(format!("dir{folder}"));
        fs::create_dir(&path).unwrap();
        for file in 0..200 {
            fs::write(path.join(format!("f{file}.rs")), "").unwrap();
        }
    }
    let mut s = setup(&root, cx);
    // Ten thousand files, but only the root is read: its 50 folders show, closed. Counting reads
    // rather than timing them keeps this from failing on a busy machine.
    assert_eq!(s.rows().len(), 51);
    let panel = s.panel.clone();
    let loaded = s.cx.update(|_, cx| panel.read(cx).loaded_folder_count());
    assert_eq!(loaded, 1);
}

impl Setup<'_> {
    fn selection_names(&mut self) -> Vec<String> {
        let panel = self.panel.clone();
        self.cx.update(|_, cx| {
            panel
                .read(cx)
                .selection()
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        })
    }

    fn click_name(&mut self, name: &str, modifiers: gpui::Modifiers) {
        self.settle();
        let selector: &'static str = Box::leak(format!("row-{name}").into_boxed_str());
        let at = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no row {name}"))
            .center();
        self.cx.simulate_click(at, modifiers);
    }
}

#[gpui::test]
fn several_entries_can_be_selected_and_deleted_together(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", ""), ("b.rs", ""), ("c.rs", ""), ("d.rs", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    let secondary = if cfg!(target_os = "macos") {
        gpui::Modifiers::command()
    } else {
        gpui::Modifiers::control()
    };
    s.click_name("a.rs", gpui::Modifiers::none());
    s.click_name("c.rs", secondary);
    assert_eq!(s.selection_names(), ["a.rs", "c.rs"]);
    // Shift-click selects from the last one clicked.
    s.click_name("d.rs", gpui::Modifiers::shift());
    assert_eq!(s.selection_names(), ["c.rs", "d.rs"]);
    // Shift+Up first shrinks back to where the range started, then grows past it.
    s.keys("shift-up");
    assert_eq!(s.selection_names(), ["c.rs"]);
    s.keys("shift-up");
    assert_eq!(s.selection_names(), ["b.rs", "c.rs"]);

    s.keys("delete");
    s.cx.simulate_prompt_answer("Move to Trash");
    let trashed = s.trashed.clone();
    run_until(s.cx, |_| trashed.lock().unwrap().len() == 2);
    s.wait_for_rows(|rows| {
        let names: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
        names.ends_with(&["a.rs", "d.rs"])
    });

    // A plain arrow goes back to one.
    s.keys("down");
    assert_eq!(s.selection_names().len(), 1);
}

#[gpui::test]
fn typing_in_the_tree_jumps_to_a_matching_name(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[
        ("alpha.rs", ""),
        ("beta.rs", ""),
        ("gamma.rs", ""),
        ("betamax.rs", ""),
    ]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.cx.simulate_input("bet");
    assert_eq!(s.selection_names(), ["beta.rs"]);
    let panel = s.panel.clone();
    let query =
        s.cx.update(|_, cx| panel.read(cx).speed_search().map(String::from));
    assert_eq!(query.as_deref(), Some("bet"));
    // Down goes to the next match rather than the next row.
    s.keys("down");
    assert_eq!(s.selection_names(), ["betamax.rs"]);
    s.keys("backspace backspace backspace");
    let query =
        s.cx.update(|_, cx| panel.read(cx).speed_search().map(String::from));
    assert_eq!(query, None);
    // Escape ends a search without leaving the tree.
    s.cx.simulate_input("gam");
    s.keys("escape");
    assert_eq!(s.selection_names(), ["gamma.rs"]);
    let query =
        s.cx.update(|_, cx| panel.read(cx).speed_search().map(String::from));
    assert_eq!(query, None);
}

/// How far down the tree is scrolled, in pixels, after drawing it.
fn scrolled(s: &mut Setup) -> f32 {
    s.cx.update(|window, _| window.refresh());
    s.cx.run_until_parked();
    let panel = s.panel.clone();
    s.cx.update(|_, cx| {
        let state = panel.read(cx).nav.scroll_handle().0.borrow();
        assert!(state.deferred_scroll_to_item.is_none(), "drawn");
        -f32::from(state.base_handle.offset().y)
    })
}

fn many_files() -> Vec<(String, &'static str)> {
    (0..120).map(|i| (format!("f{i:03}.txt"), "")).collect()
}

#[gpui::test]
fn a_file_changing_on_disk_leaves_the_tree_where_it_was_scrolled(cx: &mut TestAppContext) {
    let files = many_files();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, c)| (p.as_str(), *c)).collect();
    let (_dir, root) = project(&files);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.keys("down");
    assert_eq!(scrolled(&mut s), 0.);

    // Scrolled well away from the selection, as with the wheel.
    let panel = s.panel.clone();
    s.cx.update(|_, cx| {
        let handle = panel
            .read(cx)
            .nav
            .scroll_handle()
            .0
            .borrow()
            .base_handle
            .clone();
        handle.set_offset(gpui::point(px(0.), px(-1500.)));
    });
    assert_eq!(scrolled(&mut s), 1500.);

    fs::write(root.join("f050.txt"), "changed").unwrap();
    fs::write(root.join("new.txt"), "").unwrap();
    s.wait_for_rows(|rows| rows.iter().any(|r| r.trim() == "new.txt"));
    assert_eq!(scrolled(&mut s), 1500.);
}

#[gpui::test]
fn the_target_button_shows_the_open_file_in_the_tree(cx: &mut TestAppContext) {
    let files = many_files();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, c)| (p.as_str(), *c)).collect();
    let (_dir, root) = project(&files);
    let mut s = setup(&root, cx);
    let workspace = s.workspace.clone();
    let path = root.join("f100.txt");
    let task = s
        .cx
        .update(|window, cx| workspace.update(cx, |w, cx| w.open_path(path.clone(), window, cx)));
    resolve(s.cx, task).unwrap();
    s.settle();

    // Elsewhere in the tree, at its top.
    let panel = s.panel.clone();
    s.cx.update(|_, cx| panel.update(cx, |panel, cx| panel.select_row(0, cx)));
    assert_eq!(scrolled(&mut s), 0.);

    let button =
        s.cx.debug_bounds("project-locate")
            .expect("the target button");
    s.cx.simulate_click(button.center(), Modifiers::none());
    run_until(s.cx, |cx| {
        cx.update(|_, cx| panel.read(cx).selected() == Some(path.as_path()))
    });
    assert!(
        scrolled(&mut s) > 1000.,
        "the open file is scrolled into view"
    );
}

impl Setup<'_> {
    fn options(&mut self) -> ViewOptions {
        self.cx.update(|_, cx| self.panel.read(cx).view_options())
    }

    fn set_options(&mut self, options: ViewOptions) {
        let panel = self.panel.clone();
        self.cx
            .update(|_, cx| panel.update(cx, |p, cx| p.set_view_options(options, cx)));
        self.settle();
    }

    fn menu(&mut self) -> (Vec<String>, Vec<String>) {
        self.cx.update(|_, cx| {
            self.panel
                .read(cx)
                .open_menu()
                .map(|menu| (menu.read(cx).labels(), menu.read(cx).checked_labels()))
                .unwrap_or_default()
        })
    }

    fn move_dialog(&mut self) -> Option<Entity<MoveDialog>> {
        let workspace = self.workspace.clone();
        self.cx
            .update(|_, cx| workspace.read(cx).active_modal::<MoveDialog>())
    }
}

#[gpui::test]
fn view_options_hide_and_sort_what_the_tree_shows(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[
        (".env", ""),
        ("build/out.o", ""),
        ("main.odin", ""),
        ("src/app.odin", ""),
        (".gitignore", "build/\n"),
    ]);
    let mut s = setup(&root, cx);
    let name = root.file_name().unwrap().to_string_lossy().to_string();
    assert_eq!(s.options(), ViewOptions::default());
    assert_eq!(
        s.rows()[1..],
        ["  build", "  src", "  .env", "  .gitignore", "  main.odin"]
    );

    let defaults = ViewOptions::default();
    s.set_options(ViewOptions {
        folders_on_top: false,
        ..defaults
    });
    assert_eq!(
        s.rows()[1..],
        ["  .env", "  .gitignore", "  build", "  main.odin", "  src"]
    );
    s.set_options(ViewOptions {
        show_hidden: false,
        show_ignored: false,
        ..defaults
    });
    assert_eq!(s.rows(), [name, "  src".into(), "  main.odin".into()]);

    // The options are kept with the project.
    let saved = s.cx.update(|_, cx| s.panel.read(cx).save_state(cx));
    assert_eq!(saved["options"]["show_hidden"], false);
}

#[gpui::test]
fn only_changed_files_shows_what_git_says_changed_and_opens_its_folders(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[
        ("clean.rs", "same"),
        ("deep/inner/tracked.rs", "1"),
        ("other/clean.rs", "same"),
    ]);
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    git(&root, &["config", "user.name", "T"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "init"]);
    fs::write(root.join("deep/inner/tracked.rs"), "2").unwrap();

    let mut s = setup(&root, cx);
    let panel = s.panel.clone();
    run_until(s.cx, |cx| {
        let state = cx.update(|_, cx| panel.read(cx).debug_state(cx));
        // Folders report what's changed inside them, and only shown rows are listed.
        state["git"]["deep"] == "Modified"
    });
    s.set_options(ViewOptions {
        only_changed: true,
        ..ViewOptions::default()
    });
    s.wait_for_rows(|rows| rows.len() == 4);
    assert_eq!(s.rows()[1..], ["  deep", "    inner", "      tracked.rs"]);
}

#[gpui::test]
fn the_options_button_offers_the_view_options_with_their_state(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[(".env", ""), ("a.rs", "")]);
    let mut s = setup(&root, cx);
    let button =
        s.cx.debug_bounds("project-options")
            .expect("the options button");
    s.cx.simulate_click(button.center(), Modifiers::none());
    let (labels, checked) = s.menu();
    assert_eq!(
        labels,
        [
            "Folders on Top",
            "Show Hidden Files",
            "Show Ignored Files",
            "Only Changed Files"
        ]
    );
    assert_eq!(
        checked,
        ["Folders on Top", "Show Hidden Files", "Show Ignored Files"]
    );
    // The second item: Show Hidden Files.
    s.keys("down down enter");
    s.wait_for_rows(|rows| rows.len() == 2);
    assert!(!s.options().show_hidden);
}

#[gpui::test]
fn new_offers_a_file_or_a_folder(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("a.rs", "")]);
    let mut s = setup(&root, cx);
    s.focus_panel();
    s.cx.dispatch_action(New);
    assert_eq!(s.menu().0, ["File", "Folder"]);
    s.keys("down down enter");
    assert_eq!(s.debug()["editing"], true);
    s.cx.simulate_input("src");
    s.keys("enter");
    s.wait_for_rows(|rows| rows.iter().any(|r| r == "  src"));
    assert!(root.join("src").is_dir(), "a folder, not a file");
}

#[gpui::test]
fn dropping_onto_a_folder_asks_before_moving(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("main.odin", "x"), ("src/", "")]);
    let mut s = setup(&root, cx);
    let (from, onto) = (root.join("main.odin"), root.join("src"));
    s.cx.update(|window, cx| {
        s.panel.update(cx, |p, cx| {
            p.request_move(vec![from.clone()], &onto, window, cx)
        })
    });
    let dialog = s.move_dialog().expect("the Move dialog");
    let (question, can_update) = s.cx.update(|_, cx| {
        let dialog = dialog.read(cx);
        (dialog.question(), dialog.can_update_references())
    });
    assert_eq!(question, "Move file main.odin to src");
    // No language server runs here, so there's nothing to update.
    assert!(!can_update);
    assert!(from.is_file(), "nothing moves before it's confirmed");

    s.cx.simulate_keystrokes("enter");
    s.wait_for_rows(|rows| rows.iter().any(|r| r == "    main.odin"));
    assert!(root.join("src/main.odin").is_file());
    assert!(s.move_dialog().is_none());
}

#[gpui::test]
fn cancelling_the_move_leaves_everything_where_it_was(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("main.odin", "x"), ("src/", "")]);
    let mut s = setup(&root, cx);
    let (from, onto) = (root.join("main.odin"), root.join("src"));
    s.cx.update(|window, cx| {
        s.panel.update(cx, |p, cx| {
            p.request_move(vec![from.clone()], &onto, window, cx)
        })
    });
    assert!(s.move_dialog().is_some());
    s.cx.simulate_keystrokes("escape");
    assert!(s.move_dialog().is_none());
    assert!(from.is_file());
    assert!(!root.join("src/main.odin").exists());
}

#[gpui::test]
fn dropping_into_the_folder_it_is_already_in_asks_nothing(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("src/a.odin", "")]);
    let mut s = setup(&root, cx);
    let (from, onto) = (root.join("src/a.odin"), root.join("src"));
    s.cx.update(|window, cx| {
        s.panel.update(cx, |p, cx| {
            p.request_move(vec![from.clone()], &onto, window, cx)
        })
    });
    assert!(s.move_dialog().is_none());
}

/// A TypeScript server that, asked about moving `util.ts`, gives the edit to `app.ts`'s import,
/// and records what it's told.
fn renaming_server(root: PathBuf, methods: Arc<Mutex<Vec<String>>>) -> gleipnir_core::Launcher {
    use gleipnir_lsp::{LanguageServer, path_to_uri, read_message, write_message};
    use serde_json::{Value, json};
    std::rc::Rc::new(move |_, _, _| {
        let (client_read, server_write) = std::io::pipe()?;
        let (server_read, client_write) = std::io::pipe()?;
        let (root, methods) = (root.clone(), methods.clone());
        std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(server_read);
            let mut writer = server_write;
            while let Ok(Some(message)) = read_message(&mut reader) {
                let Some(method) = message["method"].as_str() else {
                    continue;
                };
                methods.lock().unwrap().push(method.to_string());
                let result = match method {
                    "initialize" => json!({ "capabilities": { "textDocumentSync": 1,
                        "workspace": { "fileOperations": {
                            "willRename": { "filters": [{ "pattern": { "glob": "**/*.ts" } }] },
                            "didRename": { "filters": [{ "pattern": { "glob": "**/*.ts" } }] },
                        } } } }),
                    "workspace/willRenameFiles" => {
                        let app = path_to_uri(&root.join("app.ts")).as_str().to_string();
                        let range = json!({ "start": { "line": 0, "character": 19 },
                            "end": { "line": 0, "character": 25 } });
                        json!({ "changes": { app: [{ "range": range, "newText": "./lib/util" }] } })
                    }
                    _ => Value::Null,
                };
                if message.get("id").is_some() {
                    let reply = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
                    write_message(&mut writer, &reply).ok();
                }
            }
        });
        Ok(LanguageServer::from_streams(
            "fake",
            client_read,
            client_write,
            None::<std::io::Empty>,
        ))
    })
}

#[gpui::test]
fn moving_with_update_references_applies_the_servers_edits_first(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[
        ("app.ts", "import { u } from \"./util\";\n"),
        ("util.ts", "export const u = 1;\n"),
        ("lib/", ""),
    ]);
    let mut s = setup(&root, cx);
    let methods = Arc::new(Mutex::new(Vec::new()));
    let workspace = s.workspace.clone();
    let launcher = renaming_server(root.clone(), methods.clone());
    let servers = s.cx.update(|_, cx| {
        workspace.update(cx, |w, cx| {
            let toolchains = w.toolchains().clone();
            let servers = cx.new(|cx| {
                gleipnir_core::LanguageServers::with_launcher(
                    Some(root.clone()),
                    toolchains,
                    launcher,
                    cx,
                )
            });
            w.set_language_servers(servers.clone());
            servers
        })
    });
    let path = root.join("util.ts");
    let task =
        s.cx.update(|window, cx| workspace.update(cx, |w, cx| w.open_path(path, window, cx)));
    let editor = resolve(s.cx, task).unwrap();
    s.cx.update(|_, cx| {
        let buffer = editor.read(cx).buffer().clone();
        servers.update(cx, |servers, cx| servers.register_buffer(&buffer, cx));
    });
    run_until(s.cx, |cx| {
        cx.update(|_, cx| {
            matches!(
                servers.read(cx).status("typescript"),
                Some(gleipnir_core::ServerStatus::Running { .. })
            )
        })
    });

    let (from, onto) = (root.join("util.ts"), root.join("lib"));
    s.cx.update(|window, cx| {
        s.panel.update(cx, |p, cx| {
            p.request_move(vec![from.clone()], &onto, window, cx)
        })
    });
    let dialog = s.move_dialog().expect("the Move dialog");
    assert!(s.cx.update(|_, cx| dialog.read(cx).updates_references()));
    s.cx.simulate_keystrokes("enter");

    run_until(s.cx, |_| root.join("lib/util.ts").is_file());
    run_until(s.cx, |_| {
        fs::read_to_string(root.join("app.ts")).unwrap() == "import { u } from \"./lib/util\";\n"
    });
    let methods = methods.clone();
    run_until(s.cx, |_| {
        methods
            .lock()
            .unwrap()
            .iter()
            .any(|m| m == "workspace/didRenameFiles")
    });
    // The open file went with it.
    let open =
        s.cx.update(|_, cx| workspace.read(cx).editor_state(cx).unwrap().path);
    assert_eq!(open, Some(root.join("lib/util.ts").display().to_string()));
}

#[gpui::test]
fn dragging_a_row_onto_a_folder_opens_the_move_dialog(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("main.odin", "x"), ("src/", "")]);
    let mut s = setup(&root, cx);
    s.rows();
    let from = s.cx.debug_bounds("row-main.odin").expect("main.odin's row");
    let onto = s.cx.debug_bounds("row-src").expect("src's row");
    s.cx.simulate_mouse_down(from.center(), MouseButton::Left, Modifiers::none());
    s.cx.simulate_mouse_move(
        gpui::point(from.center().x, from.center().y + px(4.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    s.cx.simulate_mouse_move(onto.center(), MouseButton::Left, Modifiers::none());
    s.cx.simulate_mouse_up(onto.center(), MouseButton::Left, Modifiers::none());
    let dialog = s.move_dialog().expect("the Move dialog");
    let question = s.cx.update(|_, cx| dialog.read(cx).question());
    assert_eq!(question, "Move file main.odin to src");
}

#[gpui::test]
fn dropping_onto_a_file_in_the_same_folder_says_why_nothing_moved(cx: &mut TestAppContext) {
    // As when `src` was made with New File rather than New Folder.
    let (_dir, root) = project(&[("main.odin", "x"), ("src", "")]);
    let mut s = setup(&root, cx);
    let (from, onto) = (root.join("main.odin"), root.join("src"));
    s.cx.update(|window, cx| {
        s.panel.update(cx, |p, cx| {
            p.request_move(vec![from.clone()], &onto, window, cx)
        })
    });
    s.cx.run_until_parked();
    assert!(s.move_dialog().is_none());
    let workspace = s.workspace.clone();
    let message =
        s.cx.update(|window, cx| workspace.read(cx).snapshot(window, cx).message);
    let folder = root.file_name().unwrap().to_string_lossy();
    assert_eq!(
        message,
        Some(format!(
            "src is a file, so main.odin would go into its folder, {folder}, where it already is"
        ))
    );
}
