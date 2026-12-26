//! A UI interface for managing the [`TrustedWorktrees`] data.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::Arc,
};

use collections::{HashMap, HashSet};
use gpui::{
    DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, ScrollHandle, Task, WeakEntity,
};

use project::{
    WorktreeId,
    trusted_worktrees::{PathTrust, TrustedWorktrees},
    worktree_store::WorktreeStore,
};
use remote::RemoteConnectionIdentity;
use smallvec::SmallVec;
use theme::ActiveTheme;
use ui::{
    AlertModal, Checkbox, FluentBuilder, KeyBinding, ListBulletItem, ToggleState, WithScrollbar,
    prelude::*,
};
use ui_input::InputField;

use util::{ResultExt, paths::PathStyle};

use crate::{DismissDecision, ModalView, ToggleWorktreeSecurity, WorkspaceDb};

pub struct SecurityModal {
    restricted_paths: HashMap<WorktreeId, RestrictedPath>,
    home_dir: Option<PathBuf>,
    _home_dir_task: Task<()>,
    trust_parents: bool,
    worktree_store: WeakEntity<WorktreeStore>,
    remote_host: Option<RemoteConnectionIdentity<'static>>,
    focus_handle: FocusHandle,
    project_list_scroll_handle: ScrollHandle,
    trusted: Option<bool>,
    restriction_inherited: bool,
    /// Editable trust scope shown inline with the checkbox when a single
    /// project is being prompted for; read-only until the checkbox is ticked.
    trust_path_input: Entity<InputField>,
}

#[derive(Debug, PartialEq, Eq)]
struct RestrictedPath {
    abs_path: Arc<Path>,
    is_file: bool,
    host: Option<RemoteConnectionIdentity<'static>>,
}

impl Focusable for SecurityModal {
    fn focus_handle(&self, _: &ui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<DismissEvent> for SecurityModal {}

impl ModalView for SecurityModal {
    fn fade_out_background(&self) -> bool {
        true
    }

    fn on_before_dismiss(&mut self, _: &mut Window, cx: &mut Context<Self>) -> DismissDecision {
        if self.restriction_inherited {
            return DismissDecision::Dismiss(true);
        }
        match self.trusted {
            Some(false) => {
                telemetry::event!("Open in Restricted", source = "Worktree Trust Modal");
                let abs_paths = self
                    .restricted_paths
                    .values()
                    .map(|restricted_path| restricted_path.abs_path.clone())
                    .collect::<Vec<_>>();
                WorkspaceDb::global(cx)
                    .keep_worktrees_restricted(abs_paths, self.remote_host.clone());
                DismissDecision::Dismiss(true)
            }
            Some(true) => {
                telemetry::event!("Trust and Continue", source = "Worktree Trust Modal");
                DismissDecision::Dismiss(true)
            }
            // Block dismiss via escape or clicking outside; user must pick an action
            None => DismissDecision::Dismiss(false),
        }
    }
}

impl Render for SecurityModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.restricted_paths.is_empty() {
            self.dismiss(cx);
            return v_flex().into_any_element();
        }

        let files = self
            .restricted_paths
            .values()
            .filter(|restricted_path| restricted_path.is_file)
            .count();
        let header_label = trust_question(self.restricted_paths.len() - files, files);

        let path_style = self.path_style(cx);
        let trust_label = self.build_trust_label(path_style);

        // The editable trust-scope field is shown only when a single project is
        // being prompted for (Delta opens one worktree per thread).
        let trust_input = self
            .single_trustable_path()
            .is_some()
            .then(|| self.trust_path_input.clone());

        AlertModal::new("security-modal")
            .width(rems(40.))
            .key_context("SecurityModal")
            .track_focus(&self.focus_handle(cx))
            .on_action(cx.listener(|this, _: &menu::Confirm, _window, cx| {
                this.trust_and_dismiss(cx);
            }))
            .on_action(
                cx.listener(|security_modal, _: &ToggleWorktreeSecurity, _window, cx| {
                    security_modal.stay_restricted_and_dismiss(cx);
                }),
            )
            .header(
                v_flex()
                    .debug_selector(|| "trust-window-head".into())
                    .p_3()
                    .gap_1()
                    .rounded_t_md()
                    .bg(cx.theme().colors().editor_background.opacity(0.5))
                    .border_b_1()
                    .border_color(cx.theme().colors().border_variant)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Icon::new(IconName::Warning).color(Color::Warning))
                            .child(Label::new(header_label)),
                    )
                    .child(
                        div()
                            .size_full()
                            .vertical_scrollbar_for(&self.project_list_scroll_handle, window, cx)
                            .child(
                                v_flex()
                                    .id("paths_container")
                                    .max_h_24()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.project_list_scroll_handle)
                                    .children(self.restricted_paths.values().filter_map(
                                        |restricted_path| {
                                            let abs_path = if restricted_path.is_file {
                                                path_style.parent(&restricted_path.abs_path)
                                            } else {
                                                Some(restricted_path.abs_path.as_ref())
                                            }?;
                                            let path = self.shorten_path(abs_path, path_style);
                                            let label = match &restricted_path.host {
                                                Some(remote_host) => format!(
                                                    "{} ({})",
                                                    path.display(),
                                                    remote_host_label(remote_host),
                                                ),
                                                None => path.display().to_string(),
                                            };
                                            // A long path goes on in the next line.
                                            Some(
                                                div()
                                                    .debug_selector(|| "trust-window-folder".into())
                                                    .w_full()
                                                    .min_w_0()
                                                    .pl(IconSize::default().rems() + rems(0.5))
                                                    .child(Label::new(label).color(Color::Muted)),
                                            )
                                        },
                                    )),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .child(
                                Label::new(
                                    "What comes with a folder can start programs on your computer.",
                                )
                                .color(Color::Muted),
                            )
                            .child(
                                Label::new("Trust it only if you know where it comes from.")
                                    .color(Color::Muted),
                            ),
                    )
                    .child(
                        v_flex()
                            .child(
                                Label::new("Until you trust it, your notes open as always, but:")
                                    .color(Color::Muted),
                            )
                            .child(ListBulletItem::new(
                                "The settings that came with it are not used",
                            ))
                            .child(ListBulletItem::new(
                                "Programs that check what you write do not start",
                            ))
                            .child(ListBulletItem::new(
                                "Tools that it brings for Claude are not installed",
                            )),
                    )
                    .map(|this| {
                        let Some(trust_label) = trust_label else {
                            return this;
                        };
                        match trust_input {
                            // Single project: the editable scope field replaces
                            // the static folder name, inline with the checkbox.
                            Some(input) => {
                                this.child(
                                    // Top-aligned so the field's validation error
                                    // grows downward without shifting the checkbox;
                                    // the checkbox sits in a fixed-height box matching
                                    // the input row.
                                    h_flex()
                                        .items_start()
                                        .gap_1p5()
                                        .child(
                                            h_flex().h_8().child(
                                                Checkbox::new(
                                                    "trust-parents",
                                                    ToggleState::from(self.trust_parents),
                                                )
                                                .label("Also trust every folder in")
                                                .on_click(cx.listener(
                                                    |security_modal, state: &ToggleState, _, cx| {
                                                        let trust_parents = state.selected();
                                                        security_modal.trust_parents =
                                                            trust_parents;
                                                        let input =
                                                            security_modal.trust_path_input.clone();
                                                        let editor =
                                                            input.read(cx).editor().clone();
                                                        editor.set_read_only(!trust_parents, cx);
                                                        if !trust_parents {
                                                            input.update(cx, |input, cx| {
                                                                input.set_error(
                                                                    None::<SharedString>,
                                                                    cx,
                                                                )
                                                            });
                                                        }
                                                        cx.notify();
                                                        cx.stop_propagation();
                                                    },
                                                )),
                                            ),
                                        )
                                        .child(input),
                                )
                            }
                            // Zero or several projects: keep the static label.
                            None => this.child(
                                Checkbox::new(
                                    "trust-parents",
                                    ToggleState::from(self.trust_parents),
                                )
                                .label(trust_label)
                                .on_click(cx.listener(
                                    |security_modal, state: &ToggleState, _, cx| {
                                        security_modal.trust_parents = state.selected();
                                        cx.notify();
                                        cx.stop_propagation();
                                    },
                                )),
                            ),
                        }
                    }),
            )
            .footer(
                h_flex()
                    .px_3()
                    .pb_3()
                    .gap_1()
                    .justify_end()
                    .child(
                        Button::new("rm", "Do Not Trust")
                            .key_binding(
                                KeyBinding::for_action(&ToggleWorktreeSecurity, cx)
                                    .map(|kb| kb.size(rems_from_px(12_f32))),
                            )
                            .on_click(cx.listener(move |security_modal, _, _, cx| {
                                security_modal.stay_restricted_and_dismiss(cx);
                                cx.stop_propagation();
                            })),
                    )
                    .child(
                        Button::new("tc", "Trust")
                            .style(ButtonStyle::Filled)
                            .layer(ui::ElevationIndex::ModalSurface)
                            .key_binding(
                                KeyBinding::for_action(&menu::Confirm, cx)
                                    .map(|kb| kb.size(rems_from_px(12_f32))),
                            )
                            .on_click(cx.listener(move |security_modal, _, _, cx| {
                                security_modal.trust_and_dismiss(cx);
                                cx.stop_propagation();
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl SecurityModal {
    pub fn new(
        worktree_store: WeakEntity<WorktreeStore>,
        remote_host: Option<RemoteConnectionIdentity<'static>>,
        home_dir_task: Task<Option<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let trust_path_input = cx.new(|cx| InputField::new(window, cx, "Folder to trust"));
        let task = cx.spawn(async |this, cx| {
            let home_dir = home_dir_task.await;
            this.update(cx, |this, cx| {
                this.home_dir = home_dir;
                cx.notify();
            })
            .log_err();
        });
        let mut this = Self {
            worktree_store,
            remote_host,
            restricted_paths: HashMap::default(),
            focus_handle: cx.focus_handle(),
            project_list_scroll_handle: ScrollHandle::new(),
            trust_parents: false,
            home_dir: None,
            _home_dir_task: task,
            trusted: None,
            restriction_inherited: false,
            trust_path_input,
        };
        this.refresh_restricted_paths(cx);

        // Pre-fill with the single project's parent folder (today's static
        // scope), read-only until the checkbox is ticked.
        if let Some(project) = this.single_trustable_path() {
            let path_style = this.path_style(cx);
            let default_scope = path_style
                .parent(&project)
                .unwrap_or(&project)
                .to_path_buf();
            this.trust_path_input.update(cx, |field, cx| {
                field.set_text(&default_scope.to_string_lossy(), window, cx);
            });
        }
        let editor = this.trust_path_input.read(cx).editor().clone();
        editor.set_read_only(!this.trust_parents, cx);

        this
    }

    fn build_trust_label(&self, path_style: PathStyle) -> Option<Cow<'static, str>> {
        let mut has_restricted_files = false;
        let available_parents = self
            .restricted_paths
            .values()
            .filter(|restricted_path| {
                has_restricted_files |= restricted_path.is_file;
                !restricted_path.is_file
            })
            .filter_map(|restricted_path| path_style.parent(&restricted_path.abs_path))
            .collect::<SmallVec<[_; 2]>>();
        match available_parents.len() {
            0 => {
                if has_restricted_files {
                    Some(Cow::Borrowed("Also trust every file opened on its own"))
                } else {
                    None
                }
            }
            1 => Some(Cow::Owned(format!(
                "Also trust every folder in {}",
                self.shorten_path(available_parents[0], path_style)
                    .display()
            ))),
            _ => Some(Cow::Borrowed("Also trust every folder beside these")),
        }
    }

    fn path_style(&self, cx: &App) -> PathStyle {
        self.worktree_store
            .upgrade()
            .map(|store| store.read(cx).path_style())
            .unwrap_or_else(PathStyle::local)
    }

    fn shorten_path<'a>(&self, path: &'a Path, path_style: PathStyle) -> Cow<'a, Path> {
        match &self.home_dir {
            Some(home_dir) => path_style
                .strip_prefix(path, home_dir)
                .ok()
                .map(|stripped| path_style.join(Path::new("~"), stripped))
                .map(Cow::Owned)
                .unwrap_or(Cow::Borrowed(path)),
            None => Cow::Borrowed(path),
        }
    }

    /// The user-edited trust scope, when an editable field is shown. `Ok(None)`
    /// means fall back to the default per-parent behavior; `Err` is a validation
    /// message to surface on the field.
    fn edited_trust_scope(&self, cx: &App) -> Result<Option<PathBuf>, SharedString> {
        if !self.trust_parents {
            return Ok(None);
        }
        let Some(project) = self.single_trustable_path() else {
            return Ok(None);
        };
        let typed = self.trust_path_input.read(cx).text(cx);
        let path_style = self.path_style(cx);
        validate_trust_scope(&typed, &project, self.home_dir.as_deref(), path_style).map(Some)
    }

    fn trust_and_dismiss(&mut self, cx: &mut Context<Self>) {
        let scope_override = match self.edited_trust_scope(cx) {
            Ok(scope) => scope,
            Err(error) => {
                // Invalid path: flag the field and keep the modal open.
                self.trust_path_input
                    .update(cx, |input, cx| input.set_error(Some(error), cx));
                return;
            }
        };

        if let Some((trusted_worktrees, worktree_store)) =
            TrustedWorktrees::try_get_global(cx).zip(self.worktree_store.upgrade())
        {
            trusted_worktrees.update(cx, |trusted_worktrees, cx| {
                let mut paths_to_trust = self
                    .restricted_paths
                    .keys()
                    .copied()
                    .map(PathTrust::Worktree)
                    .collect::<HashSet<_>>();
                if self.trust_parents {
                    if let Some(scope) = scope_override {
                        paths_to_trust.insert(PathTrust::AbsPath(scope));
                    } else {
                        let path_style = self.path_style(cx);
                        paths_to_trust.extend(self.restricted_paths.values().filter_map(
                            |restricted_paths| {
                                if restricted_paths.is_file {
                                    None
                                } else {
                                    let parent_abs_path =
                                        path_style.parent(&restricted_paths.abs_path)?.to_owned();
                                    Some(PathTrust::AbsPath(parent_abs_path))
                                }
                            },
                        ));
                    }
                }
                trusted_worktrees.trust(&worktree_store, paths_to_trust, cx);
            });
        }

        self.trusted = Some(true);
        self.dismiss(cx);
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    pub(crate) fn dismiss_inherited_restriction(&mut self, cx: &mut Context<Self>) {
        self.restriction_inherited = true;
        self.dismiss(cx);
    }

    fn stay_restricted_and_dismiss(&mut self, cx: &mut Context<Self>) {
        self.trusted = Some(false);
        self.dismiss(cx);
    }

    /// The sole untrusted, non-file project, when exactly one is being prompted
    /// for. This is the case where the trust scope can be edited (Delta opens
    /// one worktree per thread); with zero or several we keep the static label.
    fn single_trustable_path(&self) -> Option<Arc<Path>> {
        let mut projects = self
            .restricted_paths
            .values()
            .filter(|restricted_path| !restricted_path.is_file)
            .map(|restricted_path| restricted_path.abs_path.clone());
        let only = projects.next()?;
        projects.next().is_none().then_some(only)
    }

    pub fn refresh_restricted_paths(&mut self, cx: &mut Context<Self>) {
        if let Some(trusted_worktrees) = TrustedWorktrees::try_get_global(cx) {
            if let Some(worktree_store) = self.worktree_store.upgrade() {
                let new_restricted_worktrees = trusted_worktrees
                    .read(cx)
                    .restricted_worktrees(&worktree_store, cx)
                    .into_iter()
                    .filter_map(|(worktree_id, abs_path)| {
                        let worktree = worktree_store.read(cx).worktree_for_id(worktree_id, cx)?;
                        Some((
                            worktree_id,
                            RestrictedPath {
                                abs_path,
                                is_file: worktree.read(cx).is_single_file(),
                                host: self.remote_host.clone(),
                            },
                        ))
                    })
                    .collect::<HashMap<_, _>>();

                if self.restricted_paths != new_restricted_worktrees {
                    self.trust_parents = false;
                    self.restricted_paths = new_restricted_worktrees;
                    if self.restricted_paths.is_empty() {
                        self.trusted = Some(true);
                        self.dismiss(cx);
                    } else {
                        cx.notify();
                    }
                }
            }
        } else if !self.restricted_paths.is_empty() {
            self.restricted_paths.clear();
            cx.notify();
        }
    }
}

/// What the window asks, by how many folders and how many files opened on their own it is about.
fn trust_question(folders: usize, files: usize) -> SharedString {
    match (folders, files) {
        (1, 0) => "Do you trust this folder?".into(),
        (0, 1) => "Do you trust this file?".into(),
        (folders, 0) => format!("Do you trust these {folders} folders?").into(),
        (0, files) => format!("Do you trust these {files} files?").into(),
        (folders, files) => {
            format!("Do you trust these {} folders and files?", folders + files).into()
        }
    }
}

/// Validates a user-edited trust-scope path. Returns the absolute folder to
/// trust when `typed` is an ancestor of (or equal to) `project`; otherwise an
/// error message suitable for display. A leading `~` is expanded via `home_dir`.
fn validate_trust_scope(
    typed: &str,
    project: &Path,
    home_dir: Option<&Path>,
    path_style: PathStyle,
) -> Result<PathBuf, SharedString> {
    let trimmed = typed.trim();
    if trimmed.is_empty() {
        return Err("Enter a folder to trust".into());
    }
    if home_dir.is_none() && trimmed.starts_with('~') {
        return Err("Write the whole path, without ~".into());
    }
    let expanded = match (trimmed.strip_prefix('~'), home_dir) {
        (Some(rest), Some(home_dir)) => {
            let rest = rest.trim_start_matches(path_style.separators_ch());
            if path_style.has_root(Path::new(rest)) {
                return Err("After ~ comes a folder in your home folder".into());
            }
            path_style.join(home_dir, Path::new(rest))
        }
        _ => PathBuf::from(trimmed),
    };
    if !path_style.is_absolute(&expanded) {
        return Err("Write the whole path of the folder".into());
    }

    if !path_style.starts_with(project, expanded.as_path()) {
        return Err("This has to be a folder that yours is in".into());
    }
    Ok(expanded)
}

fn remote_host_label(remote_host: &RemoteConnectionIdentity<'_>) -> String {
    let (user, host) = match remote_host {
        RemoteConnectionIdentity::Ssh {
            host,
            username,
            port,
        } => (
            username.as_deref(),
            match port {
                Some(port) if host.contains(':') => format!("[{host}]:{port}"),
                Some(port) => format!("{host}:{port}"),
                None => host.to_string(),
            },
        ),
        RemoteConnectionIdentity::Wsl { distro_name, user } => {
            (user.as_deref(), distro_name.to_string())
        }
        RemoteConnectionIdentity::Docker {
            container_id,
            remote_user,
        } => (Some(remote_user.as_ref()), container_id.to_string()),
        #[cfg(any(test, feature = "test-support"))]
        RemoteConnectionIdentity::Mock { id } => (None, format!("mock-{id}")),
    };
    match user {
        Some(user) => format!("{user}@{host}"),
        None => host,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use remote::{RemoteConnectionOptions, SshConnectionOptions};

    #[test]
    fn asks_about_what_was_opened() {
        for (folders, files, question) in [
            (1, 0, "Do you trust this folder?"),
            (3, 0, "Do you trust these 3 folders?"),
            (0, 1, "Do you trust this file?"),
            (0, 2, "Do you trust these 2 files?"),
            (1, 1, "Do you trust these 2 folders and files?"),
        ] {
            assert_eq!(trust_question(folders, files), question);
        }
    }

    #[test]
    fn accepts_ancestor_or_equal() {
        let project = Path::new("/Users/me/dev/delta/wt/t1");
        let style = PathStyle::Unix;
        assert_eq!(
            validate_trust_scope("/Users/me/dev/delta/wt", project, None, style).unwrap(),
            PathBuf::from("/Users/me/dev/delta/wt"),
        );
        // Equal to the project itself is allowed.
        assert_eq!(
            validate_trust_scope("/Users/me/dev/delta/wt/t1", project, None, style).unwrap(),
            PathBuf::from("/Users/me/dev/delta/wt/t1"),
        );
        // A distant ancestor is allowed.
        assert!(validate_trust_scope("/Users/me/dev", project, None, style).is_ok());
    }

    #[test]
    fn rejects_non_ancestor_relative_or_empty() {
        let project = Path::new("/Users/me/dev/delta/wt/t1");
        let style = PathStyle::Unix;
        assert!(validate_trust_scope("/Users/other", project, None, style).is_err());
        assert!(validate_trust_scope("relative/path", project, None, style).is_err());
        assert!(validate_trust_scope("   ", project, None, style).is_err());
        // Deeper than the project is not an ancestor.
        assert!(
            validate_trust_scope("/Users/me/dev/delta/wt/t1/sub", project, None, style).is_err()
        );
    }

    #[test]
    fn accepts_windows_style_ancestor() {
        let project = Path::new(r"C:\Users\me\dev\wt\t1");
        let style = PathStyle::Windows;

        assert_eq!(
            validate_trust_scope(r"C:\Users\me\dev\wt", project, None, style).unwrap(),
            PathBuf::from(r"C:\Users\me\dev\wt"),
        );

        assert!(validate_trust_scope(r"C:\Users\me", project, None, style).is_ok());

        assert_eq!(
            validate_trust_scope(r"C:\Users\me\dev\wt\t1", project, None, style).unwrap(),
            PathBuf::from(r"C:\Users\me\dev\wt\t1")
        );

        // Drive letters are matched case-insensitively.
        assert_eq!(
            validate_trust_scope(r"c:\Users\me\dev\wt", project, None, style).unwrap(),
            PathBuf::from(r"c:\Users\me\dev\wt")
        );
    }

    #[test]
    fn rejects_windows_style_non_ancestor() {
        let project = Path::new(r"C:\Users\me\dev\wt\t1");
        let style = PathStyle::Windows;
        assert!(validate_trust_scope(r"C:\Users\other", project, None, style).is_err());
        // Relative paths are not absolute.
        assert!(validate_trust_scope(r"dev\wt", project, None, style).is_err());
        // Deeper than the project is not an ancestor.
        assert!(validate_trust_scope(r"C:\Users\me\dev\wt\t1\sub", project, None, style).is_err());
        // A prefix that is not a component boundary is not an ancestor.
        assert!(
            validate_trust_scope(
                r"C:\Users\me\dev\wt",
                Path::new(r"C:\Users\me\dev\wt2"),
                None,
                style,
            )
            .is_err()
        );

        assert!(
            validate_trust_scope(
                r"\\server",
                Path::new(r"\\server\share\project"),
                None,
                style
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_rooted_tilde_suffix() {
        let home = Path::new(r"C:\Users\me");
        let project = Path::new(r"C:\Users\me\dev\project");
        let style = PathStyle::Windows;

        assert!(validate_trust_scope(r"~/C:\", project, Some(home), style).is_err());
        assert!(validate_trust_scope(r"~\C:\Users\me\dev", project, Some(home), style).is_err());
        assert!(validate_trust_scope(r"~C:\Users\me\dev", project, Some(home), style).is_err());
        assert_eq!(
            validate_trust_scope(r"~/dev", project, Some(home), style).unwrap(),
            PathBuf::from(r"C:\Users\me\dev")
        );
    }

    #[test]
    fn expands_leading_tilde() {
        let home = Path::new("/Users/me");
        let project = Path::new("/Users/me/dev/wt/t1");
        let style = PathStyle::Unix;
        assert_eq!(
            validate_trust_scope("~/dev/wt", project, Some(home), style).unwrap(),
            PathBuf::from("/Users/me/dev/wt"),
        );
        assert_eq!(
            validate_trust_scope("~", project, Some(home), style).unwrap(),
            PathBuf::from("/Users/me"),
        );
    }

    #[test]
    fn remote_host_label_matches_ssh_connection_string() {
        for (host, username, port) in [
            ("server", Some("user"), Some(2222)),
            ("server", Some("user"), None),
            ("server", None, Some(2222)),
            ("server", None, None),
            ("::1", Some("user"), Some(2222)),
            ("::1", None, None),
            ("127.0.0.1", None, Some(2222)),
        ] {
            let options = RemoteConnectionOptions::Ssh(SshConnectionOptions {
                host: host.into(),
                username: username.map(String::from),
                port,
                ..SshConnectionOptions::default()
            });
            let RemoteConnectionOptions::Ssh(ssh_options) = &options else {
                unreachable!();
            };
            assert_eq!(
                remote_host_label(&options.identity()),
                ssh_options.connection_string(),
            );
        }
    }

    /// When the window opens by itself. Tests open a folder as the app does: they ask for it unasked.
    mod unasked {
        use std::{
            any::Any,
            cell::Cell,
            path::{Path, PathBuf},
            rc::Rc,
            sync::Arc,
        };

        use fs::{FakeFs, Fs};
        use futures::{FutureExt as _, StreamExt as _};
        use gpui::{
            AnyElement, Entity, FocusHandle, Subscription, TestAppContext, VisualTestContext,
        };
        use language::{FakeLspAdapter, markdown_lang, rust_lang};
        use project::{Project, project_settings::ProjectSettings, trusted_worktrees::*};
        use serde_json::{Value, json};
        use settings::{Settings as _, SettingsLocation, SettingsStore};
        use ui::{App, IntoElement as _, Window};
        use ui_input::{ErasedEditor, ErasedEditorEvent};
        use util::{path, rel_path::RelPath};

        use crate::{
            MultiWorkspace, SERIALIZATION_THROTTLE_TIME, Workspace, WorkspaceDb,
            security_modal::SecurityModal,
        };

        const SETTINGS: &str = r#"{
            "lsp": { "rust-analyzer": { "binary": { "path": "/bin/anything" } } },
            "context_servers": { "anything": { "command": "/bin/anything", "args": [] } }
        }"#;

        /// The window holds a text field, and the real editor cannot be had in this crate.
        struct NoEditor(FocusHandle);

        impl ErasedEditor for NoEditor {
            fn text(&self, _: &App) -> String {
                String::new()
            }
            fn set_text(&self, _: &str, _: &mut Window, _: &mut App) {}
            fn clear(&self, _: &mut Window, _: &mut App) {}
            fn set_placeholder_text(&self, _: &str, _: &mut Window, _: &mut App) {}
            fn move_selection_to_end(&self, _: &mut Window, _: &mut App) {}
            fn select_all(&self, _: &mut Window, _: &mut App) {}
            fn set_masked(&self, _: bool, _: &mut Window, _: &mut App) {}
            fn set_read_only(&self, _: bool, _: &mut App) {}
            fn set_multiline(&self, _: Option<usize>, _: &mut Window, _: &mut App) {}
            fn focus_handle(&self, _: &App) -> FocusHandle {
                self.0.clone()
            }
            fn subscribe(
                &self,
                _: Box<dyn FnMut(ErasedEditorEvent, &mut Window, &mut App) + 'static>,
                _: &mut Window,
                _: &mut App,
            ) -> Subscription {
                Subscription::new(|| {})
            }
            fn render(&self, _: &mut Window, _: &App) -> AnyElement {
                gpui::Empty.into_any_element()
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }

        fn init_test(cx: &mut TestAppContext) -> Arc<FakeFs> {
            ui_input::ERASED_EDITOR_FACTORY
                .get_or_init(|| |_, cx| Arc::new(NoEditor(cx.focus_handle())));
            let fs = FakeFs::new(cx.executor());
            cx.update(|cx| {
                let settings_store = SettingsStore::test(cx);
                cx.set_global(settings_store);
                theme_settings::init(theme::LoadThemes::JustBase, cx);
                cx.set_global(db::AppDatabase::test_new());
                <dyn Fs>::set_global(fs.clone(), cx);
                init(DbTrustedPaths::default(), cx);
            });
            fs
        }

        /// Opens the folder in a window of its own and asks for the trust window as opening a folder does.
        async fn open_folder<'a>(
            fs: &Arc<FakeFs>,
            root: &Path,
            cx: &'a mut TestAppContext,
        ) -> (
            Entity<Project>,
            Entity<Workspace>,
            &'a mut VisualTestContext,
        ) {
            let project = Project::test_with_worktree_trust(fs.clone(), [root], cx).await;
            let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
                MultiWorkspace::test_new(project.clone(), window, cx)
            });
            let workspace = multi_workspace
                .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.show_worktree_trust_security_modal(false, window, cx);
            });
            cx.run_until_parked();
            (project, workspace, cx)
        }

        fn asks(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
            workspace.read_with(cx, |workspace, cx| {
                workspace.active_modal::<SecurityModal>(cx).is_some()
            })
        }

        /// The folder is restricted and untrusted, and none of its settings apply.
        fn assert_restricted(project: &Entity<Project>, cx: &mut VisualTestContext) {
            cx.update(|_, cx| {
                let worktree_store = project.read(cx).worktree_store();
                assert!(TrustedWorktrees::has_restricted_worktrees(
                    &worktree_store,
                    cx
                ));
                let worktree_id = project
                    .read(cx)
                    .visible_worktrees(cx)
                    .next()
                    .expect("the folder is open")
                    .read(cx)
                    .id();
                let trusted_worktrees =
                    TrustedWorktrees::try_get_global(cx).expect("trust is initialized");
                assert!(!trusted_worktrees.update(cx, |trusted_worktrees, cx| {
                    trusted_worktrees.can_trust(&worktree_store, worktree_id, cx)
                }));
                let settings = ProjectSettings::get(
                    Some(SettingsLocation {
                        worktree_id,
                        path: RelPath::empty(),
                    }),
                    cx,
                );
                assert!(settings.lsp.is_empty());
                assert!(settings.context_servers.is_empty());
            });
        }

        #[gpui::test]
        async fn a_folder_of_notes_does_not_open_the_window(cx: &mut TestAppContext) {
            let fs = init_test(cx);
            let root = PathBuf::from(path!("/notes"));
            fs.insert_tree(
                &root,
                json!({
                    "note.md": "# Beams",
                    "note.study": "M",
                    "beam.svg": "<svg/>",
                    "paper.pdf": "%PDF-1.7",
                }),
            )
            .await;
            let trusted = Rc::new(Cell::new(false));
            cx.update(|cx| {
                let trusted_worktrees =
                    TrustedWorktrees::try_get_global(cx).expect("trust is initialized");
                let trusted = trusted.clone();
                cx.subscribe(&trusted_worktrees, move |_, event, _| {
                    if matches!(event, TrustedWorktreesEvent::Trusted(..)) {
                        trusted.set(true);
                    }
                })
                .detach();
            });

            let (project, workspace, cx) = open_folder(&fs, &root, cx).await;
            // As in the app, which brings a language server of its own for every note.
            let mut notes_servers = project.read_with(cx, |project, _| {
                project.languages().add(markdown_lang());
                project.languages().register_fake_lsp(
                    "Markdown",
                    FakeLspAdapter {
                        name: "markdown-oxide",
                        ..FakeLspAdapter::default()
                    },
                )
            });
            let mut buffers = Vec::new();
            // Every file that opens as text. The PDF has a viewer of its own.
            for file in ["note.md", "note.study", "beam.svg"] {
                let buffer = project.update(cx, |project, cx| {
                    project.open_local_buffer_with_lsp(root.join(file), cx)
                });
                buffers.push(buffer.await.expect("the file opens"));
            }
            cx.run_until_parked();
            cx.executor().advance_clock(SERIALIZATION_THROTTLE_TIME * 2);
            cx.run_until_parked();

            assert!(!asks(&workspace, cx));
            assert_restricted(&project, cx);
            assert!(!trusted.get());
            assert!(notes_servers.next().now_or_never().is_none());
            let listed = cx.update(|_, cx| WorkspaceDb::global(cx).fetch_trusted_worktrees());
            assert!(listed.expect("the trusted list is readable").is_empty());

            // The reader can still ask for the window.
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.show_worktree_trust_security_modal(true, window, cx);
            });
            cx.run_until_parked();
            assert!(asks(&workspace, cx));
        }

        #[gpui::test]
        async fn the_window_shows_all_of_a_long_path(cx: &mut TestAppContext) {
            let fs = init_test(cx);
            let folder = "a-folder-with-a-rather-long-name".to_string();
            let short = PathBuf::from(path!("/notes"));
            let long = short.join(&folder).join(&folder).join(&folder).join(folder);
            let mut heights = Vec::new();
            for root in [short, long] {
                fs.insert_tree(&root, json!({ ".zed": { "settings.json": SETTINGS } }))
                    .await;
                let (_, workspace, cx) = open_folder(&fs, &root, cx).await;
                assert!(asks(&workspace, cx));
                let head = cx.debug_bounds("trust-window-head").expect("the window");
                let words = cx.debug_bounds("trust-window-folder").expect("its folder");
                assert!(words.right() <= head.right(), "{words:?} in {head:?}");
                heights.push(words.size.height);
            }
            // The long one goes on in the next lines.
            assert!(heights[1] > heights[0] * 1.5, "{heights:?}");
        }

        #[gpui::test]
        async fn what_is_held_back_opens_the_window(cx: &mut TestAppContext) {
            let fs = init_test(cx);
            let cases: [(&str, Value); 7] = [
                ("settings", json!({ ".zed": { "settings.json": SETTINGS } })),
                ("tasks", json!({ ".zed": { "tasks.json": "[]" } })),
                ("debug", json!({ ".zed": { "debug.json": "[]" } })),
                (
                    "vscode-tasks",
                    json!({ ".vscode": { "tasks.json": r#"{"version":"2.0.0","tasks":[]}"# } }),
                ),
                (
                    "skill",
                    json!({ ".agents": { "skills": { "draw": { "SKILL.md": "---" } } } }),
                ),
                (
                    "ignored-skills",
                    json!({
                        ".gitignore": ".agents",
                        ".agents": { "skills": { "draw": { "SKILL.md": "---" } } },
                    }),
                ),
                ("repository", json!({ ".git": {} })),
            ];
            for (name, mut tree) in cases {
                tree["note.md"] = json!("# Beams");
                let root = PathBuf::from(path!("/folders")).join(name);
                fs.insert_tree(&root, tree).await;

                let (project, workspace, cx) = open_folder(&fs, &root, cx).await;

                assert!(asks(&workspace, cx), "{name}");
                assert_restricted(&project, cx);
            }
        }

        #[gpui::test]
        async fn the_window_opens_when_settings_appear_later(cx: &mut TestAppContext) {
            let fs = init_test(cx);
            let root = PathBuf::from(path!("/notes"));
            fs.insert_tree(&root, json!({ "note.md": "# Beams" })).await;
            let (project, workspace, cx) = open_folder(&fs, &root, cx).await;
            assert!(!asks(&workspace, cx));

            fs.create_dir(&root.join(".zed"))
                .await
                .expect("the folder can be made");
            fs.insert_file(root.join(".zed/settings.json"), SETTINGS.into())
                .await;
            cx.run_until_parked();

            assert!(asks(&workspace, cx));
            assert_restricted(&project, cx);
        }

        #[gpui::test]
        async fn a_waiting_language_server_opens_the_window(cx: &mut TestAppContext) {
            let fs = init_test(cx);
            let root = PathBuf::from(path!("/code"));
            fs.insert_tree(&root, json!({ "main.rs": "fn main() {}" }))
                .await;
            let (project, workspace, cx) = open_folder(&fs, &root, cx).await;
            let mut servers = project.read_with(cx, |project, _| {
                project.languages().add(rust_lang());
                project
                    .languages()
                    .register_fake_lsp("Rust", FakeLspAdapter::default())
            });
            assert!(!asks(&workspace, cx));

            let buffer = project.update(cx, |project, cx| {
                project.open_local_buffer_with_lsp(root.join("main.rs"), cx)
            });
            let _buffer = buffer.await.expect("the file opens");
            cx.run_until_parked();

            assert!(asks(&workspace, cx));
            assert_restricted(&project, cx);
            assert!(servers.next().now_or_never().is_none());
        }
    }
}
