//! Workspace view managing tabs, recursive split panes, divider drag resizing,
//! and global keyboard actions.

mod drive_view;
mod modals;
mod sidebar;
mod tab_bar;
mod window_chrome;

#[cfg(not(target_os = "windows"))]
use self::window_chrome::handle_titlebar_drag_mouse_down;
#[cfg(target_os = "linux")]
use self::window_chrome::handle_titlebar_right_click;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    App, ClickEvent, Context, CursorStyle, Entity, FocusHandle, Focusable, FontWeight, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, Rgba, ScrollHandle,
    SharedString, Window, actions, deferred, div, prelude::*, px, relative, svg,
};

use crate::assets::{
    ARROW_UP_SVG, CHEVRON_DOWN_SVG, CHEVRON_RIGHT_SVG, FILE_SVG, FOLDER_OPEN_SVG, FOLDER_SVG,
    REFRESH_SVG, SETTINGS_SVG,
};
#[cfg(not(target_os = "macos"))]
use crate::assets::{WIN_CLOSE_SVG, WIN_MAXIMIZE_SVG, WIN_MINIMIZE_SVG, WIN_RESTORE_SVG};
#[cfg(target_os = "linux")]
use gpui::{Decorations, ResizeEdge, WindowButton};
#[cfg(target_os = "windows")]
use gpui::WindowControlArea;
use crate::completions::ProjectContext;
use crate::config::{AppConfig, DefaultViewMode, Osc52Policy, ThemePreset};
use crate::drive::{DirEntryItem, DriveStore, ExplorerTreeRow};
use crate::input_editor::{SharedHistory, load_shell_history_entries, new_shared_history};
use crate::markdown_editor::{MarkdownPane, MarkdownPaneEvent};
use crate::pane::{PaneConfig, PaneEvent, PaneViewMode, TerminalPane};
use crate::platform::{escape_shell_arg, shell_cd_command, shortcuts};
use crate::session::{SavedSession, SavedTab};
use crate::split_tree::{CloseResult, PaneId, SplitDirection, SplitNode};
use crate::theme::{
    Theme, folder_name, hint_tooltip, mono_font_family, shorten_home, ui_font_family,
};

const DEFAULT_FONT_SIZE: f32 = 13.5;
const MIN_FONT_SIZE: f32 = 10.0;
const MAX_FONT_SIZE: f32 = 24.0;
const TAB_BAR_HEIGHT: f32 = 38.0;
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 250.0;
const MIN_SIDEBAR_WIDTH: f32 = 180.0;
const MAX_SIDEBAR_WIDTH: f32 = 600.0;
/// Space the sidebar always leaves for the terminal area.
const MIN_CONTENT_WIDTH: f32 = 320.0;

actions!(
    termite,
    [
        NewWindow,
        OpenSettings,
        ToggleZoomPane,
        NewTab,
        ClosePane,
        SplitRight,
        SplitDown,
        FocusNextPane,
        FocusPrevPane,
        NextTab,
        PrevTab,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectTab9,
        ClearPane,
        ToggleMode,
        ToggleSidebar,
        ToggleShortcuts,
        Find,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        Quit,
    ]
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidebarSection {
    Sessions,
    Drive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DockZone {
    Left,
    Right,
    Top,
    Bottom,
}

impl DockZone {
    fn label(self) -> &'static str {
        match self {
            DockZone::Left => "Split Left",
            DockZone::Right => "Split Right",
            DockZone::Top => "Split Top",
            DockZone::Bottom => "Split Bottom",
        }
    }
}

struct TabDrag {
    tab_id: u64,
    title: String,
    start_pos: Point<Pixels>,
    current_pos: Point<Pixels>,
    active: bool,
    dock_zone: Option<DockZone>,
}

struct Tab {
    id: u64,
    root: SplitNode,
    panes: HashMap<PaneId, Entity<TerminalPane>>,
    active_pane: PaneId,
    custom_title: Option<String>,
    zoomed_pane: Option<PaneId>,
    markdown: Option<Entity<MarkdownPane>>,
}

impl Tab {
    fn title(&self, cx: &Context<TermiteWorkspace>) -> String {
        if let Some(custom) = &self.custom_title
            && !custom.trim().is_empty()
        {
            return custom.clone();
        }
        self.panes
            .get(&self.active_pane)
            .map(|p| p.read(cx).tab_title())
            .unwrap_or_else(|| "termite".to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsField {
    FontFamily,
    Shell,
}

#[derive(Clone, Debug)]
enum DriveModal {
    NewMarkdown {
        dir: String,
        filename: String,
    },
    WorkflowForm {
        edit_id: Option<u64>,
        name: String,
        command: String,
        description: String,
        active_field: usize,
    },
    NewNotebook {
        title: String,
    },
    AddNotebookStep {
        notebook_id: u64,
        heading: String,
        note: String,
        command: String,
        active_field: usize,
    },
}

#[derive(Clone, Debug)]
struct ToastMessage {
    message: String,
    is_error: bool,
    seq: u64,
}

struct ResizeDrag {
    path: Vec<bool>,
    direction: SplitDirection,
    start_pos: Point<Pixels>,
    start_ratio: f32,
    container_extent: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClosePromptAction {
    CloseWindow,
    QuitApp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClosePromptChoice {
    Cancel,
    Confirm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClosePrompt {
    action: ClosePromptAction,
    selected: ClosePromptChoice,
}

#[derive(Clone, Debug)]
enum PendingMarkdownAction {
    Close,
    OpenFile(PathBuf),
    CloseTab(usize),
}

pub struct TermiteWorkspace {
    tabs: Vec<Tab>,
    active_tab: usize,
    next_tab_id: u64,
    next_pane_id: PaneId,
    config: AppConfig,
    manages_session: bool,
    font_size: f32,
    theme: Theme,
    shared_history: SharedHistory,
    resize_drag: Option<ResizeDrag>,
    sidebar_open: bool,
    sidebar_width: f32,
    /// Distance from the pointer to the sidebar's right edge while it is being dragged.
    sidebar_drag_offset: Option<f32>,
    sidebar_section: SidebarSection,
    sidebar_focus: FocusHandle,
    drive: DriveStore,
    drive_root_collapsed: bool,
    drive_recent_collapsed: bool,
    drive_scripts_collapsed: bool,
    drive_workflows_collapsed: bool,
    drive_notebooks_collapsed: bool,
    drive_expanded_dirs: HashSet<String>,
    drive_selected_path: Option<String>,
    drive_dir_cache: HashMap<String, (Instant, Vec<DirEntryItem>)>,
    drive_dir_inflight: HashSet<String>,
    project_ctx_cache: Option<(String, Instant, ProjectContext)>,
    project_ctx_inflight: Option<String>,
    open_notebook_id: Option<u64>,
    tab_bar_scroll: ScrollHandle,
    tab_drag: Option<TabDrag>,
    tab_reordered: bool,
    renaming_tab: Option<(u64, String)>,
    rename_tab_focus: FocusHandle,
    pending_rename_tab_focus: bool,
    save_session_seq: u64,
    shortcuts_open: bool,
    settings_open: bool,
    settings_focus: FocusHandle,
    settings_editing: Option<SettingsField>,
    settings_font_draft: String,
    settings_shell_draft: String,
    drive_modal: Option<DriveModal>,
    drive_modal_focus: FocusHandle,
    pending_drive_modal_focus: bool,
    toast: Option<ToastMessage>,
    markdown_side_by_side: bool,
    unsaved_markdown_prompt: Option<PendingMarkdownAction>,
    unsaved_markdown_focus: FocusHandle,
    pending_unsaved_md_focus: bool,
    close_prompt: Option<ClosePrompt>,
    close_prompt_focus: FocusHandle,
    close_confirmed: bool,
}

impl TermiteWorkspace {
    #[allow(dead_code)]
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::new_with_options(true, None, None, cx)
    }

    pub fn new_with_options(
        restore_session: bool,
        initial_cwd: Option<PathBuf>,
        initial_command: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let config = AppConfig::load();
        let theme = Theme::preset(config.theme);
        let font_size = config.font_size;
        let settings_font_draft = config.font_family.clone().unwrap_or_default();
        let settings_shell_draft = config.shell.clone().unwrap_or_default();

        let mut ws = Self {
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            next_pane_id: 1,
            config,
            manages_session: restore_session,
            font_size,
            theme,
            shared_history: new_shared_history(),
            resize_drag: None,
            sidebar_open: true,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_drag_offset: None,
            sidebar_section: SidebarSection::Sessions,
            sidebar_focus: cx.focus_handle(),
            drive: DriveStore::load(),
            drive_root_collapsed: false,
            drive_recent_collapsed: false,
            drive_scripts_collapsed: false,
            drive_workflows_collapsed: false,
            drive_notebooks_collapsed: false,
            drive_expanded_dirs: HashSet::new(),
            drive_selected_path: None,
            drive_dir_cache: HashMap::new(),
            drive_dir_inflight: HashSet::new(),
            project_ctx_cache: None,
            project_ctx_inflight: None,
            open_notebook_id: None,
            tab_bar_scroll: ScrollHandle::new(),
            tab_drag: None,
            tab_reordered: false,
            renaming_tab: None,
            rename_tab_focus: cx.focus_handle(),
            pending_rename_tab_focus: false,
            save_session_seq: 0,
            shortcuts_open: false,
            settings_open: false,
            settings_focus: cx.focus_handle(),
            settings_editing: None,
            settings_font_draft,
            settings_shell_draft,
            drive_modal: None,
            drive_modal_focus: cx.focus_handle(),
            pending_drive_modal_focus: false,
            toast: None,
            markdown_side_by_side: true,
            unsaved_markdown_prompt: None,
            unsaved_markdown_focus: cx.focus_handle(),
            pending_unsaved_md_focus: false,
            close_prompt: None,
            close_prompt_focus: cx.focus_handle(),
            close_confirmed: false,
        };
        if restore_session {
            ws.restore_or_init(cx);
        } else {
            ws.add_tab(initial_cwd, cx);
            if let Some(cmd) = initial_command
                && let Some(pane) = ws.active_pane_entity()
            {
                pane.update(cx, |p, cx| p.queue_initial_command(cmd, cx));
            }
        }
        let history_slot = ws.shared_history.clone();
        cx.spawn(async move |_this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { load_shell_history_entries() })
                .await;
            if !loaded.is_empty() {
                let mut hist = history_slot.lock();
                let mut merged = loaded;
                merged.append(&mut *hist);
                *hist = merged;
            }
        })
        .detach();
        cx.on_app_quit(|this, cx| {
            this.save_session(cx);
            async {}
        })
        .detach();
        ws
    }

    fn pane_config(&self, mode: PaneViewMode) -> PaneConfig {
        PaneConfig {
            mode,
            shell_override: self.config.shell.clone(),
            osc52_policy: self.config.osc52_clipboard,
            font_size: self.font_size,
            theme: self.theme,
        }
    }

    fn show_toast(&mut self, message: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        let seq = self.toast.as_ref().map(|t| t.seq + 1).unwrap_or(1);
        self.toast = Some(ToastMessage {
            message: message.into(),
            is_error,
            seq,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3200))
                .await;
            let _ = this.update(cx, |ws, cx| {
                if ws.toast.as_ref().is_some_and(|t| t.seq == seq) {
                    ws.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn persist_config_bg(&self, cx: &mut Context<Self>) {
        let cfg = self.config.clone();
        cx.background_executor()
            .spawn(async move {
                cfg.save();
            })
            .detach();
    }

    fn apply_config_change(&mut self, cx: &mut Context<Self>) {
        self.theme = Theme::preset(self.config.theme);
        self.font_size = self.config.font_size;
        crate::theme::set_mono_font_override(self.config.font_family.as_deref());
        let theme = self.theme;
        let font_size = self.font_size;
        let osc52 = self.config.osc52_clipboard;
        let shell = self.config.shell.clone();
        for tab in &self.tabs {
            for pane in tab.panes.values() {
                pane.update(cx, |p, cx| {
                    p.set_theme(theme, cx);
                    p.set_font_size(font_size, cx);
                    p.invalidate_font_caches(cx);
                    p.set_osc52_policy(osc52);
                    p.set_shell_override(shell.clone());
                });
            }
            if let Some(md) = &tab.markdown {
                md.update(cx, |m, cx| {
                    m.set_theme(theme, cx);
                    m.set_font_size(font_size, cx);
                    m.invalidate_font_cache(cx);
                });
            }
        }
        self.persist_config_bg(cx);
        cx.notify();
    }

    fn subscribe_pane(&self, pane_id: PaneId, pane: &Entity<TerminalPane>, cx: &mut Context<Self>) {
        cx.subscribe(pane, move |ws, _entity, event: &PaneEvent, cx| match event {
            PaneEvent::Focused => {
                ws.focus_pane_by_id(pane_id, cx);
            }
            PaneEvent::ToggleModeRequested => {
                ws.toggle_pane_mode(pane_id, cx);
            }
            PaneEvent::CwdChanged(path) => {
                ws.drive.record_folder(path);
                ws.drive_dir_cache.clear();
                ws.project_ctx_cache = None;
                ws.schedule_save_session(cx);
                cx.notify();
            }
            PaneEvent::StateChanged => {
                ws.schedule_save_session(cx);
            }
            PaneEvent::Osc52Blocked => {
                ws.show_toast(
                    "Blocked OSC 52 clipboard write — enable in Preferences",
                    false,
                    cx,
                );
            }
            PaneEvent::OpenFile(path) => {
                if ws.active_markdown().is_some() {
                    ws.request_leave_markdown(PendingMarkdownAction::OpenFile(path.clone()), cx);
                } else {
                    ws.open_markdown_file_now(path.clone(), cx);
                }
            }
            PaneEvent::Notice(msg) => {
                ws.show_toast(msg.clone(), false, cx);
            }
        })
        .detach();
    }

    fn spawn_pane(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) -> (PaneId, Entity<TerminalPane>) {
        let pane_id = self.next_pane_id;
        self.next_pane_id += 1;
        let pane_cfg = self.pane_config(self.config.default_mode.to_pane_mode());
        let history = self.shared_history.clone();
        let pane = cx.new(|cx| {
            TerminalPane::new_with_config(pane_id, cwd.as_deref(), Vec::new(), history, pane_cfg, cx)
        });
        self.subscribe_pane(pane_id, &pane, cx);
        (pane_id, pane)
    }

    fn restore_or_init(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = SavedSession::load() else {
            self.add_tab(None, cx);
            return;
        };

        self.sidebar_open = saved.sidebar_open;
        self.sidebar_width = saved
            .sidebar_width
            .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
        self.sidebar_section = if saved.sidebar_is_drive {
            SidebarSection::Drive
        } else {
            SidebarSection::Sessions
        };

        let target_active_tab = saved.active_tab.min(saved.tabs.len().saturating_sub(1));
        let mut max_pane_id = 0u64;
        for (tab_idx, saved_tab) in saved.tabs.into_iter().enumerate() {
            let defer_tab = tab_idx != target_active_tab;
            let mut panes = HashMap::new();
            for sp in saved_tab.panes {
                max_pane_id = max_pane_id.max(sp.id);
                let pane_id = sp.id;
                let cwd_path = (!sp.cwd.is_empty()).then(|| PathBuf::from(&sp.cwd));
                let mode = if sp.is_classic {
                    PaneViewMode::Classic
                } else {
                    PaneViewMode::Blocks
                };
                let restored_blocks = sp
                    .blocks
                    .into_iter()
                    .enumerate()
                    .map(|(i, b)| b.into_command_block((i + 1) as u64))
                    .collect();
                let pane_cfg = self.pane_config(mode);
                let history = self.shared_history.clone();
                let pane = cx.new(|cx| {
                    if defer_tab {
                        TerminalPane::new_deferred(
                            pane_id,
                            cwd_path.as_deref(),
                            restored_blocks,
                            history,
                            pane_cfg,
                            cx,
                        )
                    } else {
                        TerminalPane::new_with_config(
                            pane_id,
                            cwd_path.as_deref(),
                            restored_blocks,
                            history,
                            pane_cfg,
                            cx,
                        )
                    }
                });
                self.subscribe_pane(pane_id, &pane, cx);
                panes.insert(pane_id, pane);
            }

            let tab_id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tabs.push(Tab {
                id: tab_id,
                root: saved_tab.root,
                panes,
                active_pane: saved_tab.active_pane,
                custom_title: saved_tab.custom_title,
                zoomed_pane: None,
                markdown: None,
            });
        }

        if self.tabs.is_empty() {
            self.add_tab(None, cx);
            return;
        }

        self.next_pane_id = max_pane_id + 1;
        self.active_tab = target_active_tab.min(self.tabs.len() - 1);
        if let Some(tab) = self.tabs.get(self.active_tab)
            && let Some(pane) = tab.panes.get(&tab.active_pane)
        {
            pane.update(cx, |p, cx| p.set_active(true, cx));
        }
    }

    fn build_saved_session(&self, cx: &App) -> Option<SavedSession> {
        if self.tabs.is_empty() {
            return None;
        }
        let tabs: Vec<SavedTab> = self
            .tabs
            .iter()
            .map(|tab| {
                let panes = tab
                    .panes
                    .values()
                    .map(|p| p.read(cx).export_saved_pane())
                    .collect();
                SavedTab {
                    root: tab.root.clone(),
                    active_pane: tab.active_pane,
                    custom_title: tab.custom_title.clone(),
                    panes,
                }
            })
            .collect();
        Some(SavedSession {
            active_tab: self.active_tab.min(tabs.len() - 1),
            sidebar_open: self.sidebar_open,
            sidebar_width: self.sidebar_width,
            sidebar_is_drive: self.sidebar_section == SidebarSection::Drive,
            font_size: self.font_size,
            tabs,
        })
    }

    pub fn save_session(&self, cx: &App) {
        if !self.manages_session {
            return;
        }
        if let Some(session) = self.build_saved_session(cx) {
            session.save();
        }
    }

    fn schedule_save_session(&mut self, cx: &mut Context<Self>) {
        if !self.manages_session {
            return;
        }
        self.save_session_seq += 1;
        let seq = self.save_session_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let snapshot = this
                .update(cx, |ws, cx| {
                    if ws.save_session_seq != seq {
                        return None;
                    }
                    ws.build_saved_session(cx)
                })
                .ok()
                .flatten();
            if let Some(session) = snapshot {
                cx.background_executor()
                    .spawn(async move {
                        session.save();
                    })
                    .await;
            }
        })
        .detach();
    }

    fn open_close_prompt(
        &mut self,
        action: ClosePromptAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_prompt = Some(ClosePrompt {
            action,
            selected: ClosePromptChoice::Confirm,
        });
        self.close_prompt_focus.focus(window, cx);
        cx.notify();
    }

    fn dismiss_close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_prompt = None;
        if let Some(tab) = self.tabs.get(self.active_tab)
            && let Some(pane) = tab.panes.get(&tab.active_pane)
        {
            let fh = pane.read(cx).focus_handle(cx);
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    fn confirm_close(
        &mut self,
        action: ClosePromptAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_confirmed = true;
        self.close_prompt = None;
        self.save_session(cx);
        match action {
            ClosePromptAction::QuitApp => cx.quit(),
            ClosePromptAction::CloseWindow => window.remove_window(),
        }
    }

    fn active_markdown(&self) -> Option<Entity<MarkdownPane>> {
        self.tabs.get(self.active_tab)?.markdown.clone()
    }

    fn set_active_markdown(&mut self, md: Option<Entity<MarkdownPane>>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.markdown = md;
        }
    }

    fn has_dirty_markdown(&self, cx: &App) -> Option<String> {
        let md = self.active_markdown()?;
        let r = md.read(cx);
        r.is_dirty().then(|| r.file_name())
    }

    fn dirty_markdown_files(&self, cx: &App) -> Vec<String> {
        self.tabs
            .iter()
            .filter_map(|t| {
                let md = t.markdown.as_ref()?.read(cx);
                md.is_dirty().then(|| md.file_name())
            })
            .collect()
    }

    fn save_all_dirty_markdown(&self, cx: &mut Context<Self>) -> bool {
        let mut all_clean = true;
        for tab in &self.tabs {
            if let Some(md) = tab.markdown.clone() {
                let clean = md.update(cx, |pane, cx| {
                    if pane.is_dirty() {
                        pane.save_to_disk(cx);
                    }
                    !pane.is_dirty()
                });
                all_clean &= clean;
            }
        }
        all_clean
    }

    fn request_leave_markdown(
        &mut self,
        action: PendingMarkdownAction,
        cx: &mut Context<Self>,
    ) {
        let is_dirty = match &action {
            PendingMarkdownAction::CloseTab(idx) => self
                .tabs
                .get(*idx)
                .and_then(|t| t.markdown.as_ref())
                .is_some_and(|m| m.read(cx).is_dirty()),
            _ => self.has_dirty_markdown(cx).is_some(),
        };
        if is_dirty {
            self.unsaved_markdown_prompt = Some(action);
            self.pending_unsaved_md_focus = true;
            cx.notify();
            return;
        }
        self.perform_markdown_action(action, cx);
    }

    fn perform_markdown_action(
        &mut self,
        action: PendingMarkdownAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            PendingMarkdownAction::Close => {
                self.set_active_markdown(None);
                if let Some(pane) = self.active_pane_entity() {
                    pane.update(cx, |p, _| p.request_focus());
                }
                cx.notify();
            }
            PendingMarkdownAction::OpenFile(path) => {
                self.open_markdown_file_now(path, cx);
            }
            PendingMarkdownAction::CloseTab(idx) => {
                self.close_tab_now(idx, cx);
            }
        }
    }

    fn open_markdown_file(
        &mut self,
        path: PathBuf,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_markdown().is_some() {
            self.request_leave_markdown(PendingMarkdownAction::OpenFile(path), cx);
        } else {
            self.open_markdown_file_now(path, cx);
        }
    }

    fn open_markdown_file_now(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let font_size = self.font_size;
        let theme = self.theme;
        let side_by_side = self.markdown_side_by_side;
        let md = cx.new(|cx| {
            let mut m = MarkdownPane::open(path, theme, font_size, cx);
            m.set_side_by_side(side_by_side, cx);
            m
        });
        cx.subscribe(&md, |ws, _md, event: &MarkdownPaneEvent, cx| match event {
            MarkdownPaneEvent::CloseRequested => {
                ws.request_leave_markdown(PendingMarkdownAction::Close, cx);
            }
            MarkdownPaneEvent::OpenFile(path) => {
                ws.request_leave_markdown(PendingMarkdownAction::OpenFile(path.clone()), cx);
            }
            MarkdownPaneEvent::RunCommand(cmd) => {
                if !ws.markdown_side_by_side {
                    ws.markdown_side_by_side = true;
                    ws.sync_markdown_side_by_side(cx);
                }
                ws.run_in_active_pane(cmd, cx);
                cx.notify();
            }
            MarkdownPaneEvent::InsertCommand(cmd) => {
                if !ws.markdown_side_by_side {
                    ws.markdown_side_by_side = true;
                    ws.sync_markdown_side_by_side(cx);
                }
                ws.insert_in_active_pane(cmd, cx);
                cx.notify();
            }
            MarkdownPaneEvent::InsertPath(path_str) => {
                if !ws.markdown_side_by_side {
                    ws.markdown_side_by_side = true;
                    ws.sync_markdown_side_by_side(cx);
                }
                ws.insert_text_in_active_pane(&escape_shell_arg(path_str), cx);
                cx.notify();
            }
            MarkdownPaneEvent::ToggleSideBySide => {
                ws.markdown_side_by_side = !ws.markdown_side_by_side;
                ws.sync_markdown_side_by_side(cx);
                cx.notify();
            }
            MarkdownPaneEvent::Saved => {
                ws.drive_dir_cache.clear();
                cx.notify();
            }
        })
        .detach();
        self.set_active_markdown(Some(md));
        cx.notify();
    }

    fn sync_markdown_side_by_side(&mut self, cx: &mut Context<Self>) {
        let side = self.markdown_side_by_side;
        for tab in &self.tabs {
            if let Some(md) = &tab.markdown {
                md.update(cx, |m, cx| m.set_side_by_side(side, cx));
            }
        }
    }

    fn prompt_new_markdown_file(&mut self, base_dir: &str, cx: &mut Context<Self>) {
        if base_dir.is_empty() {
            return;
        }
        let dir = Path::new(base_dir);
        let mut filename = "notes.md".to_string();
        if dir.join(&filename).exists() {
            let mut n = 2usize;
            while dir.join(format!("notes-{n}.md")).exists() {
                n += 1;
            }
            filename = format!("notes-{n}.md");
        }
        self.drive_modal = Some(DriveModal::NewMarkdown {
            dir: base_dir.to_string(),
            filename,
        });
        self.pending_drive_modal_focus = true;
        cx.notify();
    }

    fn create_markdown_file_named(
        &mut self,
        base_dir: &str,
        raw_name: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut name = raw_name.trim().to_string();
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
            self.show_toast("Invalid filename — avoid /, \\, or ..", true, cx);
            return false;
        }
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".md") && !lower.ends_with(".markdown") {
            name.push_str(".md");
        }
        let candidate = Path::new(base_dir).join(&name);
        if candidate.exists() {
            self.show_toast(format!("{name} already exists"), true, cx);
            return false;
        }
        let template = format!(
            "# {}\n\nWrite your markdown here...\n",
            name.trim_end_matches(".md").trim_end_matches(".markdown")
        );
        if let Err(err) = crate::platform::atomic_write(&candidate, template.as_bytes()) {
            self.show_toast(format!("Failed to create {name}: {err}"), true, cx);
            return false;
        }
        self.drive_dir_cache.clear();
        self.drive_selected_path = Some(candidate.to_string_lossy().into_owned());
        self.show_toast(format!("Created {name}"), false, cx);
        if self.active_markdown().is_some() {
            self.request_leave_markdown(PendingMarkdownAction::OpenFile(candidate), cx);
        } else {
            self.open_markdown_file_now(candidate, cx);
        }
        true
    }

    pub fn on_window_should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close_confirmed
            || (!self.config.confirm_on_close && self.dirty_markdown_files(cx).is_empty())
        {
            self.save_session(cx);
            return true;
        }
        self.open_close_prompt(ClosePromptAction::CloseWindow, window, cx);
        false
    }

    fn add_tab(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        let (pane_id, pane) = self.spawn_pane(cwd, cx);
        pane.update(cx, |p, cx| p.set_active(true, cx));
        let mut panes = HashMap::new();
        panes.insert(pane_id, pane);
        let tab = Tab {
            id: self.next_tab_id,
            root: SplitNode::leaf(pane_id),
            panes,
            active_pane: pane_id,
            custom_title: None,
            zoomed_pane: None,
            markdown: None,
        };
        self.next_tab_id += 1;

        if let Some(prev_tab) = self.tabs.get(self.active_tab)
            && let Some(prev_pane) = prev_tab.panes.get(&prev_tab.active_pane)
        {
            prev_pane.update(cx, |p, cx| p.set_active(false, cx));
        }

        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.schedule_save_session(cx);
        cx.notify();
    }

    fn active_cwd(&self, cx: &Context<Self>) -> Option<PathBuf> {
        let tab = self.tabs.get(self.active_tab)?;
        let pane = tab.panes.get(&tab.active_pane)?;
        let cwd = pane.read(cx).cwd();
        (!cwd.is_empty()).then(|| PathBuf::from(cwd))
    }

    fn focus_pane_by_id(&mut self, pane_id: PaneId, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if !tab.panes.contains_key(&pane_id) {
            return;
        }
        let prev_id = tab.active_pane;
        if prev_id != pane_id {
            if let Some(prev) = tab.panes.get(&prev_id) {
                prev.update(cx, |p, cx| p.set_active(false, cx));
            }
            tab.active_pane = pane_id;
            if let Some(next) = tab.panes.get(&pane_id) {
                next.update(cx, |p, cx| p.set_active(true, cx));
            }
            cx.notify();
        }
    }

    fn toggle_pane_mode(&mut self, pane_id: PaneId, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab)
            && let Some(pane) = tab.panes.get(&pane_id)
        {
            pane.update(cx, |p, cx| p.toggle_mode(cx));
        }
    }

    fn select_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() || idx == self.active_tab {
            return;
        }
        if let Some(prev_tab) = self.tabs.get(self.active_tab)
            && let Some(prev_pane) = prev_tab.panes.get(&prev_tab.active_pane)
        {
            prev_pane.update(cx, |p, cx| p.set_active(false, cx));
        }
        self.active_tab = idx;
        if let Some(next_tab) = self.tabs.get(self.active_tab) {
            for p in next_tab.panes.values() {
                p.update(cx, |pane, cx| pane.ensure_spawned(cx));
            }
            if let Some(next_pane) = next_tab.panes.get(&next_tab.active_pane) {
                next_pane.update(cx, |p, cx| {
                    p.set_active(true, cx);
                    p.request_focus();
                });
            }
        }
        self.schedule_save_session(cx);
        cx.notify();
    }

    fn close_tab_at(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.open_close_prompt(ClosePromptAction::CloseWindow, window, cx);
            return;
        }
        if self
            .tabs
            .get(idx)
            .and_then(|t| t.markdown.as_ref())
            .is_some_and(|m| m.read(cx).is_dirty())
        {
            self.request_leave_markdown(PendingMarkdownAction::CloseTab(idx), cx);
            return;
        }
        self.close_tab_now(idx, cx);
    }

    fn close_tab_now(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() || self.tabs.len() == 1 {
            return;
        }
        self.tabs.remove(idx);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        }
        if let Some(tab) = self.tabs.get(self.active_tab)
            && let Some(pane) = tab.panes.get(&tab.active_pane)
        {
            pane.update(cx, |p, cx| {
                p.set_active(true, cx);
                p.request_focus();
            });
        }
        self.schedule_save_session(cx);
        cx.notify();
    }

    fn split_active(&mut self, direction: SplitDirection, cx: &mut Context<Self>) {
        let cwd = self.active_cwd(cx);
        let (new_id, new_pane) = self.spawn_pane(cwd, cx);
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let target = tab.active_pane;
        if tab.root.split(target, new_id, direction) {
            if let Some(prev) = tab.panes.get(&target) {
                prev.update(cx, |p, cx| p.set_active(false, cx));
            }
            new_pane.update(cx, |p, cx| p.set_active(true, cx));
            tab.panes.insert(new_id, new_pane);
            tab.active_pane = new_id;
            self.schedule_save_session(cx);
            cx.notify();
        }
    }

    // Actions
    fn on_new_window(&mut self, _: &NewWindow, _window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.active_cwd(cx);
        crate::open_termite_window(cx, false, cwd, None);
    }

    fn on_open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        if self.settings_open {
            self.settings_font_draft = self.config.font_family.clone().unwrap_or_default();
            self.settings_shell_draft = self.config.shell.clone().unwrap_or_default();
            self.settings_editing = None;
            self.settings_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn on_toggle_zoom_pane(
        &mut self,
        _: &ToggleZoomPane,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && tab.root.pane_count() > 1
        {
            if tab.zoomed_pane == Some(tab.active_pane) {
                tab.zoomed_pane = None;
            } else {
                tab.zoomed_pane = Some(tab.active_pane);
            }
            cx.notify();
        }
    }

    fn close_pane_by_id(
        &mut self,
        target: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        match tab.root.close(target) {
            CloseResult::ClosedRoot => {
                let idx = self.active_tab;
                self.close_tab_at(idx, window, cx);
            }
            CloseResult::Removed { next_focus } => {
                tab.panes.remove(&target);
                if tab.zoomed_pane == Some(target) || tab.root.pane_count() <= 1 {
                    tab.zoomed_pane = None;
                }
                tab.active_pane = next_focus;
                if let Some(pane) = tab.panes.get(&next_focus) {
                    pane.update(cx, |p, cx| {
                        p.set_active(true, cx);
                        p.request_focus();
                    });
                }
                self.schedule_save_session(cx);
                cx.notify();
            }
            CloseResult::NotFound => {}
        }
    }

    fn on_new_tab(&mut self, _: &NewTab, _window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.active_cwd(cx);
        self.add_tab(cwd, cx);
    }

    fn on_close_pane(&mut self, _: &ClosePane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(md) = self.active_markdown()
            && (!self.markdown_side_by_side
                || md.read(cx).focus_handle(cx).contains_focused(window, cx))
        {
            self.request_leave_markdown(PendingMarkdownAction::Close, cx);
            return;
        }
        let Some(target) = self.tabs.get(self.active_tab).map(|t| t.active_pane) else {
            return;
        };
        self.close_pane_by_id(target, window, cx);
    }

    fn on_split_right(&mut self, _: &SplitRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.split_active(SplitDirection::Horizontal, cx);
    }

    fn on_split_down(&mut self, _: &SplitDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.split_active(SplitDirection::Vertical, cx);
    }

    fn on_focus_next_pane(&mut self, _: &FocusNextPane, _window: &mut Window, cx: &mut Context<Self>) {
        let next = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.root.next_pane(t.active_pane));
        if let Some(id) = next {
            self.focus_pane_by_id(id, cx);
        }
    }

    fn on_focus_prev_pane(&mut self, _: &FocusPrevPane, _window: &mut Window, cx: &mut Context<Self>) {
        let prev = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.root.prev_pane(t.active_pane));
        if let Some(id) = prev {
            self.focus_pane_by_id(id, cx);
        }
    }

    fn on_next_tab(&mut self, _: &NextTab, _window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() > 1 {
            self.select_tab((self.active_tab + 1) % self.tabs.len(), cx);
        }
    }

    fn on_prev_tab(&mut self, _: &PrevTab, _window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() > 1 {
            self.select_tab((self.active_tab + self.tabs.len() - 1) % self.tabs.len(), cx);
        }
    }

    fn on_clear_pane(&mut self, _: &ClearPane, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab)
            && let Some(pane) = tab.panes.get(&tab.active_pane)
        {
            pane.update(cx, |p, cx| p.clear(cx));
        }
    }

    fn on_toggle_mode(&mut self, _: &ToggleMode, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let active = tab.active_pane;
            self.toggle_pane_mode(active, cx);
        }
    }

    fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.schedule_save_session(cx);
        cx.notify();
    }

    fn on_toggle_shortcuts(&mut self, _: &ToggleShortcuts, _window: &mut Window, cx: &mut Context<Self>) {
        self.shortcuts_open = !self.shortcuts_open;
        cx.notify();
    }

    fn on_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(md) = self.active_markdown()
            && (!self.markdown_side_by_side
                || md.read(cx).focus_handle(cx).contains_focused(window, cx))
        {
            md.update(cx, |m, cx| m.open_find(window, cx));
        } else if let Some(pane) = self.active_pane_entity() {
            pane.update(cx, |p, cx| p.open_find(window, cx));
        }
    }

    fn dock_tab_into_split(
        &mut self,
        dragged_tab_id: u64,
        zone: DockZone,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.len() < 2 {
            return;
        }
        let Some(dragged_idx) = self.tabs.iter().position(|t| t.id == dragged_tab_id) else {
            return;
        };
        let target_idx = if self.active_tab != dragged_idx {
            self.active_tab
        } else if dragged_idx == 0 {
            1
        } else {
            dragged_idx - 1
        };
        let target_tab_id = self.tabs[target_idx].id;

        let dragged = self.tabs.remove(dragged_idx);
        let Some(new_target_idx) = self.tabs.iter().position(|t| t.id == target_tab_id) else {
            return;
        };

        let target = &mut self.tabs[new_target_idx];
        let old_target_root = std::mem::replace(&mut target.root, SplitNode::leaf(0));
        target.root = match zone {
            DockZone::Left => SplitNode::Split {
                direction: SplitDirection::Horizontal,
                ratio: 0.5,
                first: Box::new(dragged.root),
                second: Box::new(old_target_root),
            },
            DockZone::Right => SplitNode::Split {
                direction: SplitDirection::Horizontal,
                ratio: 0.5,
                first: Box::new(old_target_root),
                second: Box::new(dragged.root),
            },
            DockZone::Top => SplitNode::Split {
                direction: SplitDirection::Vertical,
                ratio: 0.5,
                first: Box::new(dragged.root),
                second: Box::new(old_target_root),
            },
            DockZone::Bottom => SplitNode::Split {
                direction: SplitDirection::Vertical,
                ratio: 0.5,
                first: Box::new(old_target_root),
                second: Box::new(dragged.root),
            },
        };

        let prev_active_pane = target.active_pane;
        if let Some(prev) = target.panes.get(&prev_active_pane) {
            prev.update(cx, |p, cx| p.set_active(false, cx));
        }
        for (pid, pane) in dragged.panes {
            pane.update(cx, |p, cx| p.ensure_spawned(cx));
            target.panes.insert(pid, pane);
        }
        if target.markdown.is_none() {
            target.markdown = dragged.markdown;
        }
        target.active_pane = dragged.active_pane;
        if let Some(next) = target.panes.get(&target.active_pane) {
            next.update(cx, |p, cx| {
                p.set_active(true, cx);
                p.request_focus();
            });
        }

        self.active_tab = new_target_idx;
        self.schedule_save_session(cx);
        cx.notify();
    }

    fn active_pane_entity(&self) -> Option<Entity<TerminalPane>> {
        let tab = self.tabs.get(self.active_tab)?;
        tab.panes.get(&tab.active_pane).cloned()
    }

    fn insert_in_active_pane(&mut self, cmd: &str, cx: &mut Context<Self>) {
        if let Some(pane) = self.active_pane_entity() {
            pane.update(cx, |p, cx| p.insert_command(cmd, cx));
        }
    }

    fn insert_text_in_active_pane(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(pane) = self.active_pane_entity() {
            pane.update(cx, |p, cx| p.insert_text(text, cx));
        }
    }

    fn run_in_active_pane(&mut self, cmd: &str, cx: &mut Context<Self>) {
        if let Some(pane) = self.active_pane_entity() {
            pane.update(cx, |p, cx| p.run_command(cmd, cx));
        }
    }

    fn save_active_workflow(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.active_pane_entity() else {
            return;
        };
        let draft = pane.read(cx).current_draft(cx);
        let cmd = if !draft.trim().is_empty() {
            draft
        } else if let Some(last) = pane.read(cx).last_command() {
            last
        } else {
            return;
        };
        let name = cmd.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
        self.drive
            .add_workflow(name.clone(), cmd, "Saved from terminal".to_string());
        self.show_toast(format!("Saved workflow \"{name}\""), false, cx);
        cx.notify();
    }

    fn apply_font_size(&mut self, next: f32, cx: &mut Context<Self>) {
        let clamped = next.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if (clamped - self.font_size).abs() < 0.01 {
            return;
        }
        self.font_size = clamped;
        self.config.font_size = clamped;
        for tab in &self.tabs {
            for pane in tab.panes.values() {
                pane.update(cx, |p, cx| p.set_font_size(clamped, cx));
            }
            if let Some(md) = &tab.markdown {
                md.update(cx, |m, cx| m.set_font_size(clamped, cx));
            }
        }
        self.persist_config_bg(cx);
        self.schedule_save_session(cx);
        cx.notify();
    }

    fn on_zoom_in(&mut self, _: &ZoomIn, _window: &mut Window, cx: &mut Context<Self>) {
        self.apply_font_size(self.font_size + 1.0, cx);
    }

    fn on_zoom_out(&mut self, _: &ZoomOut, _window: &mut Window, cx: &mut Context<Self>) {
        self.apply_font_size(self.font_size - 1.0, cx);
    }

    fn on_zoom_reset(&mut self, _: &ZoomReset, _window: &mut Window, cx: &mut Context<Self>) {
        self.apply_font_size(DEFAULT_FONT_SIZE, cx);
    }

    fn on_quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_confirmed
            || (!self.config.confirm_on_close && self.dirty_markdown_files(cx).is_empty())
        {
            self.save_session(cx);
            cx.quit();
            return;
        }
        self.open_close_prompt(ClosePromptAction::QuitApp, window, cx);
    }

    /// Width the sidebar currently occupies: zero when closed, otherwise the chosen
    /// width limited to what fits in the window.
    fn visible_sidebar_width(&self, window: &Window) -> f32 {
        if self.sidebar_open {
            clamp_sidebar_width(self.sidebar_width, f32::from(window.viewport_size().width))
        } else {
            0.0
        }
    }

    fn on_root_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(offset) = self.sidebar_drag_offset {
            if event.pressed_button == Some(MouseButton::Left) {
                self.sidebar_width = clamp_sidebar_width(
                    f32::from(event.position.x) + offset,
                    f32::from(window.viewport_size().width),
                );
            } else {
                self.sidebar_drag_offset = None;
            }
            cx.notify();
            return;
        }

        if let Some(drag) = &self.resize_drag {
            let delta = match drag.direction {
                SplitDirection::Horizontal => f32::from(event.position.x - drag.start_pos.x),
                SplitDirection::Vertical => f32::from(event.position.y - drag.start_pos.y),
            };
            let next_ratio = drag.start_ratio + delta / drag.container_extent.max(100.0);
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.root.set_ratio_at_path(&drag.path, next_ratio);
                cx.notify();
            }
            return;
        }

        let Some(mut drag) = self.tab_drag.take() else {
            return;
        };
        drag.current_pos = event.position;
        let dx = f32::from(drag.current_pos.x - drag.start_pos.x);
        let dy = f32::from(drag.current_pos.y - drag.start_pos.y);
        if !drag.active && (dx.abs() > 6.0 || dy.abs() > 6.0) {
            drag.active = true;
        }

        if drag.active && self.tabs.len() > 1 {
            let y = f32::from(drag.current_pos.y);
            if y <= TAB_BAR_HEIGHT + 8.0 {
                drag.dock_zone = None;
                if let Some(idx) = self.tabs.iter().position(|t| t.id == drag.tab_id) {
                    let active_id = self.tabs[self.active_tab].id;
                    if dx >= 68.0 && idx + 1 < self.tabs.len() {
                        self.tabs.swap(idx, idx + 1);
                        drag.start_pos.x += px(68.0);
                        self.tab_reordered = true;
                    } else if dx <= -68.0 && idx > 0 {
                        self.tabs.swap(idx, idx - 1);
                        drag.start_pos.x -= px(68.0);
                        self.tab_reordered = true;
                    }
                    if let Some(new_active) = self.tabs.iter().position(|t| t.id == active_id) {
                        self.active_tab = new_active;
                    }
                }
            } else {
                let vp = window.viewport_size();
                let sidebar_w = self.visible_sidebar_width(window);
                let term_w = (f32::from(vp.width) - sidebar_w).max(100.0);
                let term_h = (f32::from(vp.height) - TAB_BAR_HEIGHT).max(100.0);
                let nx = ((f32::from(drag.current_pos.x) - sidebar_w) / term_w).clamp(0.0, 1.0);
                let ny = ((y - TAB_BAR_HEIGHT) / term_h).clamp(0.0, 1.0);

                let dl = nx;
                let dr = 1.0 - nx;
                let dt = ny;
                let db = 1.0 - ny;
                let min_d = dl.min(dr).min(dt).min(db);
                drag.dock_zone = Some(if (min_d - dl).abs() < f32::EPSILON {
                    DockZone::Left
                } else if (min_d - dr).abs() < f32::EPSILON {
                    DockZone::Right
                } else if (min_d - dt).abs() < f32::EPSILON {
                    DockZone::Top
                } else {
                    DockZone::Bottom
                });
            }
        }

        self.tab_drag = Some(drag);
        cx.notify();
    }

    fn on_root_mouse_up(
        &mut self,
        _: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut should_save = self.resize_drag.take().is_some();
        if self.sidebar_drag_offset.take().is_some() {
            should_save = true;
            cx.notify();
        }
        if self.tab_reordered {
            self.tab_reordered = false;
            should_save = true;
        }
        if let Some(drag) = self.tab_drag.take() {
            if drag.active
                && let Some(zone) = drag.dock_zone
            {
                self.dock_tab_into_split(drag.tab_id, zone, cx);
                return;
            }
            cx.notify();
        }
        if should_save {
            self.schedule_save_session(cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_split_node(
        &self,
        node: &SplitNode,
        panes: &HashMap<PaneId, Entity<TerminalPane>>,
        active_pane: PaneId,
        has_multiple: bool,
        is_zoomed: bool,
        path: Vec<bool>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match node {
            SplitNode::Leaf(pane_id) => {
                let pid = *pane_id;
                let is_active = pid == active_pane;
                let border_color = if has_multiple && is_active {
                    self.theme.border_focus
                } else {
                    self.theme.border_subtle
                };
                let mut container = div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden();
                if has_multiple {
                    container = container.border_1().border_color(border_color);
                    let (pane_title, pane_cwd, running) = panes
                        .get(&pid)
                        .map(|p| {
                            let pr = p.read(cx);
                            (pr.tab_title(), shorten_home(&pr.cwd()), pr.is_running())
                        })
                        .unwrap_or_else(|| ("pane".to_string(), String::new(), false));
                    let header_label = if pane_cwd.is_empty() {
                        pane_title
                    } else {
                        pane_cwd
                    };
                    container = container.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .h(px(24.0))
                            .w_full()
                            .px(px(8.0))
                            .bg(self.theme.bg_surface)
                            .border_b_1()
                            .border_color(self.theme.border_subtle)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.focus_pane_by_id(pid, cx);
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div().size(px(6.0)).rounded_full().flex_shrink_0().bg(
                                            if running {
                                                self.theme.accent
                                            } else if is_active {
                                                self.theme.success
                                            } else {
                                                self.theme.text_muted
                                            },
                                        ),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono_font_family())
                                            .text_size(px(10.5))
                                            .text_color(if is_active {
                                                self.theme.text_primary
                                            } else {
                                                self.theme.text_secondary
                                            })
                                            .truncate()
                                            .child(header_label),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .id(("pane-zoom-btn", pid))
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(3.0))
                                            .text_size(px(10.0))
                                            .text_color(if is_zoomed {
                                                self.theme.accent_text
                                            } else {
                                                self.theme.text_muted
                                            })
                                            .bg(if is_zoomed {
                                                self.theme.accent_fill()
                                            } else {
                                                gpui::rgba(0x00000000)
                                            })
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(|s| {
                                                s.bg(self.theme.hover_overlay())
                                                    .text_color(self.theme.text_primary)
                                            })
                                            .tooltip(hint_tooltip(
                                                if is_zoomed {
                                                    "Unzoom Pane"
                                                } else {
                                                    "Zoom Pane"
                                                },
                                                Some(shortcuts::ZOOM_PANE),
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                if let Some(tab) =
                                                    this.tabs.get_mut(this.active_tab)
                                                {
                                                    if tab.zoomed_pane == Some(pid) {
                                                        tab.zoomed_pane = None;
                                                    } else {
                                                        tab.active_pane = pid;
                                                        tab.zoomed_pane = Some(pid);
                                                    }
                                                    cx.notify();
                                                }
                                            }))
                                            .child(if is_zoomed { "Unzoom" } else { "Zoom" }),
                                    )
                                    .child(
                                        div()
                                            .id(("pane-close-btn", pid))
                                            .px(px(4.0))
                                            .rounded(px(3.0))
                                            .text_size(px(12.0))
                                            .text_color(self.theme.text_muted)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(|s| {
                                                s.bg(self.theme.hover_overlay())
                                                    .text_color(self.theme.danger)
                                            })
                                            .tooltip(hint_tooltip(
                                                "Close Pane",
                                                Some(shortcuts::CLOSE_PANE),
                                            ))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.close_pane_by_id(pid, window, cx);
                                            }))
                                            .child("×"),
                                    ),
                            ),
                    );
                }
                if let Some(pane) = panes.get(pane_id) {
                    container = container.child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_hidden()
                            .child(pane.clone()),
                    );
                }
                container.into_any_element()
            }
            SplitNode::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let mut first_path = path.clone();
                first_path.push(false);
                let mut second_path = path.clone();
                second_path.push(true);

                let first_el = self.render_split_node(
                    first,
                    panes,
                    active_pane,
                    has_multiple,
                    is_zoomed,
                    first_path,
                    cx,
                );
                let second_el = self.render_split_node(
                    second,
                    panes,
                    active_pane,
                    has_multiple,
                    is_zoomed,
                    second_path,
                    cx,
                );

                let divider_path = path.clone();
                let dir = *direction;
                let start_ratio = *ratio;

                let divider = match dir {
                    SplitDirection::Horizontal => div()
                        .id(SharedString::from(format!("div-h-{}", path_key(&divider_path))))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(5.0))
                        .h_full()
                        .flex_shrink_0()
                        .cursor(CursorStyle::ResizeLeftRight)
                        .bg(self.theme.bg_window)
                        .hover(|s| s.bg(self.theme.border_focus))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, window, _cx| {
                                let extent = compute_container_extent(
                                    &this.tabs[this.active_tab].root,
                                    &divider_path,
                                    dir,
                                    window.viewport_size(),
                                    this.visible_sidebar_width(window),
                                );
                                this.resize_drag = Some(ResizeDrag {
                                    path: divider_path.clone(),
                                    direction: dir,
                                    start_pos: ev.position,
                                    start_ratio,
                                    container_extent: extent,
                                });
                            }),
                        )
                        .child(div().w(px(1.0)).h_full().bg(self.theme.border_subtle)),
                    SplitDirection::Vertical => div()
                        .id(SharedString::from(format!("div-v-{}", path_key(&divider_path))))
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(5.0))
                        .w_full()
                        .flex_shrink_0()
                        .cursor(CursorStyle::ResizeUpDown)
                        .bg(self.theme.bg_window)
                        .hover(|s| s.bg(self.theme.border_focus))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, window, _cx| {
                                let extent = compute_container_extent(
                                    &this.tabs[this.active_tab].root,
                                    &divider_path,
                                    dir,
                                    window.viewport_size(),
                                    this.visible_sidebar_width(window),
                                );
                                this.resize_drag = Some(ResizeDrag {
                                    path: divider_path.clone(),
                                    direction: dir,
                                    start_pos: ev.position,
                                    start_ratio,
                                    container_extent: extent,
                                });
                            }),
                        )
                        .child(div().h(px(1.0)).w_full().bg(self.theme.border_subtle)),
                };

                let first_box = match dir {
                    SplitDirection::Horizontal => div()
                        .flex()
                        .h_full()
                        .min_w_0()
                        .flex_basis(relative(*ratio))
                        .overflow_hidden()
                        .child(first_el),
                    SplitDirection::Vertical => div()
                        .flex()
                        .w_full()
                        .min_h_0()
                        .flex_basis(relative(*ratio))
                        .overflow_hidden()
                        .child(first_el),
                };

                let second_box = div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(second_el);

                let wrapper = match dir {
                    SplitDirection::Horizontal => div().flex().flex_row().size_full().min_w_0().min_h_0(),
                    SplitDirection::Vertical => div().flex().flex_col().size_full().min_w_0().min_h_0(),
                };

                wrapper
                    .child(first_box)
                    .child(divider)
                    .child(second_box)
                    .into_any_element()
            }
        }
    }
}

fn path_key(path: &[bool]) -> String {
    if path.is_empty() {
        return "root".to_string();
    }
    path.iter().map(|b| if *b { '1' } else { '0' }).collect()
}

fn clamp_sidebar_width(width: f32, viewport_width: f32) -> f32 {
    let max = (viewport_width - MIN_CONTENT_WIDTH).clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
    width.clamp(MIN_SIDEBAR_WIDTH, max)
}

fn compute_container_extent(
    root: &SplitNode,
    target_path: &[bool],
    target_dir: SplitDirection,
    viewport: gpui::Size<Pixels>,
    sidebar_w: f32,
) -> f32 {
    let mut w = (f32::from(viewport.width) - sidebar_w).max(100.0);
    let mut h = (f32::from(viewport.height) - TAB_BAR_HEIGHT).max(100.0);
    let mut cursor = root;
    for &go_second in target_path {
        if let SplitNode::Split {
            direction,
            ratio,
            first,
            second,
        } = cursor
        {
            let share = if go_second { 1.0 - *ratio } else { *ratio };
            match direction {
                SplitDirection::Horizontal => w *= share,
                SplitDirection::Vertical => h *= share,
            }
            cursor = if go_second { second } else { first };
        } else {
            break;
        }
    }
    match target_dir {
        SplitDirection::Horizontal => w.max(100.0),
        SplitDirection::Vertical => h.max(100.0),
    }
}


impl Render for TermiteWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_unsaved_md_focus {
            self.pending_unsaved_md_focus = false;
            self.unsaved_markdown_focus.focus(window, cx);
        }
        if self.pending_rename_tab_focus {
            self.pending_rename_tab_focus = false;
            self.rename_tab_focus.focus(window, cx);
        }
        if self.pending_drive_modal_focus {
            self.pending_drive_modal_focus = false;
            self.drive_modal_focus.focus(window, cx);
        }
        let sidebar = self.sidebar_open.then(|| self.render_sidebar(window, cx));
        let tab_bar = self.render_tab_bar(window, cx);
        let vp_w = f32::from(window.viewport_size().width);
        let active_md = self.active_markdown();
        let body = if let Some((root, panes, active_pane, zoomed_pane)) =
            self.tabs.get(self.active_tab).map(|tab| {
                (
                    tab.root.clone(),
                    tab.panes.clone(),
                    tab.active_pane,
                    tab.zoomed_pane,
                )
            })
        {
            let has_multiple = root.pane_count() > 1;
            let (render_root, is_zoomed) = if has_multiple
                && let Some(z_id) = zoomed_pane
                && panes.contains_key(&z_id)
            {
                (SplitNode::Leaf(z_id), true)
            } else {
                (root, false)
            };
            if let Some(md) = active_md {
                if self.markdown_side_by_side && vp_w >= 760.0 {
                    let term_el = self.render_split_node(
                        &render_root,
                        &panes,
                        active_pane,
                        has_multiple,
                        is_zoomed,
                        Vec::new(),
                        cx,
                    );
                    div()
                        .flex()
                        .flex_row()
                        .size_full()
                        .min_w_0()
                        .min_h_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_hidden()
                                .child(term_el),
                        )
                        .child(div().w(px(1.0)).h_full().bg(self.theme.border_subtle))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(340.0))
                                .h_full()
                                .overflow_hidden()
                                .child(md),
                        )
                        .into_any_element()
                } else {
                    md.into_any_element()
                }
            } else {
                self.render_split_node(
                    &render_root,
                    &panes,
                    active_pane,
                    has_multiple,
                    is_zoomed,
                    Vec::new(),
                    cx,
                )
            }
        } else {
            div().size_full().into_any_element()
        };

        let dock_preview = self
            .tab_drag
            .as_ref()
            .filter(|d| d.active && self.tabs.len() > 1)
            .and_then(|d| d.dock_zone)
            .map(|zone| {
                let mut zone_box = div()
                    .absolute()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(self.theme.accent_fill())
                    .border_2()
                    .border_color(self.theme.accent)
                    .rounded(px(6.0))
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(self.theme.bg_elevated)
                            .border_1()
                            .border_color(self.theme.accent)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_primary)
                            .child(zone.label()),
                    );
                zone_box = match zone {
                    DockZone::Left => zone_box.left(px(6.0)).top(px(6.0)).bottom(px(6.0)).w(relative(0.49)),
                    DockZone::Right => zone_box.right(px(6.0)).top(px(6.0)).bottom(px(6.0)).w(relative(0.49)),
                    DockZone::Top => zone_box.top(px(6.0)).left(px(6.0)).right(px(6.0)).h(relative(0.49)),
                    DockZone::Bottom => zone_box.bottom(px(6.0)).left(px(6.0)).right(px(6.0)).h(relative(0.49)),
                };
                deferred(zone_box).into_any_element()
            });

        let drag_pill = self
            .tab_drag
            .as_ref()
            .filter(|d| d.active)
            .map(|d| {
                let action_text = match d.dock_zone {
                    Some(zone) if self.tabs.len() > 1 => format!("→ {}", zone.label()),
                    _ if self.tabs.len() > 1 => "Reorder or drag to edge to split".to_string(),
                    _ => "Open another tab to split".to_string(),
                };
                deferred(
                    div()
                        .absolute()
                        .left(d.current_pos.x + px(14.0))
                        .top(d.current_pos.y + px(14.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(9.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(self.theme.bg_elevated)
                        .border_1()
                        .border_color(self.theme.accent)
                        .shadow_lg()
                        .child(
                            div()
                                .font_family(mono_font_family())
                                .text_size(px(11.0))
                                .text_color(self.theme.text_primary)
                                .child(d.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(self.theme.accent_text)
                                .child(action_text),
                        ),
                )
                .into_any_element()
            });

        let shortcuts_overlay = self
            .shortcuts_open
            .then(|| self.render_shortcuts_overlay(cx));
        let settings_overlay = self
            .settings_open
            .then(|| self.render_settings_overlay(cx));
        let drive_modal_overlay = self
            .drive_modal
            .clone()
            .map(|modal| self.render_drive_modal_overlay(modal, cx));
        let unsaved_md_overlay = self
            .unsaved_markdown_prompt
            .clone()
            .map(|action| self.render_unsaved_markdown_overlay(action, cx));
        let close_prompt_overlay = self
            .close_prompt
            .map(|prompt| self.render_close_prompt_overlay(prompt, cx));
        let toast_overlay = self
            .toast
            .as_ref()
            .map(|t| self.render_toast_overlay(t, cx));

        let root = div()
            .relative()
            .flex()
            .flex_row()
            .size_full()
            .bg(self.theme.bg_window)
            .font_family(ui_font_family())
            .text_color(self.theme.text_primary)
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                    if this.close_prompt.is_some() {
                        this.dismiss_close_prompt(window, cx);
                        cx.stop_propagation();
                    } else if this.unsaved_markdown_prompt.is_some() {
                        this.unsaved_markdown_prompt = None;
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.drive_modal.is_some() {
                        this.drive_modal = None;
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.settings_open {
                        if this.settings_editing.take().is_none() {
                            this.settings_open = false;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.shortcuts_open {
                        this.shortcuts_open = false;
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.renaming_tab.is_some() {
                        this.renaming_tab = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(Self::on_new_window))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_toggle_zoom_pane))
            .on_action(cx.listener(Self::on_new_tab))
            .on_action(cx.listener(Self::on_close_pane))
            .on_action(cx.listener(Self::on_split_right))
            .on_action(cx.listener(Self::on_split_down))
            .on_action(cx.listener(Self::on_focus_next_pane))
            .on_action(cx.listener(Self::on_focus_prev_pane))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_prev_tab))
            .on_action(cx.listener(|this, _: &SelectTab1, _, cx| this.select_tab(0, cx)))
            .on_action(cx.listener(|this, _: &SelectTab2, _, cx| this.select_tab(1, cx)))
            .on_action(cx.listener(|this, _: &SelectTab3, _, cx| this.select_tab(2, cx)))
            .on_action(cx.listener(|this, _: &SelectTab4, _, cx| this.select_tab(3, cx)))
            .on_action(cx.listener(|this, _: &SelectTab5, _, cx| this.select_tab(4, cx)))
            .on_action(cx.listener(|this, _: &SelectTab6, _, cx| this.select_tab(5, cx)))
            .on_action(cx.listener(|this, _: &SelectTab7, _, cx| this.select_tab(6, cx)))
            .on_action(cx.listener(|this, _: &SelectTab8, _, cx| this.select_tab(7, cx)))
            .on_action(cx.listener(|this, _: &SelectTab9, _, cx| this.select_tab(8, cx)))
            .on_action(cx.listener(Self::on_clear_pane))
            .on_action(cx.listener(Self::on_toggle_mode))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_toggle_shortcuts))
            .on_action(cx.listener(Self::on_find))
            .on_action(cx.listener(Self::on_zoom_in))
            .on_action(cx.listener(Self::on_zoom_out))
            .on_action(cx.listener(Self::on_zoom_reset))
            .on_action(cx.listener(Self::on_quit))
            .on_mouse_move(cx.listener(Self::on_root_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_root_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_root_mouse_up))
            .children(sidebar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(tab_bar)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_hidden()
                            .child(body)
                            .children(dock_preview),
                    ),
            )
            .children(drag_pill)
            .children(shortcuts_overlay)
            .children(settings_overlay)
            .children(drive_modal_overlay)
            .children(unsaved_md_overlay)
            .children(close_prompt_overlay)
            .children(toast_overlay);

        #[cfg(target_os = "linux")]
        let root = if let Decorations::Client { tiling } = window.window_decorations() {
            root.border_color(self.theme.border_subtle)
                .when(!tiling.top, |el| el.border_t_1())
                .when(!tiling.bottom, |el| el.border_b_1())
                .when(!tiling.left, |el| el.border_l_1())
                .when(!tiling.right, |el| el.border_r_1())
                .children(self.render_linux_resize_handles(tiling))
        } else {
            root
        };

        #[cfg(not(target_os = "linux"))]
        let _ = window;

        root
    }
}
