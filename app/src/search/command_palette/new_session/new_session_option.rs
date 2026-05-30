use crate::server::telemetry::AddTabWithShellSource;
use crate::terminal::available_shells::AvailableShell;
use crate::terminal::view::TerminalAction;
use crate::WorkspaceAction;
use std::borrow::Cow;
use std::fmt;
use warpui::Action;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NewSessionOptionId(pub(crate) String);
impl NewSessionOptionId {
    #[cfg_attr(not(feature = "local_tty"), allow(dead_code))]
    pub(super) fn new(s: String) -> Self {
        Self(s)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Direction {
    Down,
    Right,
    Up,
    Left,
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            match self {
                Direction::Down => "Down",
                Direction::Right => "Right",
                Direction::Up => "Up",
                Direction::Left => "Left",
            }
        )
    }
}

/// Lightweight reference to a Claude profile, carried by command-palette
/// entries so we can show the profile name in the description without
/// re-querying the manager. The full profile is looked up by `id` when the
/// action is dispatched.
#[derive(Clone, Debug)]
pub(super) struct ClaudeProfileRef {
    pub id: i32,
    pub name: String,
}

#[derive(Debug)]
pub(super) enum NewSessionConfig {
    NewTab(AvailableShell, Option<ClaudeProfileRef>),
    NewWindow(AvailableShell, Option<ClaudeProfileRef>),
    Split(Direction, AvailableShell, Option<ClaudeProfileRef>),
}

impl NewSessionConfig {
    fn shell(&self) -> &AvailableShell {
        match self {
            NewSessionConfig::NewTab(shell, _) => shell,
            NewSessionConfig::NewWindow(shell, _) => shell,
            NewSessionConfig::Split(_, shell, _) => shell,
        }
    }

    fn claude_profile(&self) -> Option<&ClaudeProfileRef> {
        match self {
            NewSessionConfig::NewTab(_, profile) => profile.as_ref(),
            NewSessionConfig::NewWindow(_, profile) => profile.as_ref(),
            NewSessionConfig::Split(_, _, profile) => profile.as_ref(),
        }
    }
}

#[derive(Debug)]
/// An option for creating a new terminal session
///
/// Contains configuration information like:
/// - which shell to use
/// - how to display the option in the command palette
pub struct NewSessionOption {
    id: NewSessionOptionId,
    description: String,
    config: NewSessionConfig,
}

impl NewSessionOption {
    pub fn id(&self) -> &NewSessionOptionId {
        &self.id
    }

    /// Returns the description (a.k.a. the top line in the command palette entry)
    pub fn description(&self) -> &str {
        self.description.as_str()
    }
}

impl NewSessionOption {
    pub(super) fn new(id: NewSessionOptionId, config: NewSessionConfig) -> Self {
        let base = match &config {
            NewSessionConfig::NewTab(shell, _) => {
                format!("Create New Tab: {}", shell.short_name())
            }
            NewSessionConfig::NewWindow(shell, _) => {
                format!("Create New Window: {}", shell.short_name())
            }
            NewSessionConfig::Split(direction, shell, _) => {
                format!("Split Pane {direction}: {}", shell.short_name())
            }
        };
        let description = match config.claude_profile() {
            Some(profile) => format!("{base} (Claude profile: {name})", name = profile.name),
            None => base,
        };
        Self {
            id,
            description,
            config,
        }
    }

    /// Returns an action that should be triggered if this entry is accepted
    pub fn action(&self) -> Box<dyn Action> {
        match &self.config {
            NewSessionConfig::NewTab(shell, profile) => {
                Box::new(WorkspaceAction::AddTabWithShell {
                    shell: shell.clone(),
                    source: AddTabWithShellSource::CommandPalette,
                    claude_profile_id: profile.as_ref().map(|p| p.id),
                })
            }
            NewSessionConfig::NewWindow(shell, profile) => {
                Box::new(WorkspaceAction::AddWindowWithShell {
                    shell: shell.clone(),
                    claude_profile_id: profile.as_ref().map(|p| p.id),
                })
            }
            NewSessionConfig::Split(Direction::Down, shell, profile) => Box::new(
                TerminalAction::SplitDown(Some(shell.clone()), profile.as_ref().map(|p| p.id)),
            ),
            NewSessionConfig::Split(Direction::Up, shell, profile) => Box::new(
                TerminalAction::SplitUp(Some(shell.clone()), profile.as_ref().map(|p| p.id)),
            ),
            NewSessionConfig::Split(Direction::Right, shell, profile) => Box::new(
                TerminalAction::SplitRight(Some(shell.clone()), profile.as_ref().map(|p| p.id)),
            ),
            NewSessionConfig::Split(Direction::Left, shell, profile) => Box::new(
                TerminalAction::SplitLeft(Some(shell.clone()), profile.as_ref().map(|p| p.id)),
            ),
        }
    }

    /// Returns the details (a.k.a. the second line in the command palette entry)
    pub fn details(&self) -> Cow<'_, str> {
        self.config.shell().details()
    }
}
