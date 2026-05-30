//! Settings page for managing Claude Code profiles.
//!
//! Each Claude profile is a sandboxed `.claude/` directory used by the
//! `claude` CLI; this page lets the user list, create, edit, re-sync, and
//! delete those profiles. The actual sandbox lifecycle lives in the
//! `claude_profiles` module — this page is a thin UI on top of
//! [`ClaudeProfilesManager`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use warpui::{
    elements::{
        Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisAlignment,
        MainAxisSize, MouseStateHandle, ParentElement,
    },
    platform::Cursor,
    prelude::ChildView,
    ui_components::{
        button::ButtonVariant,
        components::{UiComponent, UiComponentStyles},
    },
    AppContext, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle,
};

use crate::{
    appearance::Appearance,
    claude_profiles::{ClaudeProfile, ClaudeProfilesEvent, ClaudeProfilesManager},
    editor::{EditorView, PropagateAndNoOpNavigationKeys, SingleLineEditorOptions, TextOptions},
};

use super::{
    editor_text_colors,
    settings_page::{
        MatchData, PageType, SettingsPageEvent, SettingsPageMeta, SettingsPageViewHandle,
        SettingsWidget,
    },
    SettingsSection,
};

const PAGE_TITLE_TEXT: &str = "Claude Profiles";
const PAGE_DESCRIPTION_TEXT: &str = "Sandboxed Claude Code profiles. Each profile has its own \
    .claude/ directory so credentials and settings stay isolated across accounts, while \
    sessions/projects/plans/tasks/history are shared back to the real ~/.claude/.";

const CARD_PADDING: f32 = 12.;
const CARD_SPACING: f32 = 10.;
const SECTION_SPACING: f32 = 14.;
const HEADER_FONT_SIZE: f32 = 18.;
const SUBHEADER_FONT_SIZE: f32 = 14.;
const BODY_FONT_SIZE: f32 = 12.;

/// Which sub-page of the Claude Profiles settings view is currently visible.
#[derive(Debug, Default, Clone)]
pub enum ClaudeProfilesPage {
    #[default]
    List,
    /// Create a new profile.
    Create,
    /// Edit an existing profile by id.
    Edit { id: i32 },
}

/// Per-profile mouse-state handles for the list rendering. Recreated when the
/// profile list changes so we always have a fresh handle for every profile id.
#[derive(Default)]
struct ProfileMouseStates {
    edit: MouseStateHandle,
    resync: MouseStateHandle,
    delete: MouseStateHandle,
    reveal: MouseStateHandle,
    confirm_delete_yes: MouseStateHandle,
    confirm_delete_no: MouseStateHandle,
    toggle_delete_sandbox: MouseStateHandle,
    /// When `Some(true)`, the inline delete-confirmation row is shown for
    /// this profile and toggling the sandbox-delete checkbox flips between
    /// `Some(false)` and `Some(true)`.
    delete_with_sandbox: Option<bool>,
}

/// Actions dispatched from inline buttons on the page.
#[derive(Debug, Clone)]
pub enum ClaudeProfilesPageAction {
    OpenCreate,
    OpenEdit(i32),
    Resync,
    RequestDelete(i32),
    ConfirmDelete {
        id: i32,
        delete_sandbox: bool,
    },
    CancelDelete(i32),
    ToggleDeleteSandbox(i32),
    RevealInExplorer(PathBuf),
    SaveForm,
    CancelForm,
    /// Toggle inclusion of a shared-path entry (keyed by the path itself so
    /// it survives re-renders that re-order the list).
    ToggleSharedPath(String),
    /// Append a new shared-path entry from the "Add path" input field.
    AddSharedPath,
    /// Append a new empty key/value row to the extra-env-vars editor.
    AddEnvVarRow,
    /// Remove the env-var row at the given index.
    RemoveEnvVarRow(usize),
}

/// One key/value row in the extra-env-vars editor.
struct EnvVarRow {
    key_editor: ViewHandle<EditorView>,
    value_editor: ViewHandle<EditorView>,
    remove_state: MouseStateHandle,
}

pub struct ClaudeProfilesPageView {
    page: PageType<Self>,
    current_page: ClaudeProfilesPage,
    /// Per-profile mouse-state and inline-delete state, keyed by profile id.
    profile_states: HashMap<i32, ProfileMouseStates>,
    /// Mouse state for the "New profile" button on the list view.
    new_button_state: MouseStateHandle,
    /// Mouse states for the form's Save/Cancel buttons.
    save_button_state: MouseStateHandle,
    cancel_button_state: MouseStateHandle,
    /// Editor view backing the form's "Name" field.
    name_editor: ViewHandle<EditorView>,
    /// Editor view backing the form's "Sandbox directory" field.
    /// Empty means "use the manager's default path".
    sandbox_editor: ViewHandle<EditorView>,
    /// `(relative_path, included)` pairs for the shared-paths checklist. The
    /// path is what lives under `.claude/` and (when `included`) is linked
    /// back to the real `~/.claude/`.
    shared_paths_state: Vec<(String, bool)>,
    /// Mouse-state handle per `shared_paths_state` row; kept in sync with the
    /// state vec so a single click area is reused across renders.
    shared_paths_button_states: Vec<MouseStateHandle>,
    /// Editor view backing the "Add path" input below the shared-paths list.
    new_shared_path_editor: ViewHandle<EditorView>,
    /// Mouse state for the "+ Add path" button below the shared-paths list.
    add_shared_path_button_state: MouseStateHandle,
    /// Key/value rows for the extra-env-vars editor.
    env_var_rows: Vec<EnvVarRow>,
    /// Mouse state for the "+ Add variable" button below the env-var list.
    add_env_button_state: MouseStateHandle,
    /// The profile being edited, if any. `None` means Create mode.
    editing_id: Option<i32>,
}

impl ClaudeProfilesPageView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        // Refresh the page whenever the manager mutates.
        ctx.subscribe_to_model(
            &ClaudeProfilesManager::handle(ctx),
            |this, _, event, ctx| match event {
                ClaudeProfilesEvent::Changed => {
                    this.sync_profile_states(ctx);
                    ctx.notify();
                }
            },
        );

        let name_editor = Self::create_single_line_editor("Profile name", ctx);
        let sandbox_editor =
            Self::create_single_line_editor("Sandbox directory (blank = auto)", ctx);
        let new_shared_path_editor =
            Self::create_single_line_editor("Add custom path (e.g. settings.json)", ctx);
        let defaults = ClaudeProfile::default_shared_paths();
        let shared_paths_button_states = (0..defaults.len())
            .map(|_| MouseStateHandle::default())
            .collect();
        let shared_paths_state = defaults.into_iter().map(|p| (p, true)).collect();

        let mut me = Self {
            page: PageType::new_monolith(
                ClaudeProfilesSettingsWidget::default(),
                Some(PAGE_TITLE_TEXT),
                true,
            ),
            current_page: ClaudeProfilesPage::default(),
            profile_states: HashMap::new(),
            new_button_state: MouseStateHandle::default(),
            save_button_state: MouseStateHandle::default(),
            cancel_button_state: MouseStateHandle::default(),
            name_editor,
            sandbox_editor,
            shared_paths_state,
            shared_paths_button_states,
            new_shared_path_editor,
            add_shared_path_button_state: MouseStateHandle::default(),
            env_var_rows: Vec::new(),
            add_env_button_state: MouseStateHandle::default(),
            editing_id: None,
        };
        me.sync_profile_states(ctx);
        me
    }

    /// Build a fresh `EnvVarRow` with empty key/value editors.
    fn make_env_var_row(ctx: &mut ViewContext<Self>) -> EnvVarRow {
        EnvVarRow {
            key_editor: Self::create_single_line_editor("KEY", ctx),
            value_editor: Self::create_single_line_editor("value", ctx),
            remove_state: MouseStateHandle::default(),
        }
    }

    /// Rebuild the shared-paths checklist for the Create view: every default
    /// path enabled, with one mouse-state per row.
    fn reset_shared_paths_to_defaults(&mut self) {
        let defaults = ClaudeProfile::default_shared_paths();
        self.shared_paths_button_states = (0..defaults.len())
            .map(|_| MouseStateHandle::default())
            .collect();
        self.shared_paths_state = defaults.into_iter().map(|p| (p, true)).collect();
    }

    /// Rebuild the shared-paths checklist for an existing profile: each
    /// default path appears as enabled iff it is present in `profile_paths`;
    /// any profile-specific paths not in the defaults are appended as
    /// enabled.
    fn rebuild_shared_paths_for_profile(&mut self, profile_paths: &[String]) {
        let defaults = ClaudeProfile::default_shared_paths();
        let mut state: Vec<(String, bool)> = defaults
            .iter()
            .map(|p| (p.clone(), profile_paths.iter().any(|q| q == p)))
            .collect();
        for path in profile_paths {
            if !defaults.iter().any(|d| d == path) {
                state.push((path.clone(), true));
            }
        }
        self.shared_paths_button_states = (0..state.len())
            .map(|_| MouseStateHandle::default())
            .collect();
        self.shared_paths_state = state;
    }

    /// Replace `env_var_rows` with one row per entry in `extra_env_vars`,
    /// pre-filling each row's editors.
    fn rebuild_env_var_rows(
        &mut self,
        extra_env_vars: &HashMap<String, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let mut rows: Vec<EnvVarRow> = Vec::with_capacity(extra_env_vars.len());
        for (k, v) in extra_env_vars {
            let row = Self::make_env_var_row(ctx);
            row.key_editor.update(ctx, |editor, ctx| {
                editor.set_buffer_text_ignoring_undo(k, ctx);
            });
            row.value_editor.update(ctx, |editor, ctx| {
                editor.set_buffer_text_ignoring_undo(v, ctx);
            });
            rows.push(row);
        }
        self.env_var_rows = rows;
    }

    fn create_single_line_editor(
        placeholder: &'static str,
        ctx: &mut ViewContext<Self>,
    ) -> ViewHandle<EditorView> {
        ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let options = SingleLineEditorOptions {
                text: TextOptions {
                    font_size_override: Some(appearance.ui_font_size()),
                    font_family_override: Some(appearance.ui_font_family()),
                    text_colors_override: Some(editor_text_colors(appearance)),
                    ..Default::default()
                },
                propagate_and_no_op_vertical_navigation_keys:
                    PropagateAndNoOpNavigationKeys::Always,
                ..Default::default()
            };
            let mut editor = EditorView::single_line(options, ctx);
            editor.set_placeholder_text(placeholder, ctx);
            editor
        })
    }

    /// Ensure every current profile has a `ProfileMouseStates` entry, and
    /// drop entries for profiles that no longer exist.
    fn sync_profile_states(&mut self, ctx: &mut ViewContext<Self>) {
        let profiles = ClaudeProfilesManager::as_ref(ctx).list();
        let live_ids: std::collections::HashSet<i32> = profiles.iter().map(|p| p.id).collect();
        self.profile_states.retain(|id, _| live_ids.contains(id));
        for profile in profiles {
            self.profile_states.entry(profile.id).or_default();
        }
    }

    fn switch_page(&mut self, page: ClaudeProfilesPage, ctx: &mut ViewContext<Self>) {
        self.current_page = page;
        match self.current_page {
            ClaudeProfilesPage::Create => {
                self.editing_id = None;
                self.name_editor.update(ctx, |editor, ctx| {
                    editor.clear_buffer_and_reset_undo_stack(ctx);
                });
                self.sandbox_editor.update(ctx, |editor, ctx| {
                    editor.clear_buffer_and_reset_undo_stack(ctx);
                });
                self.new_shared_path_editor.update(ctx, |editor, ctx| {
                    editor.clear_buffer_and_reset_undo_stack(ctx);
                });
                self.reset_shared_paths_to_defaults();
                self.env_var_rows.clear();
            }
            ClaudeProfilesPage::Edit { id } => {
                self.editing_id = Some(id);
                // Snapshot the profile so the long borrow of the manager
                // doesn't overlap with the editor `.update` calls below.
                let prefill = ClaudeProfilesManager::as_ref(ctx).get_by_id(id);
                let (name, sandbox_dir, shared_paths, extra_env_vars) = match prefill {
                    Some(p) => (
                        p.name.clone(),
                        p.sandbox_dir.to_string_lossy().into_owned(),
                        p.shared_paths.clone(),
                        p.extra_env_vars.clone(),
                    ),
                    None => (String::new(), String::new(), Vec::new(), HashMap::new()),
                };
                self.name_editor.update(ctx, |editor, ctx| {
                    editor.set_buffer_text_ignoring_undo(&name, ctx);
                });
                self.sandbox_editor.update(ctx, |editor, ctx| {
                    editor.set_buffer_text_ignoring_undo(&sandbox_dir, ctx);
                });
                self.new_shared_path_editor.update(ctx, |editor, ctx| {
                    editor.clear_buffer_and_reset_undo_stack(ctx);
                });
                self.rebuild_shared_paths_for_profile(&shared_paths);
                self.rebuild_env_var_rows(&extra_env_vars, ctx);
            }
            ClaudeProfilesPage::List => {
                self.editing_id = None;
            }
        }
        ctx.notify();
    }

    fn submit_form(&mut self, ctx: &mut ViewContext<Self>) {
        let name = self
            .name_editor
            .as_ref(ctx)
            .buffer_text(ctx)
            .trim()
            .to_string();
        if name.is_empty() {
            log::warn!("Claude profile name is required");
            return;
        }
        let editing_id = self.editing_id;

        // Sandbox-dir input: an empty/whitespace-only value means "let the
        // manager pick the default path"; anything else is taken verbatim.
        let sandbox_text = self
            .sandbox_editor
            .as_ref(ctx)
            .buffer_text(ctx)
            .trim()
            .to_string();
        let sandbox_override: Option<PathBuf> = if sandbox_text.is_empty() {
            None
        } else {
            Some(PathBuf::from(sandbox_text))
        };

        let shared_paths: Vec<String> = self
            .shared_paths_state
            .iter()
            .filter_map(|(p, enabled)| if *enabled { Some(p.clone()) } else { None })
            .collect();

        // Read each env-var row; skip rows with an empty key. Last-write-wins
        // on duplicate keys is acceptable.
        let mut extra_env_vars: HashMap<String, String> = HashMap::new();
        for row in &self.env_var_rows {
            let key = row
                .key_editor
                .as_ref(ctx)
                .buffer_text(ctx)
                .trim()
                .to_string();
            if key.is_empty() {
                continue;
            }
            let value = row
                .value_editor
                .as_ref(ctx)
                .buffer_text(ctx)
                .trim()
                .to_string();
            extra_env_vars.insert(key, value);
        }

        #[cfg(feature = "local_fs")]
        {
            ClaudeProfilesManager::handle(ctx).update(ctx, |manager, ctx| {
                let result = match editing_id {
                    Some(id) => {
                        // Preserve the existing sandbox_dir on edit if the
                        // input was left blank, so an empty Name field change
                        // doesn't accidentally relocate the sandbox.
                        let sandbox_dir = match sandbox_override.clone() {
                            Some(p) => p,
                            None => manager
                                .get_by_id(id)
                                .map(|p| p.sandbox_dir.clone())
                                .unwrap_or_else(|| {
                                    crate::claude_profiles::sandbox::default_sandbox_dir(&name)
                                }),
                        };
                        manager
                            .update(
                                id,
                                name.clone(),
                                sandbox_dir,
                                shared_paths,
                                extra_env_vars,
                                ctx,
                            )
                            .map(|_| ())
                    }
                    None => manager
                        .create(
                            name.clone(),
                            sandbox_override,
                            shared_paths,
                            extra_env_vars,
                            ctx,
                        )
                        .map(|_| ()),
                };
                if let Err(e) = result {
                    log::warn!("Could not save Claude profile '{name}': {e:?}");
                }
            });
        }
        #[cfg(not(feature = "local_fs"))]
        {
            let _ = (editing_id, sandbox_override, shared_paths, extra_env_vars);
            log::warn!("Claude profiles require the local_fs feature");
        }

        self.switch_page(ClaudeProfilesPage::List, ctx);
    }

    fn handle_resync(&self, ctx: &mut ViewContext<Self>) {
        ClaudeProfilesManager::handle(ctx).update(ctx, |manager, ctx| {
            manager.reload(ctx);
        });
    }

    fn handle_confirm_delete(
        &mut self,
        id: i32,
        delete_sandbox: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        #[cfg(feature = "local_fs")]
        {
            ClaudeProfilesManager::handle(ctx).update(ctx, |manager, ctx| {
                if let Err(e) = manager.delete(id, delete_sandbox, ctx) {
                    log::warn!("Could not delete Claude profile {id}: {e:?}");
                }
            });
        }
        #[cfg(not(feature = "local_fs"))]
        {
            let _ = delete_sandbox;
            log::warn!("Claude profiles require the local_fs feature");
        }
        if let Some(state) = self.profile_states.get_mut(&id) {
            state.delete_with_sandbox = None;
        }
        ctx.notify();
    }

    fn handle_reveal_in_explorer(&self, path: &std::path::Path) {
        #[cfg(target_os = "windows")]
        {
            if let Err(e) = std::process::Command::new("explorer").arg(path).spawn() {
                log::warn!("Could not reveal Claude profile sandbox in Explorer: {e:?}");
            }
        }
        #[cfg(target_os = "macos")]
        {
            if let Err(e) = std::process::Command::new("open").arg(path).spawn() {
                log::warn!("Could not reveal Claude profile sandbox in Finder: {e:?}");
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if let Err(e) = std::process::Command::new("xdg-open").arg(path).spawn() {
                log::warn!("Could not reveal Claude profile sandbox: {e:?}");
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
        {
            let _ = path;
            log::warn!("Reveal-in-explorer is not implemented for this platform");
        }
    }
}

impl Entity for ClaudeProfilesPageView {
    type Event = SettingsPageEvent;
}

impl View for ClaudeProfilesPageView {
    fn ui_name() -> &'static str {
        "ClaudeProfilesPageView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        self.page.render(self, app)
    }
}

impl TypedActionView for ClaudeProfilesPageView {
    type Action = ClaudeProfilesPageAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            ClaudeProfilesPageAction::OpenCreate => {
                self.switch_page(ClaudeProfilesPage::Create, ctx);
            }
            ClaudeProfilesPageAction::OpenEdit(id) => {
                self.switch_page(ClaudeProfilesPage::Edit { id: *id }, ctx);
            }
            ClaudeProfilesPageAction::Resync => {
                self.handle_resync(ctx);
            }
            ClaudeProfilesPageAction::RequestDelete(id) => {
                if let Some(state) = self.profile_states.get_mut(id) {
                    state.delete_with_sandbox = Some(false);
                }
                ctx.notify();
            }
            ClaudeProfilesPageAction::ConfirmDelete { id, delete_sandbox } => {
                self.handle_confirm_delete(*id, *delete_sandbox, ctx);
            }
            ClaudeProfilesPageAction::CancelDelete(id) => {
                if let Some(state) = self.profile_states.get_mut(id) {
                    state.delete_with_sandbox = None;
                }
                ctx.notify();
            }
            ClaudeProfilesPageAction::ToggleDeleteSandbox(id) => {
                if let Some(state) = self.profile_states.get_mut(id) {
                    state.delete_with_sandbox = Some(!state.delete_with_sandbox.unwrap_or(false));
                }
                ctx.notify();
            }
            ClaudeProfilesPageAction::RevealInExplorer(path) => {
                self.handle_reveal_in_explorer(path);
            }
            ClaudeProfilesPageAction::SaveForm => {
                self.submit_form(ctx);
            }
            ClaudeProfilesPageAction::CancelForm => {
                self.switch_page(ClaudeProfilesPage::List, ctx);
            }
            ClaudeProfilesPageAction::ToggleSharedPath(path) => {
                if let Some(entry) = self.shared_paths_state.iter_mut().find(|(p, _)| p == path) {
                    entry.1 = !entry.1;
                }
                ctx.notify();
            }
            ClaudeProfilesPageAction::AddSharedPath => {
                let text = self
                    .new_shared_path_editor
                    .as_ref(ctx)
                    .buffer_text(ctx)
                    .trim()
                    .to_string();
                if !text.is_empty() && !self.shared_paths_state.iter().any(|(p, _)| p == &text) {
                    self.shared_paths_state.push((text, true));
                    self.shared_paths_button_states
                        .push(MouseStateHandle::default());
                    self.new_shared_path_editor.update(ctx, |editor, ctx| {
                        editor.clear_buffer_and_reset_undo_stack(ctx);
                    });
                    ctx.notify();
                }
            }
            ClaudeProfilesPageAction::AddEnvVarRow => {
                let row = Self::make_env_var_row(ctx);
                self.env_var_rows.push(row);
                ctx.notify();
            }
            ClaudeProfilesPageAction::RemoveEnvVarRow(index) => {
                if *index < self.env_var_rows.len() {
                    self.env_var_rows.remove(*index);
                    ctx.notify();
                }
            }
        }
    }
}

impl SettingsPageMeta for ClaudeProfilesPageView {
    fn section() -> SettingsSection {
        SettingsSection::ClaudeProfiles
    }

    fn should_render(&self, _ctx: &AppContext) -> bool {
        true
    }

    fn update_filter(&mut self, query: &str, ctx: &mut ViewContext<Self>) -> MatchData {
        self.page.update_filter(query, ctx)
    }

    fn scroll_to_widget(&mut self, widget_id: &'static str) {
        self.page.scroll_to_widget(widget_id);
    }

    fn clear_highlighted_widget(&mut self) {
        self.page.clear_highlighted_widget();
    }
}

impl From<ViewHandle<ClaudeProfilesPageView>> for SettingsPageViewHandle {
    fn from(view_handle: ViewHandle<ClaudeProfilesPageView>) -> Self {
        SettingsPageViewHandle::ClaudeProfiles(view_handle)
    }
}

// ----- Widget that renders the page body -----------------------------------

#[derive(Default)]
struct ClaudeProfilesSettingsWidget;

impl SettingsWidget for ClaudeProfilesSettingsWidget {
    type View = ClaudeProfilesPageView;

    fn search_terms(&self) -> &str {
        "claude profiles sandbox anthropic api key"
    }

    fn render(
        &self,
        view: &Self::View,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        match &view.current_page {
            ClaudeProfilesPage::List => render_list(view, appearance, app),
            ClaudeProfilesPage::Create => render_form(view, appearance, None),
            ClaudeProfilesPage::Edit { id } => render_form(view, appearance, Some(*id)),
        }
    }
}

fn render_list(
    view: &ClaudeProfilesPageView,
    appearance: &Appearance,
    app: &AppContext,
) -> Box<dyn Element> {
    let profiles = ClaudeProfilesManager::as_ref(app).list();

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(SECTION_SPACING);

    column.add_child(
        appearance
            .ui_builder()
            .span(PAGE_DESCRIPTION_TEXT.to_string())
            .with_style(UiComponentStyles {
                font_size: Some(BODY_FONT_SIZE),
                ..Default::default()
            })
            .build()
            .finish(),
    );

    // Toolbar row: "+ New profile" button on the right.
    let new_button = appearance
        .ui_builder()
        .button(ButtonVariant::Accent, view.new_button_state.clone())
        .with_centered_text_label("+ New profile".to_string())
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(ClaudeProfilesPageAction::OpenCreate);
        })
        .finish();

    let toolbar = Flex::row()
        .with_main_axis_alignment(MainAxisAlignment::End)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(new_button)
        .finish();
    column.add_child(toolbar);

    if profiles.is_empty() {
        column.add_child(render_empty_state(appearance));
    } else {
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(CARD_SPACING);
        for profile in profiles {
            list.add_child(render_profile_card(view, &profile, appearance));
        }
        column.add_child(list.finish());
    }

    Container::new(column.finish())
        .with_uniform_padding(8.)
        .finish()
}

fn render_empty_state(appearance: &Appearance) -> Box<dyn Element> {
    appearance
        .ui_builder()
        .span("No Claude profiles yet. Click \"+ New profile\" to create one.".to_string())
        .with_style(UiComponentStyles {
            font_size: Some(BODY_FONT_SIZE),
            ..Default::default()
        })
        .build()
        .finish()
}

fn render_profile_card(
    view: &ClaudeProfilesPageView,
    profile: &Arc<ClaudeProfile>,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let state = view.profile_states.get(&profile.id);
    let theme = appearance.theme();

    // Header: name (left) | action buttons (right).
    let name_text = appearance
        .ui_builder()
        .span(profile.name.clone())
        .with_style(UiComponentStyles {
            font_size: Some(SUBHEADER_FONT_SIZE),
            ..Default::default()
        })
        .build()
        .finish();

    let sandbox_path_text = appearance
        .ui_builder()
        .span(format!("Sandbox: {}", profile.sandbox_dir.display()))
        .with_style(UiComponentStyles {
            font_size: Some(BODY_FONT_SIZE),
            ..Default::default()
        })
        .build()
        .finish();

    let mut left_column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(4.)
        .with_child(name_text)
        .with_child(sandbox_path_text);

    if !profile.shared_paths.is_empty() {
        let shared = format!("Shared: {}", profile.shared_paths.join(", "));
        left_column.add_child(
            appearance
                .ui_builder()
                .span(shared)
                .with_style(UiComponentStyles {
                    font_size: Some(BODY_FONT_SIZE),
                    ..Default::default()
                })
                .build()
                .finish(),
        );
    }
    if !profile.extra_env_vars.is_empty() {
        let env_str = profile
            .extra_env_vars
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        left_column.add_child(
            appearance
                .ui_builder()
                .span(format!("Env: {env_str}"))
                .with_style(UiComponentStyles {
                    font_size: Some(BODY_FONT_SIZE),
                    ..Default::default()
                })
                .build()
                .finish(),
        );
    }

    // Right-side action buttons.
    let mut buttons = Flex::row()
        .with_main_axis_alignment(MainAxisAlignment::End)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.);

    if let Some(state) = state {
        let id = profile.id;
        let sandbox = profile.sandbox_dir.clone();
        let reveal_button = appearance
            .ui_builder()
            .button(ButtonVariant::Text, state.reveal.clone())
            .with_centered_text_label("Reveal".to_string())
            .build()
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(ClaudeProfilesPageAction::RevealInExplorer(
                    sandbox.clone(),
                ));
            })
            .finish();
        buttons.add_child(reveal_button);

        let edit_button = appearance
            .ui_builder()
            .button(ButtonVariant::Text, state.edit.clone())
            .with_centered_text_label("Edit".to_string())
            .build()
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(ClaudeProfilesPageAction::OpenEdit(id));
            })
            .finish();
        buttons.add_child(edit_button);

        let resync_button = appearance
            .ui_builder()
            .button(ButtonVariant::Text, state.resync.clone())
            .with_centered_text_label("Re-sync".to_string())
            .build()
            .on_click(|ctx, _, _| {
                ctx.dispatch_typed_action(ClaudeProfilesPageAction::Resync);
            })
            .finish();
        buttons.add_child(resync_button);

        let delete_button = appearance
            .ui_builder()
            .button(ButtonVariant::Text, state.delete.clone())
            .with_centered_text_label("Delete".to_string())
            .build()
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(ClaudeProfilesPageAction::RequestDelete(id));
            })
            .finish();
        buttons.add_child(delete_button);
    }

    let header_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(12.)
        .with_child(Expanded::new(1., left_column.finish()).finish())
        .with_child(buttons.finish())
        .finish();

    let mut card_col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.)
        .with_child(header_row);

    // Inline delete confirmation row (shown only when a delete was requested).
    if let Some(state) = state {
        if let Some(delete_with_sandbox) = state.delete_with_sandbox {
            card_col.add_child(render_delete_confirmation(
                profile.id,
                delete_with_sandbox,
                state,
                appearance,
            ));
        }
    }

    let card_background = theme.surface_1();
    Container::new(card_col.finish())
        .with_uniform_padding(CARD_PADDING)
        .with_background(card_background)
        .finish()
}

fn render_delete_confirmation(
    id: i32,
    delete_with_sandbox: bool,
    state: &ProfileMouseStates,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let message = appearance
        .ui_builder()
        .span(format!(
            "Delete this profile? {}",
            if delete_with_sandbox {
                "Sandbox directory WILL be removed."
            } else {
                "Sandbox directory will be kept on disk."
            }
        ))
        .with_style(UiComponentStyles {
            font_size: Some(BODY_FONT_SIZE),
            ..Default::default()
        })
        .build()
        .finish();

    let toggle_checkbox = appearance
        .ui_builder()
        .checkbox(state.toggle_delete_sandbox.clone(), Some(12.))
        .check(delete_with_sandbox)
        .build()
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(ClaudeProfilesPageAction::ToggleDeleteSandbox(id));
        })
        .finish();
    let toggle_label = appearance
        .ui_builder()
        .span("Also delete sandbox dir".to_string())
        .with_style(UiComponentStyles {
            font_size: Some(BODY_FONT_SIZE),
            ..Default::default()
        })
        .build()
        .finish();
    let toggle_row = Flex::row()
        .with_spacing(6.)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(toggle_checkbox)
        .with_child(toggle_label)
        .finish();

    let cancel_button = appearance
        .ui_builder()
        .button(ButtonVariant::Text, state.confirm_delete_no.clone())
        .with_centered_text_label("Cancel".to_string())
        .build()
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(ClaudeProfilesPageAction::CancelDelete(id));
        })
        .finish();

    let confirm_button = appearance
        .ui_builder()
        .button(ButtonVariant::Accent, state.confirm_delete_yes.clone())
        .with_centered_text_label("Confirm delete".to_string())
        .build()
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(ClaudeProfilesPageAction::ConfirmDelete {
                id,
                delete_sandbox: delete_with_sandbox,
            });
        })
        .finish();

    let buttons = Flex::row()
        .with_main_axis_alignment(MainAxisAlignment::End)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.)
        .with_child(toggle_row)
        .with_child(cancel_button)
        .with_child(confirm_button)
        .finish();

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.)
        .with_child(message)
        .with_child(buttons)
        .finish()
}

fn render_form(
    view: &ClaudeProfilesPageView,
    appearance: &Appearance,
    editing_id: Option<i32>,
) -> Box<dyn Element> {
    let title_text = match editing_id {
        Some(_) => "Edit Claude profile",
        None => "New Claude profile",
    };

    let title = appearance
        .ui_builder()
        .span(title_text.to_string())
        .with_style(UiComponentStyles {
            font_size: Some(HEADER_FONT_SIZE),
            ..Default::default()
        })
        .build()
        .finish();

    let name_label = appearance
        .ui_builder()
        .span("Name (slug-friendly, must be unique)".to_string())
        .with_style(UiComponentStyles {
            font_size: Some(BODY_FONT_SIZE),
            ..Default::default()
        })
        .build()
        .finish();

    let name_input = ChildView::new(&view.name_editor).finish();

    let sandbox_label = make_form_label(appearance, "Sandbox directory (leave blank for default)");
    let sandbox_input = ChildView::new(&view.sandbox_editor).finish();

    let shared_paths_label = make_form_label(
        appearance,
        "Shared with real ~/.claude/ (sessions remain reachable across profiles):",
    );
    let shared_paths_list = render_shared_paths_list(view, appearance);

    let env_label = make_form_label(
        appearance,
        "Extra environment variables (e.g. ANTHROPIC_API_KEY)",
    );
    let env_list = render_env_var_list(view, appearance);

    let save_button = appearance
        .ui_builder()
        .button(ButtonVariant::Accent, view.save_button_state.clone())
        .with_centered_text_label("Save".to_string())
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(ClaudeProfilesPageAction::SaveForm);
        })
        .finish();

    let cancel_button = appearance
        .ui_builder()
        .button(ButtonVariant::Text, view.cancel_button_state.clone())
        .with_centered_text_label("Cancel".to_string())
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(ClaudeProfilesPageAction::CancelForm);
        })
        .finish();

    let buttons_row = Flex::row()
        .with_main_axis_alignment(MainAxisAlignment::End)
        .with_spacing(8.)
        .with_child(cancel_button)
        .with_child(save_button)
        .finish();

    let column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(SECTION_SPACING)
        .with_child(title)
        .with_child(name_label)
        .with_child(name_input)
        .with_child(sandbox_label)
        .with_child(sandbox_input)
        .with_child(shared_paths_label)
        .with_child(shared_paths_list)
        .with_child(env_label)
        .with_child(env_list)
        .with_child(buttons_row)
        // Spacer to push content up when the page is tall.
        .with_child(Empty::new().finish())
        .finish();

    Container::new(column).with_uniform_padding(8.).finish()
}

/// Convenience for the small body-sized label spans used by the form.
fn make_form_label(appearance: &Appearance, text: &str) -> Box<dyn Element> {
    appearance
        .ui_builder()
        .span(text.to_string())
        .with_style(UiComponentStyles {
            font_size: Some(BODY_FONT_SIZE),
            ..Default::default()
        })
        .build()
        .finish()
}

/// Renders the shared-paths checklist: one checkbox + label per
/// `(path, enabled)` pair. Toggling a row dispatches
/// `ClaudeProfilesPageAction::ToggleSharedPath`. Below the list, an input +
/// "+ Add path" button lets the user append custom paths beyond the defaults.
fn render_shared_paths_list(
    view: &ClaudeProfilesPageView,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.);

    if view.shared_paths_state.is_empty() {
        column.add_child(
            appearance
                .ui_builder()
                .span("(no shared paths)".to_string())
                .with_style(UiComponentStyles {
                    font_size: Some(BODY_FONT_SIZE),
                    ..Default::default()
                })
                .build()
                .finish(),
        );
    } else {
        for (i, (path, enabled)) in view.shared_paths_state.iter().enumerate() {
            let button_state = view
                .shared_paths_button_states
                .get(i)
                .cloned()
                .unwrap_or_default();
            let path_for_action = path.clone();
            let checkbox = appearance
                .ui_builder()
                .checkbox(button_state, Some(12.))
                .check(*enabled)
                .build()
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(ClaudeProfilesPageAction::ToggleSharedPath(
                        path_for_action.clone(),
                    ));
                })
                .finish();
            let label = appearance
                .ui_builder()
                .span(path.clone())
                .with_style(UiComponentStyles {
                    font_size: Some(BODY_FONT_SIZE),
                    ..Default::default()
                })
                .build()
                .finish();
            let row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.)
                .with_child(checkbox)
                .with_child(label)
                .finish();
            column.add_child(row);
        }
    }

    let add_input =
        Expanded::new(1., ChildView::new(&view.new_shared_path_editor).finish()).finish();
    let add_button = appearance
        .ui_builder()
        .button(
            ButtonVariant::Text,
            view.add_shared_path_button_state.clone(),
        )
        .with_centered_text_label("+ Add path".to_string())
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(ClaudeProfilesPageAction::AddSharedPath);
        })
        .finish();
    let add_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.)
        .with_child(add_input)
        .with_child(add_button)
        .finish();
    column.add_child(add_row);

    column.finish()
}

/// Renders the extra-env-vars editor: one row per `EnvVarRow` followed by an
/// "+ Add variable" button.
fn render_env_var_list(view: &ClaudeProfilesPageView, appearance: &Appearance) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.);

    for (i, row) in view.env_var_rows.iter().enumerate() {
        let key_input = Expanded::new(1., ChildView::new(&row.key_editor).finish()).finish();
        let value_input = Expanded::new(2., ChildView::new(&row.value_editor).finish()).finish();
        let remove_button = appearance
            .ui_builder()
            .button(ButtonVariant::Text, row.remove_state.clone())
            .with_centered_text_label("x".to_string())
            .build()
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(ClaudeProfilesPageAction::RemoveEnvVarRow(i));
            })
            .finish();
        let row_el = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(key_input)
            .with_child(value_input)
            .with_child(remove_button)
            .finish();
        column.add_child(row_el);
    }

    let add_button = appearance
        .ui_builder()
        .button(ButtonVariant::Text, view.add_env_button_state.clone())
        .with_centered_text_label("+ Add variable".to_string())
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(ClaudeProfilesPageAction::AddEnvVarRow);
        })
        .finish();
    let add_row = Flex::row()
        .with_main_axis_alignment(MainAxisAlignment::Start)
        .with_child(add_button)
        .finish();
    column.add_child(add_row);

    column.finish()
}
