//! Writing a Unity project's solution, which C#'s language server reads to see more than the file
//! that's open. Unity writes it for code editors it knows, through their packages; for a project
//! with none, Gleipnir runs the project's Unity in batch mode with a package's writer: Gleipnir's
//! own Unity package if the project has it, or else Rider's, which Unity's templates include.

use gleipnir_index::unity;
use gleipnir_workspace::Workspace;
use gpui::{AppContext as _, Context, PromptLevel, Window};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Projects already offered a solution this session, so the offer comes once per project.
#[derive(Default)]
struct Offered(HashSet<PathBuf>);

impl gpui::Global for Offered {}

/// What would run Unity to write the solution, or why it can't.
fn writer_command(root: &Path) -> Result<Command, String> {
    let version = unity::editor_version(root)
        .ok_or("ProjectSettings/ProjectVersion.txt doesn't say which Unity the project uses")?;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let editor = unity::find_editor(&version, &home)
        .ok_or_else(|| format!("Unity {version} isn't installed where Unity Hub puts it"))?;
    let method = unity::solution_writer(root).ok_or(
        "the project has neither Gleipnir's Unity package nor the Rider Editor package to write it",
    )?;
    let mut command = Command::new(editor);
    command
        .args(["-batchmode", "-nographics", "-quit", "-projectPath"])
        .arg(root)
        .args(["-executeMethod", method, "-logFile", "-"]);
    Ok(command)
}

/// Unity's reason for failing, from its log: the line that names the problem, if one does.
fn unity_failure(log: &str) -> String {
    const SIGNS: &[&str] = &[
        "another Unity instance is running",
        "Multiple Unity instances",
        "error CS",
        "executeMethod",
        "No valid Unity Editor license",
        "Aborting batchmode",
    ];
    log.lines()
        .find(|line| SIGNS.iter().any(|sign| line.contains(sign)))
        .map(|line| line.trim().to_string())
        .unwrap_or_else(|| "Unity stopped without writing it".to_string())
}

/// Writes the solution, then has C#'s language server load it.
pub fn write_project_files(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(root) = workspace.root().map(PathBuf::from) else {
        return;
    };
    if !unity::is_unity_project(&root) {
        workspace.show_error("This isn't a Unity project", cx);
        return;
    }
    let mut command = match writer_command(&root) {
        Ok(command) => command,
        Err(reason) => {
            workspace.show_error(format!("Can't write the Unity project files: {reason}"), cx);
            return;
        }
    };
    workspace.show_message("Unity is writing the project files…", cx);
    let run = cx.background_spawn(async move {
        let output = command
            .output()
            .map_err(|e| format!("Unity couldn't start: {e}"))?;
        if unity::has_solution(&root) {
            Ok(())
        } else {
            Err(unity_failure(&String::from_utf8_lossy(&output.stdout)))
        }
    });
    cx.spawn(async move |this, cx| {
        let result = run.await;
        this.update(cx, |workspace, cx| match result {
            Ok(()) => {
                workspace.show_message("Wrote the Unity project files", cx);
                workspace
                    .language_servers()
                    .clone()
                    .update(cx, |servers, cx| servers.restart("csharp", cx));
            }
            Err(reason) => workspace.show_error(
                format!("Unity didn't write the project files: {reason}"),
                cx,
            ),
        })
        .ok();
    })
    .detach();
}

/// Offers, once a session, to write the solution when a C# file opens in a Unity project that has
/// none.
pub fn offer_project_files(
    workspace: &Workspace,
    path: &Path,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if path.extension().is_none_or(|e| e != "cs") {
        return;
    }
    let Some(root) = workspace
        .root()
        .map(PathBuf::from)
        .filter(|root| unity::is_unity_project(root) && !unity::has_solution(root))
    else {
        return;
    };
    if !cx.default_global::<Offered>().0.insert(root.clone()) {
        return;
    }
    let detail = match writer_command(&root) {
        Ok(_) => "C# only sees the open file until Unity writes the project's solution. Gleipnir \
                  can have Unity write it now, if Unity doesn't have the project open."
            .to_string(),
        Err(reason) => format!(
            "C# only sees the open file until Unity writes the project's solution, and Gleipnir \
             can't have it written: {reason}. See docs/UNITY.md."
        ),
    };
    let can_write = writer_command(&root).is_ok();
    let buttons: &[&str] = if can_write {
        &["Write Project Files", "Not Now"]
    } else {
        &["OK"]
    };
    let answer = window.prompt(
        PromptLevel::Info,
        "This Unity project has no solution",
        Some(&detail),
        buttons,
        cx,
    );
    cx.spawn(async move |this, cx| {
        if can_write && matches!(answer.await, Ok(0)) {
            this.update(cx, write_project_files).ok();
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unitys_own_reason_is_shown() {
        let log = "Loading\nIt looks like another Unity instance is running with this project open.\nExiting";
        assert_eq!(
            unity_failure(log),
            "It looks like another Unity instance is running with this project open."
        );
        assert_eq!(
            unity_failure("nothing useful"),
            "Unity stopped without writing it"
        );
    }

    #[test]
    fn a_project_without_a_writer_says_what_it_needs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("ProjectSettings")).unwrap();
        std::fs::write(
            root.join("ProjectSettings/ProjectVersion.txt"),
            "m_EditorVersion: 1.2.3f1\n",
        )
        .unwrap();
        let error = writer_command(root).unwrap_err();
        assert!(error.contains("Unity 1.2.3f1 isn't installed"), "{error}");
    }
}
