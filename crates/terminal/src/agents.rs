//! Coding agents, run in terminal tabs: each the person's own installed command-line tool,
//! started in the project folder and signed in however it signs in, with nothing of Gleipnir's
//! between it and its service. Gleipnir only finds the tool, and lets other parts of the IDE add
//! to how it starts, as the MCP server that gives an agent the IDE's tools does.

use crate::session::Launch;
use gleipnir_workspace::Workspace;
use gpui::{App, Global};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

/// An agent Gleipnir knows how to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Agent {
    /// Stable, for settings and the MCP server's setup to refer to.
    pub id: &'static str,
    pub name: &'static str,
    /// The command it's run as, looked for on the login shell's `PATH`.
    pub command: &'static str,
    /// How its makers say to install it, shown when it isn't there. Gleipnir doesn't run it.
    pub install: &'static str,
    /// The flags that start a session with an id Gleipnir chose, and resume that session, for
    /// an agent that has them, so its tab comes back when Gleipnir starts again.
    pub sessions: Option<SessionFlags>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionFlags {
    pub start: &'static str,
    pub resume: &'static str,
}

/// Which conversation an agent's tab holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentSession<'a> {
    /// A new one, under this id.
    New(&'a str),
    /// The one with this id, from before; or a new one under it, if the agent never saved it, as
    /// when nothing was asked in it.
    Resume(&'a str),
}

/// An id for a new session, for an agent that can be given one: a random UUID, as Claude Code
/// wants.
pub fn new_session_id(agent: &Agent) -> Option<String> {
    agent.sessions?;
    let mut bytes = [0u8; 16];
    let random = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes));
    if random.is_err() {
        // Unique enough: the time and the process, mixed.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let mixed = nanos ^ (u128::from(std::process::id()) << 64);
        bytes = mixed.to_le_bytes();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

pub const CLAUDE_CODE: Agent = Agent {
    id: "claude-code",
    name: "Claude Code",
    command: "claude",
    install: "curl -fsSL https://claude.ai/install.sh | bash",
    sessions: Some(SessionFlags {
        start: "--session-id",
        resume: "--resume",
    }),
};

pub const CODEX: Agent = Agent {
    id: "codex",
    name: "Codex",
    command: "codex",
    install: "npm install -g @openai/codex",
    // Codex chooses its own session ids, so there's no knowing which to resume.
    sessions: None,
};

pub const AGENTS: [Agent; 2] = [CLAUDE_CODE, CODEX];

/// What another part of the IDE adds when an agent starts: arguments, and environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentSetup {
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
}

type SetupFn = Rc<dyn Fn(&Agent, &Workspace, &App) -> AgentSetup>;

/// The ways the IDE adds to agents' starts, in the order they were added.
#[derive(Default, Clone)]
pub struct AgentSetups(Vec<SetupFn>);

impl Global for AgentSetups {}

/// Lets a part of the IDE add arguments and environment to every agent started from now on.
pub fn add_agent_setup(
    cx: &mut App,
    setup: impl Fn(&Agent, &Workspace, &App) -> AgentSetup + 'static,
) {
    cx.default_global::<AgentSetups>().0.push(Rc::new(setup));
}

/// How to start an agent in a workspace: through the person's own shell, as an interactive login
/// shell, so it's started as typing its name would start it, with their `PATH`, and through any
/// function or alias they've wrapped it in, such as one choosing an account per folder. Where it
/// isn't installed, the tab says how to install it instead.
pub fn agent_launch(
    agent: &Agent,
    workspace: &Workspace,
    session: Option<AgentSession>,
    cx: &App,
) -> Launch {
    let user = gleipnir_packages::env::user_env();
    let cwd = workspace
        .root()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| user.get("HOME").unwrap_or("/").into());
    let mut args = Vec::new();
    let mut env: HashMap<String, String> = HashMap::new();
    if let Some(setups) = cx.try_global::<AgentSetups>() {
        for setup in &setups.0 {
            let added = setup(agent, workspace, cx);
            args.extend(added.args);
            env.extend(added.env);
        }
    }
    let shell = user.get("SHELL").unwrap_or("/bin/zsh").to_string();
    launch_in_shell(agent, &shell, cwd, args, env, session, |command| {
        user.which(command)
    })
}

/// An agent's start through `shell`, with `args` after its own name and `env` added.
fn launch_in_shell(
    agent: &Agent,
    shell: &str,
    cwd: std::path::PathBuf,
    mut args: Vec<String>,
    mut env: HashMap<String, String>,
    session: Option<AgentSession>,
    which: impl Fn(&str) -> Option<std::path::PathBuf>,
) -> Launch {
    env.insert("GLEIPNIR_AGENT_NOTE".into(), missing_note(agent));
    let session = agent.sessions.zip(session);
    let posix = matches!(
        Path::new(shell).file_name().and_then(|n| n.to_str()),
        Some("zsh" | "bash" | "sh" | "dash" | "ksh")
    );
    let program = if posix {
        // `$0` is the command, and `$@` what the IDE adds, passed through untouched. Gleipnir
        // itself may have been started from an agent's session, whose markers would make this
        // one think it's that session's child.
        //
        // A session is started under its id, or resumed. Resuming one the agent never saved
        // fails at once, so then it's started afresh under the same id; a failure after a while
        // is the session's own end.
        if let Some((flags, session)) = session {
            let (id, resume) = match session {
                AgentSession::New(id) => (id, None),
                AgentSession::Resume(id) => (id, Some(flags.resume)),
            };
            env.insert("GLEIPNIR_AGENT_SESSION".into(), id.into());
            env.insert("GLEIPNIR_AGENT_START".into(), flags.start.into());
            if let Some(resume) = resume {
                env.insert("GLEIPNIR_AGENT_RESUME".into(), resume.into());
            }
        }
        let script = "unset CLAUDECODE CLAUDE_CODE_ENTRYPOINT CLAUDE_CODE_CHILD_SESSION \
                      CLAUDE_CODE_SSE_PORT; \
                      id=$GLEIPNIR_AGENT_SESSION; start=$GLEIPNIR_AGENT_START; \
                      resume=$GLEIPNIR_AGENT_RESUME; \
                      unset GLEIPNIR_AGENT_SESSION GLEIPNIR_AGENT_START GLEIPNIR_AGENT_RESUME; \
                      if ! command -v \"$0\" >/dev/null 2>&1; then \
                      printf '%s' \"$GLEIPNIR_AGENT_NOTE\"; sleep 0.2; \
                      elif [ -z \"$id\" ]; then \"$0\" \"$@\"; \
                      elif [ -n \"$resume\" ]; then \
                      began=$(date +%s); \"$0\" \"$resume\" \"$id\" \"$@\"; code=$?; \
                      if [ $code -ne 0 ] && [ $(( $(date +%s) - began )) -lt 5 ]; then \
                      printf '\\033[2J\\033[H'; \"$0\" \"$start\" \"$id\" \"$@\"; \
                      else exit $code; fi; \
                      else \"$0\" \"$start\" \"$id\" \"$@\"; fi";
        let mut shell_args = vec![
            "-l".to_string(),
            "-i".to_string(),
            "-c".to_string(),
            script.to_string(),
            agent.command.to_string(),
        ];
        shell_args.extend(args);
        (shell.to_string(), shell_args)
    } else {
        // A shell that isn't sh-like, as fish: the tool itself, found on its PATH, resuming
        // without a fallback.
        if let Some((flags, session)) = session {
            let (flag, id) = match session {
                AgentSession::New(id) => (flags.start, id),
                AgentSession::Resume(id) => (flags.resume, id),
            };
            args.splice(0..0, [flag.to_string(), id.to_string()]);
        }
        match which(agent.command) {
            Some(binary) => (binary.to_string_lossy().into_owned(), args),
            None => (
                "/bin/sh".into(),
                vec![
                    "-c".into(),
                    "printf '%s' \"$GLEIPNIR_AGENT_NOTE\"; sleep 0.2".into(),
                ],
            ),
        }
    };
    Launch {
        program: Some(program),
        cwd,
        env,
        title: agent.name.into(),
    }
}

/// What the tab says when the agent isn't installed. The shell that prints it waits a moment
/// before it ends: on Linux, output still unread when a program ends can be lost, and the note
/// came out cut short after its first line.
fn missing_note(agent: &Agent) -> String {
    format!(
        "{name} isn't installed, or isn't on your shell's PATH.\r\n\r\n\
         To install it, as its makers say, run this in a terminal tab (Alt+F12):\r\n\r\n    \
         {install}\r\n\r\n\
         Then open {name} again. It signs in on its own the first time.\r\n",
        name = agent.name,
        install = agent.install,
    )
}

#[cfg(test)]
pub(crate) fn test_launch(agent: &Agent, args: &[&str], session: Option<AgentSession>) -> Launch {
    launch_in_shell(
        agent,
        "/bin/bash",
        std::env::temp_dir(),
        args.iter().map(|a| a.to_string()).collect(),
        HashMap::new(),
        session,
        |_| None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_ids_are_random_uuids_for_agents_that_take_them() {
        let id = new_session_id(&CLAUDE_CODE).unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert_ne!(id, new_session_id(&CLAUDE_CODE).unwrap());
        assert_eq!(new_session_id(&CODEX), None);
    }

    #[test]
    fn the_note_says_how_to_install_without_running_it() {
        let note = missing_note(&CLAUDE_CODE);
        assert!(note.contains("curl -fsSL https://claude.ai/install.sh | bash"));
        assert!(note.contains("Claude Code isn't installed"));
    }
}
