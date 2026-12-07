//! Gleipnir: an IDE for TypeScript, JavaScript, Odin, Rust and Go.

mod driver;

use gleipnir_core::BufferStore;
use gleipnir_workspace::{
    GlobalStore, NewFile, OpenFile, OpenFolder, Quit, SaveAs, SplitDown, SplitRight, WorkspaceInit,
    last_project, load_user_keymap, open_project_window, project_root_for,
};
use gpui::{App, AppContext as _, Menu, MenuItem};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// How often to check open files for external changes. The project watcher only reports on files
/// inside the project, and open files can be anywhere.
/// A safety net only: open files' folders are watched, so changes normally show at once.
const DISK_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// What the command line asked for.
struct LaunchTarget {
    root: Option<PathBuf>,
    file: Option<PathBuf>,
    /// Where in the file, counted from 1, as editors and Unity's `$(Line)` count.
    line: Option<u32>,
    column: Option<u32>,
}

/// The command line: a folder or a file, which may end in `:line` or `:line:column`, and
/// `--line N` and `--column N` for programs that pass them separately, as Unity can.
fn parse_arguments(args: impl Iterator<Item = std::ffi::OsString>) -> LaunchTarget {
    let mut path = None;
    let (mut line, mut column) = (None, None);
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        let number = |value: Option<std::ffi::OsString>| {
            value.and_then(|v| v.to_str().and_then(|v| v.parse::<u32>().ok()))
        };
        match arg.to_str() {
            Some("--line" | "-l") => line = number(args.next()),
            Some("--column" | "-c") => column = number(args.next()),
            _ => path = Some(PathBuf::from(arg)),
        }
    }
    let mut target = launch_target(path.map(|path| split_position(path, &mut line, &mut column)));
    target.line = line;
    target.column = column;
    target
}

/// `file.cs:12` or `file.cs:12:4`, when there's no file with that name.
fn split_position(path: PathBuf, line: &mut Option<u32>, column: &mut Option<u32>) -> PathBuf {
    if path.exists() {
        return path;
    }
    let Some(text) = path.to_str() else {
        return path;
    };
    let mut parts = text.rsplitn(3, ':');
    let last = parts.next().and_then(|n| n.parse::<u32>().ok());
    let middle = parts.next();
    let first = parts.next();
    match (first, middle, last) {
        (Some(file), Some(l), Some(c)) if l.parse::<u32>().is_ok() => {
            *line = line.or(l.parse().ok());
            *column = column.or(Some(c));
            PathBuf::from(file)
        }
        (None, Some(file), Some(l)) => {
            *line = line.or(Some(l));
            PathBuf::from(file)
        }
        (Some(file), Some(rest), Some(l)) => {
            *line = line.or(Some(l));
            PathBuf::from(format!("{file}:{rest}"))
        }
        _ => path,
    }
}

/// A folder opens as a project. A file opens in the project it belongs to. With neither, the last
/// project comes back.
fn launch_target(argument: Option<PathBuf>) -> LaunchTarget {
    match argument {
        Some(path) if path.is_dir() => LaunchTarget {
            root: Some(path),
            file: None,
            line: None,
            column: None,
        },
        Some(path) => LaunchTarget {
            root: project_root_for(&absolute(&path)),
            file: Some(absolute(&path)),
            line: None,
            column: None,
        },
        None => LaunchTarget {
            root: last_project(),
            file: None,
            line: None,
            column: None,
        },
    }
}

fn absolute(path: &std::path::Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Makes the theme the settings choose the one in use.
fn apply_theme(cx: &mut App) {
    let theme = gleipnir_ui::Theme::from_settings(
        gleipnir_core::settings(cx),
        cx.global::<gleipnir_ui::Themes>(),
    );
    cx.set_global(theme);
}

/// How often the themes folder and the settings file are looked at for changes made outside.
const CONFIG_POLL: Duration = Duration::from_secs(1);

/// Reads themes and settings again when their files change, so a theme made or switched by hand
/// or by an AI agent shows at once. Looking costs a few file times a second.
fn watch_settings_and_themes(themes_dir: PathBuf, cx: &mut App) {
    let settings_path = gleipnir_packages::settings::settings_path();
    let modified = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let mut themes_seen = gleipnir_ui::themes::fingerprint(&themes_dir);
    let mut settings_seen = modified(&settings_path);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(CONFIG_POLL).await;
            let themes_now = gleipnir_ui::themes::fingerprint(&themes_dir);
            if themes_now != themes_seen {
                themes_seen = themes_now;
                let themes = gleipnir_ui::Themes::load(&themes_dir);
                cx.update(|cx| cx.set_global(themes));
            }
            let settings_now = modified(&settings_path);
            if settings_now != settings_seen {
                settings_seen = settings_now;
                cx.update(gleipnir_core::reload_settings);
            }
        }
    })
    .detach();
}

/// Binds every feature's default keys, then the person's own, which win. Returns problems with
/// the person's keymap file.
fn bind_all_keys(cx: &mut App) -> Vec<String> {
    gleipnir_ui::bind_text_input_keys(cx);
    gleipnir_ui::bind_context_menu_keys(cx);
    gleipnir_editor::bind_keys(cx);
    gleipnir_workspace::bind_keys(cx);
    gleipnir_project_panel::bind_keys(cx);
    gleipnir_search::bind_keys(cx);
    gleipnir_settings_ui::bind_keys(cx);
    gleipnir_code_nav::bind_keys(cx);
    gleipnir_debugger_ui::bind_keys(cx);
    gleipnir_git_ui::bind_keys(cx);
    gleipnir_terminal::bind_keys(cx);
    gleipnir_new_project::bind_keys(cx);
    // Loaded last, so that it overrides the defaults.
    load_user_keymap(&gleipnir_workspace::user_keymap_path(), cx)
}

fn main() {
    // `gleipnir mcp` is what coding agents start as Gleipnir's MCP server: a pipe to a window's
    // socket, which must start at once, so it's handled before anything else is set up.
    let mut args = std::env::args_os().skip(1);
    match args.next().as_ref().and_then(|first| first.to_str()) {
        Some("mcp") => std::process::exit(gleipnir_agent::mcp_main(args.collect())),
        Some("--version" | "-V") => {
            println!("gleipnir {}", gleipnir_workspace::version_string());
            return;
        }
        _ => {}
    }
    let target = parse_arguments(std::env::args_os().skip(1));
    let script = std::env::var_os("GLEIPNIR_SCRIPT").map(PathBuf::from);
    // A file goes to the window that already has its project, as when Unity opens a script.
    if script.is_none()
        && let Some(file) = &target.file
        && gleipnir_agent::remote::open_in_running_window(file, target.line, target.column)
    {
        return;
    }
    // Asking the login shell for its environment takes about a second, so start it now. An app
    // started from the Dock has a bare PATH without it, and wouldn't find any tools.
    gleipnir_packages::env::warm_up();

    gpui_platform::application()
        .with_assets(gleipnir_ui::Assets)
        .run(move |cx: &mut App| {
            gleipnir_core::init_settings(cx);
            let themes_dir = gleipnir_ui::themes_dir();
            // The folder says how to make a theme, for people and AI agents alike.
            gleipnir_ui::themes::write_guide(&themes_dir).ok();
            cx.set_global(gleipnir_ui::Themes::load(&themes_dir));
            apply_theme(cx);
            watch_settings_and_themes(themes_dir, cx);
            let keymap_errors = bind_all_keys(cx);
            let keymap_path = gleipnir_workspace::user_keymap_path();
            cx.set_global(gleipnir_workspace::KeymapReload(Rc::new(|cx| {
                cx.clear_key_bindings();
                let errors = bind_all_keys(cx);
                set_menus(cx);
                errors
            })));
            set_menus(cx);
            // Agents started in the terminal get the window's tools.
            gleipnir_agent::launch::init(cx);
            // Scripted runs, which test the app, stay off the network.
            if script.is_none() {
                gleipnir_updater::init(cx);
            }

            cx.on_action(|_: &Quit, cx| cx.quit());
            // The local model's server goes with the app.
            cx.on_app_quit(|_| async { gleipnir_suggest::llama::shutdown() })
                .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            // This takes tens of milliseconds, which the first highlighted frame shouldn't pay for.
            cx.background_spawn(async { gleipnir_syntax::precompile_queries() })
                .detach();

            let store = cx.new(|cx| {
                let mut store = BufferStore::new();
                store.start_watching(cx);
                store.start_polling(DISK_POLL_INTERVAL, cx);
                store
            });
            cx.set_global(GlobalStore(store.clone()));
            // Settings take effect as they change: the theme and fonts, and open files'
            // indentation.
            cx.observe_global::<gleipnir_core::AppSettings>(move |cx| {
                apply_theme(cx);
                store.update(cx, |store, cx| store.apply_code_style(cx));
                cx.refresh_windows();
            })
            .detach();
            cx.observe_global::<gleipnir_ui::Themes>(|cx| {
                apply_theme(cx);
                cx.refresh_windows();
            })
            .detach();
            cx.set_global(WorkspaceInit(Rc::new(|workspace, window, cx| {
                gleipnir_project_panel::add_to_workspace(workspace, window, cx);
                gleipnir_search::add_to_workspace(workspace, window, cx);
                gleipnir_settings_ui::add_to_workspace(workspace, window, cx);
                gleipnir_code_nav::add_to_workspace(workspace, window, cx);
                gleipnir_debugger_ui::add_to_workspace(workspace, window, cx);
                gleipnir_git_ui::add_to_workspace(workspace, window, cx);
                gleipnir_suggest::add_to_workspace(workspace, window, cx);
                gleipnir_agent::add_to_workspace(workspace, window, cx);
                gleipnir_terminal::add_to_workspace(workspace, window, cx);
                gleipnir_updater::add_to_workspace(workspace, window, cx);
                gleipnir_new_project::add_to_workspace(workspace, window, cx);
            })));

            let window = open_project_window(target.root.clone(), false, cx);
            if let Some(file) = target.file.clone() {
                let position = target.line.map(|line| {
                    (
                        line.saturating_sub(1) as usize,
                        target.column.map_or(0, |c| c.saturating_sub(1) as usize),
                    )
                });
                window
                    .update(cx, |workspace, window, cx| {
                        workspace.open_path_at(file, position, window, cx).detach();
                    })
                    .ok();
            }
            if !keymap_errors.is_empty() {
                let message = format!("{}: {}", keymap_path.display(), keymap_errors.join("; "));
                eprintln!("{message}");
                window
                    .update(cx, |workspace, _, cx| workspace.show_error(message, cx))
                    .ok();
            }

            if let Some(script) = script.clone() {
                driver::run(script, window, cx);
            } else {
                cx.activate(true);
            }
        });
}

fn set_menus(cx: &mut App) {
    let mut menus = vec![
        Menu {
            name: "Gleipnir".into(),
            items: vec![
                MenuItem::action("About Gleipnir", gleipnir_workspace::About),
                MenuItem::separator(),
                MenuItem::action("Settings…", gleipnir_settings_ui::OpenSettings),
                MenuItem::action("Check for Updates…", gleipnir_updater::CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action("Quit", Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New Project…", gleipnir_new_project::NewProject),
                MenuItem::action("New", NewFile),
                MenuItem::action("Open File…", OpenFile),
                MenuItem::action("Open Folder…", OpenFolder),
                MenuItem::action("Manage Projects…", gleipnir_workspace::ManageProjects),
                MenuItem::separator(),
                MenuItem::action("Save", gleipnir_editor::Save),
                MenuItem::action("Save As…", SaveAs),
                MenuItem::separator(),
                MenuItem::action("Languages & Tools…", gleipnir_settings_ui::OpenLanguages),
                MenuItem::action("Install Package…", gleipnir_settings_ui::InstallPackage),
            ],
            disabled: false,
        },
        Menu {
            name: "Navigate".into(),
            items: vec![
                MenuItem::action("Search Everywhere", gleipnir_search::SearchEverywhere),
                MenuItem::action("Go to File…", gleipnir_search::GoToFile),
                MenuItem::action("Go to Class…", gleipnir_search::GoToClass),
                MenuItem::action("Go to Symbol…", gleipnir_search::GoToSymbol),
                MenuItem::action("Find Action…", gleipnir_search::FindAction),
                MenuItem::action("Recent Files", gleipnir_search::RecentFiles),
                MenuItem::separator(),
                MenuItem::action("Back", gleipnir_workspace::NavigateBack),
                MenuItem::action("Forward", gleipnir_workspace::NavigateForward),
                MenuItem::separator(),
                MenuItem::action(
                    "Declaration or Usages",
                    gleipnir_code_nav::GoToDeclarationOrUsages,
                ),
                MenuItem::action("Implementation(s)", gleipnir_code_nav::GoToImplementation),
                MenuItem::action("Type Declaration", gleipnir_code_nav::GoToTypeDeclaration),
                MenuItem::action("File Structure", gleipnir_code_nav::FileStructure),
                MenuItem::action("Next Problem", gleipnir_editor::NextProblem),
                MenuItem::action("Previous Problem", gleipnir_editor::PreviousProblem),
            ],
            disabled: false,
        },
        Menu {
            name: "Code".into(),
            items: vec![
                MenuItem::action("Completion", gleipnir_editor::ShowCompletions),
                MenuItem::action("Quick Documentation", gleipnir_editor::ShowHover),
                MenuItem::action("Parameter Info", gleipnir_editor::ShowSignatureHelp),
                MenuItem::action("Show Intentions", gleipnir_code_nav::ShowIntentions),
                MenuItem::separator(),
                MenuItem::action("Find Usages", gleipnir_code_nav::FindUsages),
                MenuItem::action("Show Usages", gleipnir_code_nav::ShowUsages),
                MenuItem::action("Rename…", gleipnir_code_nav::Rename),
                MenuItem::action("Reformat Code", gleipnir_code_nav::Reformat),
                MenuItem::separator(),
                MenuItem::action(
                    "Restart Language Server",
                    gleipnir_code_nav::RestartLanguageServer,
                ),
            ],
            disabled: false,
        },
        Menu {
            name: "Git".into(),
            items: {
                use gleipnir_git_ui as g;
                vec![
                    MenuItem::action("Commit…", g::Commit),
                    MenuItem::action("Push…", g::Push),
                    MenuItem::action("Update Project…", g::UpdateProject),
                    MenuItem::separator(),
                    MenuItem::action("Show Diff", g::ShowDiff),
                    MenuItem::action("Rollback Lines", g::RollbackLines),
                    MenuItem::action("Annotate with Git Blame", g::ToggleBlame),
                    MenuItem::separator(),
                    MenuItem::action("Continue Rebase or Merge", g::ContinueOperation),
                    MenuItem::action("Abort Rebase or Merge", g::AbortOperation),
                    MenuItem::separator(),
                    MenuItem::action("Stash Changes…", g::StashChanges),
                    MenuItem::action("Unstash Changes…", g::UnstashChanges),
                    MenuItem::separator(),
                    MenuItem::action("Show Log", g::ShowLog),
                ]
            },
            disabled: false,
        },
        Menu {
            name: "Run".into(),
            items: {
                use gleipnir_debugger_ui as d;
                vec![
                    MenuItem::action("Run", d::Run),
                    MenuItem::action("Debug", d::Debug),
                    MenuItem::action("Run…", d::RunConfiguration),
                    MenuItem::action("Debug…", d::DebugConfiguration),
                    MenuItem::action("Run Context Configuration", d::RunFile),
                    MenuItem::action("Debug Context Configuration", d::DebugFile),
                    MenuItem::action("Rerun", d::Rerun),
                    MenuItem::action("Rerun Failed Tests", d::RerunFailedTests),
                    MenuItem::action("Stop", d::Stop),
                    MenuItem::separator(),
                    MenuItem::action("Edit Configuration…", d::EditConfiguration),
                    MenuItem::action("Attach to Process…", d::AttachToProcess),
                    MenuItem::separator(),
                    MenuItem::action("Step Over", d::StepOver),
                    MenuItem::action("Step Into", d::StepInto),
                    MenuItem::action("Step Out", d::StepOut),
                    MenuItem::action("Run to Cursor", d::RunToCursor),
                    MenuItem::action("Resume", d::Resume),
                    MenuItem::action("Pause", d::Pause),
                    MenuItem::action("Evaluate Expression…", d::EvaluateExpression),
                    MenuItem::separator(),
                    MenuItem::action("Toggle Breakpoint", d::ToggleBreakpoint),
                    MenuItem::action("View Breakpoints…", d::ViewBreakpoints),
                    MenuItem::action("Remove All Breakpoints", d::RemoveAllBreakpoints),
                ]
            },
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Project", gleipnir_project_panel::Toggle),
                MenuItem::action("Problems", gleipnir_code_nav::ShowProblems),
                MenuItem::action("Run", gleipnir_debugger_ui::ShowRunPanel),
                MenuItem::action("Debug", gleipnir_debugger_ui::ShowDebugPanel),
                MenuItem::action("Terminal", gleipnir_terminal::ToggleTerminal),
                MenuItem::action("New Terminal Tab", gleipnir_terminal::NewTerminal),
                MenuItem::action("Agents", gleipnir_terminal::ToggleAgents),
                MenuItem::action("Claude Code", gleipnir_terminal::OpenClaudeCode),
                MenuItem::action("Codex", gleipnir_terminal::OpenCodex),
                MenuItem::separator(),
                MenuItem::action("Split Right", SplitRight),
                MenuItem::action("Split Down", SplitDown),
            ],
            disabled: false,
        },
    ];
    // Elsewhere there's no menu bar with the app's own menu, and the title bar shows these, so
    // its items go to the end of File, as IntelliJ has them there.
    if !cfg!(target_os = "macos") {
        menus.remove(0);
        if let Some(file) = menus.iter_mut().find(|m| m.name == "File") {
            file.items.extend([
                MenuItem::separator(),
                MenuItem::action("Settings…", gleipnir_settings_ui::OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Exit", Quit),
            ]);
        }
    }
    cx.set_menus(menus);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_comes_after_the_file_or_in_its_own_arguments() {
        let parse = |args: &[&str]| {
            let target = parse_arguments(args.iter().map(std::ffi::OsString::from));
            let name = target
                .file
                .as_ref()
                .and_then(|f| f.file_name())
                .map(|n| n.to_string_lossy().into_owned());
            (name, target.line, target.column)
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            parse(&["/nowhere/Player.cs:12"]),
            (some("Player.cs"), Some(12), None)
        );
        assert_eq!(
            parse(&["/nowhere/Player.cs:12:4"]),
            (some("Player.cs"), Some(12), Some(4))
        );
        assert_eq!(
            parse(&["/nowhere/Player.cs", "--line", "7", "--column", "2"]),
            (some("Player.cs"), Some(7), Some(2))
        );
        assert_eq!(
            parse(&["/nowhere/Player.cs"]),
            (some("Player.cs"), None, None)
        );
    }
}
