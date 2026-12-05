use super::*;
use gleipnir_core::{BufferStore, Toolchains};
use gleipnir_packages::Env;
use gleipnir_packages::sdk_install::{ReleaseSource, SdkRelease};
use gleipnir_packages::templates::OptionValue;
use gleipnir_test_support::{isolate_state, run_until};
use gleipnir_workspace::{GlobalStore, Workspace};
use gpui::{
    AppContext as _, Focusable as _, Modifiers, TestAppContext, VisualTestContext, px, size,
};
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// A machine with only a Rust toolchain on its PATH, and a folder for new projects.
struct Machine {
    _dir: tempfile::TempDir,
    base: PathBuf,
    env: Env,
}

impl Machine {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        executable(
            &base.join("rust/bin/cargo"),
            "echo 'cargo 1.91.0 (abc 2026-10-01)'",
        );
        fs::create_dir_all(base.join("projects")).unwrap();
        let path = format!("{}:/usr/bin:/bin", base.join("rust/bin").display());
        let env = Env::from_pairs([("PATH", path.as_str()), ("HOME", "/nonexistent")]);
        Self {
            _dir: dir,
            base,
            env,
        }
    }

    fn projects(&self) -> PathBuf {
        self.base.join("projects")
    }
}

fn executable(path: &Path, script: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn setup(
    cx: &mut TestAppContext,
    root: Option<PathBuf>,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    isolate_state();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gleipnir_ui::init_theme(cx);
        gleipnir_ui::bind_text_input_keys(cx);
        gleipnir_ui::bind_context_menu_keys(cx);
        gleipnir_workspace::bind_keys(cx);
        bind_keys(cx);
    });
    let store = cx.new(|_| BufferStore::new());
    cx.update(|cx| cx.set_global(GlobalStore(store.clone())));
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(store, root, window, cx);
        add_to_workspace(&mut workspace, window, cx);
        workspace
    });
    cx.simulate_resize(size(px(1200.), px(800.)));
    (workspace, cx)
}

/// What the dialog opened, in place of opening windows.
type Opens = Rc<RefCell<Vec<Opened>>>;

/// Opens the dialog over the machine's SDKs, recording what it would open.
fn open_on(
    machine: &Machine,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> (Entity<NewProjectView>, Entity<Toolchains>, Opens) {
    let env = machine.env.clone();
    let managed = machine.base.join("managed");
    let toolchains = cx.new(|cx| Toolchains::with_environment(None, env, managed, cx));
    run_until(cx, |cx| {
        cx.update(|_, cx| !toolchains.read(cx).packages().is_empty())
    });
    let location = machine.projects();
    let view = workspace
        .update_in(cx, |workspace, window, cx| {
            let toolchains = toolchains.clone();
            workspace.toggle_modal(window, cx, move |window, cx| {
                NewProjectView::new(toolchains, location, window, cx)
            })
        })
        .unwrap();
    let opens: Opens = Rc::default();
    let recorded = opens.clone();
    let env = machine.env.clone();
    view.update(cx, |view, _| {
        view.set_env(env);
        view.set_opener(Rc::new(move |opened, _| recorded.borrow_mut().push(opened)));
        view.set_lister(Arc::new(|_| panic!("the network isn't used in tests")));
        view.set_installer(Arc::new(|_, _, _| panic!("nothing is installed in tests")));
    });
    (view, toolchains, opens)
}

fn problem(view: &Entity<NewProjectView>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| view.read(cx).problem(cx))
}

fn modal_open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .active_modal::<NewProjectView>()
            .is_some()
    })
}

#[gpui::test]
fn the_action_opens_it_even_without_a_project_and_escape_closes_it(cx: &mut TestAppContext) {
    let (workspace, cx) = setup(cx, None);
    cx.dispatch_action(NewProject);
    assert!(modal_open(&workspace, cx));
    let view = cx
        .update(|_, cx| workspace.read(cx).active_modal::<NewProjectView>())
        .unwrap();
    // It starts on the first kind, with a name ready to type over.
    let name = cx.update(|_, cx| view.read(cx).name_input().read(cx).text());
    assert!(name.starts_with("untitled"), "{name}");
    cx.simulate_keystrokes("escape");
    assert!(!modal_open(&workspace, cx));
}

#[gpui::test]
fn names_and_locations_are_checked_and_say_why(cx: &mut TestAppContext) {
    let machine = Machine::new();
    let (workspace, cx) = setup(cx, None);
    let (view, _, _) = open_on(&machine, &workspace, cx);
    let projects = machine.projects();
    fs::create_dir_all(projects.join("taken")).unwrap();
    fs::write(projects.join("taken/file"), "x").unwrap();
    view.update(cx, |view, cx| view.select_template("empty", cx));

    view.update(cx, |view, cx| view.set_name("", cx));
    assert!(problem(&view, cx).unwrap().contains("Enter a name"));
    view.update(cx, |view, cx| view.set_name("taken", cx));
    assert!(problem(&view, cx).unwrap().contains("isn't empty"));
    view.update(cx, |view, cx| view.set_name("My Project", cx));
    assert_eq!(problem(&view, cx), None);
    view.update(cx, |view, cx| view.set_location("relative/folder", cx));
    assert!(problem(&view, cx).unwrap().contains("full path"));
    view.update(cx, |view, cx| {
        view.set_location(projects.to_str().unwrap(), cx)
    });

    // Rust is pickier about names than folders are.
    view.update(cx, |view, cx| view.select_template("rust", cx));
    assert!(problem(&view, cx).unwrap().contains("Rust"));
    view.update(cx, |view, cx| view.set_name("my_project", cx));
    assert_eq!(problem(&view, cx), None);

    // Pressing Enter with something wrong says so, rather than doing nothing.
    view.update(cx, |view, cx| view.set_name("", cx));
    view.update(cx, |view, cx| view.create(cx));
    assert!(!cx.update(|_, cx| view.read(cx).is_creating()));
    assert!(modal_open(&workspace, cx));
}

#[gpui::test]
fn choosing_a_kind_changes_its_options_and_sdks(cx: &mut TestAppContext) {
    let machine = Machine::new();
    let (workspace, cx) = setup(cx, None);
    let (view, _, _) = open_on(&machine, &workspace, cx);
    let state = |view: &Entity<NewProjectView>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.options().keys().cloned().collect::<Vec<_>>(),
                view.template().sdk_kind,
                view.chosen_sdk(cx).map(|s| s.root),
            )
        })
    };

    view.update(cx, |view, cx| view.select_template("rust", cx));
    let (options, kind, chosen) = state(&view, cx);
    assert_eq!(options, ["kind"]);
    assert_eq!(kind, Some("rust"));
    // The one on PATH is offered, among any others this machine has, like rustup's ~/.cargo on
    // CI. Which is the default depends on those, and on SDKs other tests add to the state they
    // share, so here it's only one of them.
    let candidates = cx.update(|_, cx| view.read(cx).sdk_candidates(cx));
    let on_path = candidates
        .iter()
        .find(|c| c.root == machine.base.join("rust"))
        .expect("the SDK on PATH");
    assert_eq!(on_path.version.as_deref(), Some("1.91.0"));
    let chosen = chosen.expect("a default SDK");
    assert!(candidates.iter().any(|c| c.root == chosen), "{chosen:?}");

    view.update(cx, |view, cx| view.select_template("typescript", cx));
    let (options, kind, _) = state(&view, cx);
    assert_eq!(options, ["npm_install", "vitest"]);
    assert_eq!(kind, Some("node"));

    view.update(cx, |view, cx| view.select_template("empty", cx));
    let (options, kind, chosen) = state(&view, cx);
    assert!(options.is_empty());
    assert_eq!((kind, chosen), (None, None));
    assert!(cx.update(|_, cx| view.read(cx).sdk_candidates(cx).is_empty()));

    // Options are kept per kind while switching.
    view.update(cx, |view, cx| {
        view.select_template("rust", cx);
        view.set_option("kind", OptionValue::Choice("library".into()), cx);
        view.select_template("go", cx);
        view.select_template("rust", cx);
    });
    let kind = cx.update(|_, cx| view.read(cx).options().get("kind").cloned());
    assert_eq!(kind, Some(OptionValue::Choice("library".into())));

    // With no SDK for a kind, Create says to choose or download one.
    view.update(cx, |view, cx| view.select_template("odin", cx));
    if cx.update(|_, cx| view.read(cx).sdk_candidates(cx).is_empty()) {
        let problem = problem(&view, cx).unwrap();
        assert!(problem.contains("Odin compiler"), "{problem}");
        assert!(problem.contains("download"), "{problem}");
    }
}

#[gpui::test]
fn the_sdk_chooser_offers_what_was_found_and_ways_to_get_more(cx: &mut TestAppContext) {
    let machine = Machine::new();
    let (workspace, cx) = setup(cx, None);
    let (view, _, _) = open_on(&machine, &workspace, cx);
    view.update(cx, |view, cx| view.select_template("rust", cx));
    cx.run_until_parked();
    let chooser = cx.debug_bounds("new-project-sdk").expect("the SDK chooser");
    cx.simulate_click(chooser.center(), Modifiers::none());
    let labels = cx.update(|_, cx| view.read(cx).menu_labels(cx));
    // The SDK on PATH, among any this machine has installed itself.
    assert!(
        labels.iter().any(|l| l.starts_with("1.91.0 · ")),
        "{labels:?}"
    );
    assert_eq!(
        &labels[labels.len() - 2..],
        ["Download…", "Add SDK from disk…"]
    );
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| view.read(cx).menu_labels(cx)).is_empty());
    assert!(modal_open(&workspace, cx), "escape closed only the menu");
}

#[gpui::test]
fn a_rust_project_is_created_on_enter_and_opened_with_its_sdk(cx: &mut TestAppContext) {
    let machine = Machine::new();
    let (workspace, cx) = setup(cx, None);
    let (view, _, opens) = open_on(&machine, &workspace, cx);
    view.update(cx, |view, cx| {
        view.select_template("rust", cx);
        view.set_name("hello", cx);
        view.set_option("kind", OptionValue::Choice("library".into()), cx);
        // Chosen rather than left to the default, which depends on what the machine has.
        view.choose_sdk("rust", machine.base.join("rust"), cx);
    });
    cx.simulate_keystrokes("enter");
    run_until(cx, |_| !opens.borrow().is_empty());
    let root = machine.projects().join("hello");
    assert_eq!(
        opens.borrow()[0],
        Opened {
            root: root.clone(),
            sdk: Some(("rust".into(), machine.base.join("rust"))),
            warnings: vec![],
        }
    );
    assert!(root.join("src/lib.rs").is_file());
    assert!(
        fs::read_to_string(root.join("Cargo.toml"))
            .unwrap()
            .contains("edition = \"2024\"")
    );
    assert!(!modal_open(&workspace, cx));
}

#[gpui::test]
fn an_empty_project_with_git_opens_in_a_window_of_its_own(cx: &mut TestAppContext) {
    let machine = Machine::new();
    let (workspace, cx) = setup(cx, None);
    let (view, _, _) = open_on(&machine, &workspace, cx);
    // The real opener this time.
    view.update(cx, |view, cx| {
        view.set_opener(Rc::new(open_created));
        view.select_template("empty", cx);
        view.set_name("blank", cx);
        view.set_git(true, cx);
    });
    let windows = cx.update(|_, cx| cx.windows().len());
    view.update(cx, |view, cx| view.create(cx));
    run_until(cx, |cx| {
        cx.update(|_, cx| cx.windows().len()) == windows + 1
    });
    let root = machine.projects().join("blank");
    assert!(root.join(".gitignore").is_file());
    if machine.env.which("git").is_some() {
        assert!(root.join(".git").is_dir());
    }
    let roots: Vec<Option<PathBuf>> = cx.update(|_, cx| {
        cx.windows()
            .into_iter()
            .filter_map(|w| w.downcast::<Workspace>())
            .filter_map(|w| w.read(cx).ok().map(|w| w.root().map(Path::to_path_buf)))
            .collect()
    });
    assert!(roots.contains(&Some(root)), "{roots:?}");
}

fn fake_go_release() -> SdkRelease {
    SdkRelease {
        kind: "go".into(),
        version: "9.9.9".into(),
        label: "Go 9.9.9".into(),
        source: ReleaseSource::Rustup {
            toolchain: "unused".into(),
        },
    }
}

#[gpui::test]
fn a_downloaded_sdk_is_added_for_every_project_and_chosen_here(cx: &mut TestAppContext) {
    let machine = Machine::new();
    let (workspace, cx) = setup(cx, None);
    let (view, toolchains, _) = open_on(&machine, &workspace, cx);
    let installed = machine.base.join("sdks/go/9.9.9");
    let before = cx.update(|_, cx| {
        toolchains
            .read(cx)
            .package("go")
            .and_then(|p| p.chosen.clone())
            .map(|s| s.root)
    });
    view.update(cx, |view, cx| {
        view.select_template("go", cx);
        view.set_lister(Arc::new(|kind| {
            assert_eq!(kind, "go");
            Ok(vec![fake_go_release()])
        }));
        let root = installed.clone();
        view.set_installer(Arc::new(move |kind, release, progress| {
            assert_eq!((kind, release.version.as_str()), ("go", "9.9.9"));
            progress("Downloading Go 9.9.9… 1 of 2 MB");
            executable(&root.join("bin/go"), "echo go version go9.9.9 test");
            Ok(root.clone())
        }));
    });

    // Download… asks which versions there are, and offers them.
    view.update_in(cx, |view, window, cx| {
        view.list_releases("go".into(), window, cx)
    });
    run_until(cx, |cx| cx.update(|_, cx| !view.read(cx).is_downloading()));
    let labels = cx.update(|_, cx| view.read(cx).menu_labels(cx));
    assert_eq!(labels, ["Go 9.9.9"]);
    cx.simulate_keystrokes("escape");

    view.update(cx, |view, cx| view.download(fake_go_release(), cx));
    assert!(
        problem(&view, cx)
            .unwrap()
            .contains("Wait for the SDK download")
    );
    run_until(cx, |cx| cx.update(|_, cx| !view.read(cx).is_downloading()));
    let chosen = cx.update(|_, cx| view.read(cx).chosen_sdk(cx)).unwrap();
    assert_eq!(chosen.root, installed);
    assert_eq!(chosen.version.as_deref(), Some("9.9.9"));
    // It's an SDK for every project now, but this window's project keeps the one it had.
    let (candidates, after) = cx.update(|_, cx| {
        let go = toolchains.read(cx).package("go").unwrap();
        (
            go.candidates
                .iter()
                .map(|c| c.root.clone())
                .collect::<Vec<_>>(),
            go.chosen.clone().map(|s| s.root),
        )
    });
    assert!(candidates.contains(&installed));
    if before.is_some() {
        assert_eq!(after, before);
    }
    let saved = fs::read_to_string(gleipnir_packages::state_dir().join("toolchains.json")).unwrap();
    assert!(saved.contains("9.9.9"), "{saved}");
}

#[gpui::test]
fn a_failed_download_says_why(cx: &mut TestAppContext) {
    let machine = Machine::new();
    let (workspace, cx) = setup(cx, None);
    let (view, _, _) = open_on(&machine, &workspace, cx);
    view.update(cx, |view, cx| {
        view.select_template("go", cx);
        view.set_installer(Arc::new(|_, _, _| anyhow::bail!("the network is down")));
        view.download(fake_go_release(), cx);
    });
    run_until(cx, |cx| cx.update(|_, cx| !view.read(cx).is_downloading()));
    let problem = cx.update(|_, cx| view.read(cx).sdk_problem().map(String::from));
    assert!(problem.unwrap().contains("the network is down"));
}

#[gpui::test]
fn tab_moves_between_the_name_and_the_location(cx: &mut TestAppContext) {
    let machine = Machine::new();
    let (workspace, cx) = setup(cx, None);
    let (view, _, _) = open_on(&machine, &workspace, cx);
    let focused = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let view = view.read(cx);
            (
                view.name_input()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window),
                view.location_input()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window),
            )
        })
    };
    assert_eq!(focused(cx), (true, false));
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), (false, true));
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(focused(cx), (true, false));
    // Typing replaces the suggested name.
    cx.simulate_input("typed");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).name_input().read(cx).text()),
        "typed"
    );
}
