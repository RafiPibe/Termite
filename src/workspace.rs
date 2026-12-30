//! Workspace view managing tabs, recursive split panes, divider drag resizing,
//! and global keyboard actions.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    App, ClickEvent, Context, CursorStyle, Entity, FocusHandle, Focusable, FontWeight, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, Rgba, SharedString,
    Window, actions, deferred, div, prelude::*, px, relative, svg,
};

use crate::assets::{
    ARROW_UP_SVG, CHEVRON_DOWN_SVG, CHEVRON_RIGHT_SVG, FILE_SVG, FOLDER_OPEN_SVG, FOLDER_SVG,
    REFRESH_SVG,
};
#[cfg(not(target_os = "macos"))]
use crate::assets::{WIN_CLOSE_SVG, WIN_MAXIMIZE_SVG, WIN_MINIMIZE_SVG, WIN_RESTORE_SVG};
#[cfg(target_os = "linux")]
use gpui::{Decorations, ResizeEdge, WindowButton};
#[cfg(target_os = "windows")]
use gpui::WindowControlArea;
use crate::completions::ProjectContext;
use crate::drive::{DirEntryItem, DriveStore, ExplorerTreeRow};
use crate::markdown_editor::{MarkdownPane, MarkdownPaneEvent};
use crate::pane::{PaneEvent, PaneViewMode, TerminalPane};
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
}

impl Tab {
    fn title(&self, cx: &Context<TermiteWorkspace>) -> String {
        self.panes
            .get(&self.active_pane)
            .map(|p| p.read(cx).tab_title())
            .unwrap_or_else(|| "termite".to_string())
    }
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

pub struct TermiteWorkspace {
    tabs: Vec<Tab>,
    active_tab: usize,
    next_tab_id: u64,
    next_pane_id: PaneId,
    font_size: f32,
    theme: Theme,
    resize_drag: Option<ResizeDrag>,
    sidebar_open: bool,
    sidebar_width: f32,
    /// Distance from the pointer to the sidebar's right edge while it is being dragged.
    sidebar_drag_offset: Option<f32>,
    sidebar_section: SidebarSection,
    drive: DriveStore,
    drive_root_collapsed: bool,
    drive_expanded_dirs: HashSet<String>,
    drive_selected_path: Option<String>,
    drive_dir_cache: HashMap<String, (Instant, Vec<DirEntryItem>)>,
    project_ctx_cache: Option<(String, Instant, ProjectContext)>,
    open_notebook_id: Option<u64>,
    tab_drag: Option<TabDrag>,
    shortcuts_open: bool,
    open_markdown: Option<Entity<MarkdownPane>>,
    close_prompt: Option<ClosePrompt>,
    close_prompt_focus: FocusHandle,
    close_confirmed: bool,
}

impl TermiteWorkspace {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut ws = Self {
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            next_pane_id: 1,
            font_size: DEFAULT_FONT_SIZE,
            theme: Theme::default(),
            resize_drag: None,
            sidebar_open: true,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_drag_offset: None,
            sidebar_section: SidebarSection::Sessions,
            drive: DriveStore::load(),
            drive_root_collapsed: false,
            drive_expanded_dirs: HashSet::new(),
            drive_selected_path: None,
            drive_dir_cache: HashMap::new(),
            project_ctx_cache: None,
            open_notebook_id: None,
            tab_drag: None,
            shortcuts_open: false,
            open_markdown: None,
            close_prompt: None,
            close_prompt_focus: cx.focus_handle(),
            close_confirmed: false,
        };
        ws.restore_or_init(cx);
        cx.on_app_quit(|this, cx| {
            this.save_session(cx);
            async {}
        })
        .detach();
        ws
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
                ws.save_session(cx);
                cx.notify();
            }
            PaneEvent::StateChanged => {
                ws.save_session(cx);
            }
        })
        .detach();
    }

    fn spawn_pane(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) -> (PaneId, Entity<TerminalPane>) {
        let pane_id = self.next_pane_id;
        self.next_pane_id += 1;
        let font_size = self.font_size;
        let theme = self.theme;
        let pane = cx.new(|cx| TerminalPane::new(pane_id, cwd.as_deref(), font_size, theme, cx));
        self.subscribe_pane(pane_id, &pane, cx);
        (pane_id, pane)
    }

    fn restore_or_init(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = SavedSession::load() else {
            self.add_tab(None, cx);
            return;
        };

        self.font_size = saved.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.sidebar_open = saved.sidebar_open;
        self.sidebar_width = saved
            .sidebar_width
            .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
        self.sidebar_section = if saved.sidebar_is_drive {
            SidebarSection::Drive
        } else {
            SidebarSection::Sessions
        };

        let mut max_pane_id = 0u64;
        for saved_tab in saved.tabs {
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
                let font_size = self.font_size;
                let theme = self.theme;
                let pane = cx.new(|cx| {
                    TerminalPane::new_with_state(
                        pane_id,
                        cwd_path.as_deref(),
                        mode,
                        restored_blocks,
                        font_size,
                        theme,
                        cx,
                    )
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
            });
        }

        if self.tabs.is_empty() {
            self.add_tab(None, cx);
            return;
        }

        self.next_pane_id = max_pane_id + 1;
        self.active_tab = saved.active_tab.min(self.tabs.len() - 1);
        if let Some(tab) = self.tabs.get(self.active_tab)
            && let Some(pane) = tab.panes.get(&tab.active_pane)
        {
            pane.update(cx, |p, cx| p.set_active(true, cx));
        }
    }

    pub fn save_session(&self, cx: &App) {
        if self.tabs.is_empty() {
            return;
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
                    panes,
                }
            })
            .collect();
        SavedSession {
            active_tab: self.active_tab.min(tabs.len() - 1),
            sidebar_open: self.sidebar_open,
            sidebar_width: self.sidebar_width,
            sidebar_is_drive: self.sidebar_section == SidebarSection::Drive,
            font_size: self.font_size,
            tabs,
        }
        .save();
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

    fn open_markdown_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let font_size = self.font_size;
        let theme = self.theme;
        let md = cx.new(|cx| MarkdownPane::open(path, theme, font_size, cx));
        cx.subscribe(&md, |ws, _md, event: &MarkdownPaneEvent, cx| match event {
            MarkdownPaneEvent::CloseRequested => {
                ws.open_markdown = None;
                if let Some(pane) = ws.active_pane_entity() {
                    pane.update(cx, |p, _| p.request_focus());
                }
                cx.notify();
            }
            MarkdownPaneEvent::RunCommand(cmd) => {
                ws.open_markdown = None;
                ws.run_in_active_pane(cmd, cx);
                cx.notify();
            }
            MarkdownPaneEvent::InsertPath(path_str) => {
                ws.open_markdown = None;
                ws.insert_in_active_pane(&escape_shell_arg(path_str), cx);
                cx.notify();
            }
            MarkdownPaneEvent::Saved => {
                ws.drive_dir_cache.clear();
                cx.notify();
            }
        })
        .detach();
        let fh = md.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        self.open_markdown = Some(md);
        cx.notify();
    }

    fn create_markdown_file(
        &mut self,
        base_dir: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if base_dir.is_empty() {
            return;
        }
        let dir = Path::new(base_dir);
        let mut candidate = dir.join("notes.md");
        if candidate.exists() {
            let mut n = 2usize;
            while dir.join(format!("notes-{n}.md")).exists() {
                n += 1;
            }
            candidate = dir.join(format!("notes-{n}.md"));
        }
        let template = "# Notes\n\nWrite your markdown here...\n";
        let _ = std::fs::write(&candidate, template);
        self.drive_dir_cache.clear();
        self.drive_selected_path = Some(candidate.to_string_lossy().into_owned());
        self.open_markdown_file(candidate, window, cx);
    }

    pub fn on_window_should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close_confirmed {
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
        };
        self.next_tab_id += 1;

        if let Some(prev_tab) = self.tabs.get(self.active_tab) {
            if let Some(prev_pane) = prev_tab.panes.get(&prev_tab.active_pane) {
                prev_pane.update(cx, |p, cx| p.set_active(false, cx));
            }
        }

        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.save_session(cx);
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
        if let Some(tab) = self.tabs.get(self.active_tab) {
            if let Some(pane) = tab.panes.get(&pane_id) {
                pane.update(cx, |p, cx| p.toggle_mode(cx));
            }
        }
    }

    fn select_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        if idx == self.active_tab {
            if self.open_markdown.take().is_some() {
                if let Some(pane) = self.active_pane_entity() {
                    pane.update(cx, |p, _| p.request_focus());
                }
                cx.notify();
            }
            return;
        }
        self.open_markdown = None;
        if let Some(prev_tab) = self.tabs.get(self.active_tab) {
            if let Some(prev_pane) = prev_tab.panes.get(&prev_tab.active_pane) {
                prev_pane.update(cx, |p, cx| p.set_active(false, cx));
            }
        }
        self.active_tab = idx;
        if let Some(next_tab) = self.tabs.get(self.active_tab) {
            if let Some(next_pane) = next_tab.panes.get(&next_tab.active_pane) {
                next_pane.update(cx, |p, cx| {
                    p.set_active(true, cx);
                    p.request_focus();
                });
            }
        }
        self.save_session(cx);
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
        self.tabs.remove(idx);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        }
        if let Some(tab) = self.tabs.get(self.active_tab) {
            if let Some(pane) = tab.panes.get(&tab.active_pane) {
                pane.update(cx, |p, cx| {
                    p.set_active(true, cx);
                    p.request_focus();
                });
            }
        }
        self.save_session(cx);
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
            self.save_session(cx);
            cx.notify();
        }
    }

    // Actions
    fn on_new_tab(&mut self, _: &NewTab, _window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.active_cwd(cx);
        self.add_tab(cwd, cx);
    }

    fn on_close_pane(&mut self, _: &ClosePane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let target = tab.active_pane;
        match tab.root.close(target) {
            CloseResult::ClosedRoot => {
                let idx = self.active_tab;
                self.close_tab_at(idx, window, cx);
            }
            CloseResult::Removed { next_focus } => {
                tab.panes.remove(&target);
                tab.active_pane = next_focus;
                if let Some(pane) = tab.panes.get(&next_focus) {
                    pane.update(cx, |p, cx| {
                        p.set_active(true, cx);
                        p.request_focus();
                    });
                }
                self.save_session(cx);
                cx.notify();
            }
            CloseResult::NotFound => {}
        }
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
        if let Some(tab) = self.tabs.get(self.active_tab) {
            if let Some(pane) = tab.panes.get(&tab.active_pane) {
                pane.update(cx, |p, cx| p.clear(cx));
            }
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
        cx.notify();
    }

    fn on_toggle_shortcuts(&mut self, _: &ToggleShortcuts, _window: &mut Window, cx: &mut Context<Self>) {
        self.shortcuts_open = !self.shortcuts_open;
        cx.notify();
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
            target.panes.insert(pid, pane);
        }
        target.active_pane = dragged.active_pane;
        if let Some(next) = target.panes.get(&target.active_pane) {
            next.update(cx, |p, cx| {
                p.set_active(true, cx);
                p.request_focus();
            });
        }

        self.active_tab = new_target_idx;
        self.save_session(cx);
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
            .add_workflow(name, cmd, "Saved from terminal".to_string());
        cx.notify();
    }

    fn apply_font_size(&mut self, next: f32, cx: &mut Context<Self>) {
        let clamped = next.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if (clamped - self.font_size).abs() < 0.01 {
            return;
        }
        self.font_size = clamped;
        for tab in &self.tabs {
            for pane in tab.panes.values() {
                pane.update(cx, |p, cx| p.set_font_size(clamped, cx));
            }
        }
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
        if self.close_confirmed {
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
                    } else if dx <= -68.0 && idx > 0 {
                        self.tabs.swap(idx, idx - 1);
                        drag.start_pos.x -= px(68.0);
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
        self.resize_drag = None;
        if self.sidebar_drag_offset.take().is_some() {
            self.save_session(cx);
            cx.notify();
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
    }

    fn render_tab_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let active_idx = self.active_tab;
        let tabs_info: Vec<(usize, u64, String, usize)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| (i, t.id, t.title(cx), t.root.pane_count()))
            .collect();
        let tab_count = tabs_info.len();

        let left_pad = if self.sidebar_open {
            px(8.0)
        } else if cfg!(target_os = "macos") {
            px(78.0)
        } else {
            px(10.0)
        };

        let mut tab_strip = div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_1()
            .min_w_0()
            .gap(px(4.0))
            .overflow_hidden();

        #[cfg(target_os = "linux")]
        if !self.sidebar_open {
            if let Some(left_controls) = self.render_linux_caption_buttons(true, window, cx) {
                tab_strip = tab_strip.child(left_controls);
            }
        }

        if !self.sidebar_open {
            tab_strip = tab_strip.child(self.render_sidebar_toggle_btn(cx));
        }

        for (idx, tab_id, title, pane_count) in tabs_info {
            let is_active = idx == active_idx;
            let bg = if is_active {
                self.theme.bg_tab_active
            } else {
                self.theme.bg_window
            };
            let text_col = if is_active {
                self.theme.text_primary
            } else {
                self.theme.text_secondary
            };

            let drag_title = title.clone();
            let tab_el = div()
                .id(("tab", tab_id))
                .flex()
                .flex_col()
                .justify_between()
                .h_full()
                .bg(bg)
                .cursor(CursorStyle::PointingHand)
                .hover(|s| {
                    if is_active {
                        s
                    } else {
                        s.bg(self.theme.bg_tab_hover)
                            .text_color(self.theme.text_primary)
                    }
                })
                .tooltip(hint_tooltip("Click to switch · Drag to reorder or split", None))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.tab_drag = Some(TabDrag {
                            tab_id,
                            title: drag_title.clone(),
                            start_pos: ev.position,
                            current_pos: ev.position,
                            active: false,
                            dock_zone: None,
                        });
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(idx) = this.tabs.iter().position(|t| t.id == tab_id) {
                        this.select_tab(idx, cx);
                    }
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_1()
                        .px(px(12.0))
                        .child(
                            div()
                                .font_family(crate::theme::mono_font_family())
                                .text_size(px(11.0))
                                .text_color(if is_active {
                                    self.theme.accent
                                } else {
                                    self.theme.text_muted
                                })
                                .child(">_"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(text_col)
                                .truncate()
                                .max_w(px(180.0))
                                .child(title),
                        )
                        .when(pane_count > 1, |el| {
                            el.child(
                                div()
                                    .px(px(4.0))
                                    .rounded(px(3.0))
                                    .bg(self.theme.bg_pane)
                                    .text_size(px(10.0))
                                    .text_color(self.theme.accent)
                                    .child(pane_count.to_string()),
                            )
                        })
                        .when(tab_count > 1 || is_active, |el| {
                            el.child(
                                div()
                                    .id(("tab-close", tab_id))
                                    .px(px(3.0))
                                    .rounded(px(3.0))
                                    .text_size(px(12.0))
                                    .text_color(self.theme.text_muted)
                                    .hover(|s| s.text_color(self.theme.danger))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_tab_at(idx, window, cx);
                                    }))
                                    .child("×"),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(2.0))
                        .bg(if is_active {
                            self.theme.accent
                        } else {
                            self.theme.bg_window
                        }),
                );

            tab_strip = tab_strip.child(tab_el);
        }

        // Empty titlebar spacer: dragging here moves the window, double-clicking zooms/minimizes.
        let drag_spacer = div().flex_1().min_w(px(16.0)).h_full();
        #[cfg(target_os = "windows")]
        let drag_spacer = drag_spacer.window_control_area(WindowControlArea::Drag);
        #[cfg(not(target_os = "windows"))]
        let drag_spacer = drag_spacer.on_mouse_down(MouseButton::Left, handle_titlebar_drag_mouse_down);
        #[cfg(target_os = "linux")]
        let drag_spacer = drag_spacer.on_mouse_down(MouseButton::Right, handle_titlebar_right_click);
        tab_strip = tab_strip.child(drag_spacer);

        let controls = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            // New Tab
            .child(
                div()
                    .id("btn-new-tab")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(5.0))
                    .text_size(px(15.0))
                    .text_color(self.theme.text_secondary)
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| {
                        s.bg(self.theme.bg_tab_hover)
                            .text_color(self.theme.text_primary)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let cwd = this.active_cwd(cx);
                        this.add_tab(cwd, cx);
                    }))
                    .tooltip(hint_tooltip("New Tab", Some(shortcuts::NEW_TAB)))
                    .child("+"),
            )
            // Split Right icon (drawn with native rects)
            .child(
                div()
                    .id("btn-split-right")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .size(px(24.0))
                    .rounded(px(5.0))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.split_active(SplitDirection::Horizontal, cx);
                    }))
                    .tooltip(hint_tooltip("Split Right", Some(shortcuts::SPLIT_RIGHT)))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(12.0))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(self.theme.text_secondary),
                    )
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(12.0))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(self.theme.text_secondary),
                    ),
            )
            // Split Down icon
            .child(
                div()
                    .id("btn-split-down")
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .size(px(24.0))
                    .rounded(px(5.0))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.split_active(SplitDirection::Vertical, cx);
                    }))
                    .tooltip(hint_tooltip("Split Down", Some(shortcuts::SPLIT_DOWN)))
                    .child(
                        div()
                            .w(px(12.0))
                            .h(px(5.5))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(self.theme.text_secondary),
                    )
                    .child(
                        div()
                            .w(px(12.0))
                            .h(px(5.5))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(self.theme.text_secondary),
                    ),
            )
            // Keyboard Shortcuts hint pill
            .child(
                div()
                    .id("btn-shortcuts")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .h(px(22.0))
                    .px(px(7.0))
                    .ml(px(2.0))
                    .rounded(px(5.0))
                    .bg(if self.shortcuts_open {
                        gpui::rgba(0x3B82F638)
                    } else {
                        gpui::rgba(0xFFFFFF10)
                    })
                    .font_family(mono_font_family())
                    .text_size(px(11.0))
                    .text_color(if self.shortcuts_open {
                        gpui::rgb(0x93C5FD)
                    } else {
                        self.theme.text_secondary
                    })
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| {
                        s.bg(self.theme.bg_tab_hover)
                            .text_color(self.theme.text_primary)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shortcuts_open = !this.shortcuts_open;
                        cx.notify();
                    }))
                    .tooltip(hint_tooltip("Keyboard Shortcuts", Some(shortcuts::SHORTCUTS)))
                    .child(shortcuts::SHORTCUTS_PILL),
            );

        let right_caption_buttons: Option<gpui::AnyElement> = {
            #[cfg(target_os = "windows")]
            {
                Some(self.render_windows_caption_buttons(window))
            }
            #[cfg(target_os = "linux")]
            {
                self.render_linux_caption_buttons(false, window, cx)
            }
            #[cfg(target_os = "macos")]
            {
                let _ = window;
                None
            }
        };

        let right_pad = if right_caption_buttons.is_some() {
            px(0.0)
        } else {
            px(10.0)
        };

        let bar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(TAB_BAR_HEIGHT))
            .w_full()
            .pl(left_pad)
            .pr(right_pad)
            .gap(px(8.0))
            .bg(self.theme.bg_window)
            .border_b_1()
            .border_color(self.theme.border_subtle);
        #[cfg(not(target_os = "windows"))]
        let bar = bar.on_mouse_down(MouseButton::Left, handle_titlebar_drag_mouse_down);
        #[cfg(target_os = "linux")]
        let bar = bar.on_mouse_down(MouseButton::Right, handle_titlebar_right_click);

        bar.child(tab_strip)
            .child(controls)
            .children(right_caption_buttons)
            .into_any_element()
    }

    fn render_split_node(
        &self,
        node: &SplitNode,
        panes: &HashMap<PaneId, Entity<TerminalPane>>,
        active_pane: PaneId,
        has_multiple: bool,
        path: Vec<bool>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match node {
            SplitNode::Leaf(pane_id) => {
                let is_active = *pane_id == active_pane;
                let border_color = if has_multiple && is_active {
                    self.theme.border_focus
                } else {
                    self.theme.bg_pane
                };
                let mut container = div()
                    .flex()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden();
                if has_multiple {
                    container = container.border_1().border_color(border_color);
                }
                if let Some(pane) = panes.get(pane_id) {
                    container = container.child(pane.clone());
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

                let first_el = self.render_split_node(first, panes, active_pane, has_multiple, first_path, cx);
                let second_el = self.render_split_node(second, panes, active_pane, has_multiple, second_path, cx);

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

fn explorer_file_icon_color(name: &str, theme: &Theme) -> Rgba {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("rs") => gpui::rgb(0xFB923C),
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") => gpui::rgb(0x38BDF8),
        Some("json" | "toml" | "yaml" | "yml") => gpui::rgb(0xEAB308),
        Some("md" | "txt") => gpui::rgb(0x60A5FA),
        Some("sh" | "zsh" | "bash" | "ps1" | "bat" | "cmd") => gpui::rgb(0x4ADE80),
        Some("css" | "scss" | "html") => gpui::rgb(0xF472B6),
        _ => theme.text_secondary,
    }
}

fn is_markdown_filename(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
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

#[cfg(not(target_os = "windows"))]
fn handle_titlebar_drag_mouse_down(ev: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    cx.stop_propagation();
    if ev.click_count >= 2 {
        window.titlebar_double_click();
    } else {
        window.start_window_move();
    }
}

#[cfg(target_os = "linux")]
fn handle_titlebar_right_click(ev: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    cx.stop_propagation();
    window.show_window_menu(ev.position);
}

impl TermiteWorkspace {
    fn render_sidebar_toggle_btn(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .id("btn-toggle-sidebar")
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(gpui::rgba(0xFFFFFF00))
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(self.theme.bg_tab_hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .tooltip(hint_tooltip("Toggle Sidebar", Some(shortcuts::TOGGLE_SIDEBAR)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .w(px(14.0))
                    .h(px(11.0))
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(self.theme.text_secondary)
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(4.5))
                            .h_full()
                            .bg(if self.sidebar_open {
                                gpui::rgba(0x3B82F644)
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .border_r_1()
                            .border_color(self.theme.text_secondary),
                    ),
            )
            .into_any_element()
    }

    fn cached_dir_entries(&mut self, dir: &str) -> Vec<DirEntryItem> {
        const TTL: Duration = Duration::from_secs(2);
        if let Some((fetched_at, items)) = self.drive_dir_cache.get(dir)
            && fetched_at.elapsed() < TTL
        {
            return items.clone();
        }
        let items = DriveStore::list_dir_entries(dir, 50);
        self.drive_dir_cache
            .insert(dir.to_string(), (Instant::now(), items.clone()));
        items
    }

    fn cached_project_context(&mut self, cwd: &str) -> ProjectContext {
        const TTL: Duration = Duration::from_secs(2);
        if let Some((cached_cwd, fetched_at, ctx)) = &self.project_ctx_cache
            && cached_cwd == cwd
            && fetched_at.elapsed() < TTL
        {
            return ctx.clone();
        }
        let ctx = ProjectContext::load(cwd);
        self.project_ctx_cache = Some((cwd.to_string(), Instant::now(), ctx.clone()));
        ctx
    }

    #[cfg(target_os = "windows")]
    fn render_windows_caption_buttons(&self, window: &Window) -> gpui::AnyElement {
        let max_icon = if window.is_maximized() {
            WIN_RESTORE_SVG
        } else {
            WIN_MAXIMIZE_SVG
        };
        let btn = |id: &'static str,
                   icon: &'static [u8],
                   area: WindowControlArea,
                   is_close: bool| {
            div()
                .id(id)
                .group(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(40.0))
                .h_full()
                .cursor(CursorStyle::Arrow)
                .hover(move |s| {
                    s.bg(if is_close {
                        gpui::rgb(0xE81123)
                    } else {
                        self.theme.bg_tab_hover
                    })
                })
                .window_control_area(area)
                // `svg()` only paints with its own text color; it does not inherit the button's.
                .child(
                    svg()
                        .size(px(12.0))
                        .data(icon)
                        .text_color(self.theme.text_secondary)
                        .group_hover(id, move |s| {
                            s.text_color(if is_close {
                                gpui::rgb(0xFFFFFF)
                            } else {
                                self.theme.text_primary
                            })
                        }),
                )
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_shrink_0()
            .child(btn(
                "win-btn-min",
                WIN_MINIMIZE_SVG,
                WindowControlArea::Min,
                false,
            ))
            .child(btn("win-btn-max", max_icon, WindowControlArea::Max, false))
            .child(btn(
                "win-btn-close",
                WIN_CLOSE_SVG,
                WindowControlArea::Close,
                true,
            ))
            .into_any_element()
    }

    #[cfg(target_os = "linux")]
    fn render_linux_caption_buttons(
        &self,
        left_side: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !matches!(window.window_decorations(), Decorations::Client { .. }) {
            return None;
        }
        let controls = window.window_controls();
        let layout = cx
            .button_layout()
            .unwrap_or_else(gpui::WindowButtonLayout::linux_default);
        let side = if left_side {
            layout.left
        } else {
            layout.right
        };
        let is_max = window.is_maximized();
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_shrink_0();
        let mut count = 0usize;

        for button in side.into_iter().flatten() {
            match button {
                WindowButton::Minimize if !controls.minimize => continue,
                WindowButton::Maximize if !controls.maximize => continue,
                _ => {}
            }
            count += 1;
            let (id, icon, is_close) = match button {
                WindowButton::Minimize => ("linux-btn-min", WIN_MINIMIZE_SVG, false),
                WindowButton::Maximize => (
                    "linux-btn-max",
                    if is_max {
                        WIN_RESTORE_SVG
                    } else {
                        WIN_MAXIMIZE_SVG
                    },
                    false,
                ),
                WindowButton::Close => ("linux-btn-close", WIN_CLOSE_SVG, true),
            };
            let el = div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(36.0))
                .h_full()
                .text_color(self.theme.text_secondary)
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| {
                    if is_close {
                        s.bg(gpui::rgb(0xE81123)).text_color(gpui::rgb(0xFFFFFF))
                    } else {
                        s.bg(self.theme.bg_tab_hover)
                            .text_color(self.theme.text_primary)
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    match button {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        WindowButton::Close => {
                            if this.on_window_should_close(window, cx) {
                                window.remove_window();
                            }
                        }
                    }
                }))
                .child(svg().size(px(12.0)).data(icon));
            row = row.child(el);
        }

        (count > 0).then(|| row.into_any_element())
    }

    #[cfg(target_os = "linux")]
    fn render_linux_resize_handles(&self, tiling: gpui::Tiling) -> Vec<gpui::AnyElement> {
        if tiling.is_tiled() {
            return Vec::new();
        }
        let edge_t = px(5.0);
        let corner_t = px(10.0);
        let mut handles = Vec::new();
        let make_handle = |id: &'static str, edge: ResizeEdge, cursor: CursorStyle| {
            div()
                .id(id)
                .absolute()
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    window.start_window_resize(edge);
                })
        };

        if !tiling.top {
            handles.push(
                make_handle("resize-t", ResizeEdge::Top, CursorStyle::ResizeUpDown)
                    .top_0()
                    .left(corner_t)
                    .right(corner_t)
                    .h(edge_t)
                    .into_any_element(),
            );
        }
        if !tiling.bottom {
            handles.push(
                make_handle("resize-b", ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                    .bottom_0()
                    .left(corner_t)
                    .right(corner_t)
                    .h(edge_t)
                    .into_any_element(),
            );
        }
        if !tiling.left {
            handles.push(
                make_handle("resize-l", ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                    .left_0()
                    .top(corner_t)
                    .bottom(corner_t)
                    .w(edge_t)
                    .into_any_element(),
            );
        }
        if !tiling.right {
            handles.push(
                make_handle("resize-r", ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                    .right_0()
                    .top(corner_t)
                    .bottom(corner_t)
                    .w(edge_t)
                    .into_any_element(),
            );
        }
        if !tiling.top && !tiling.left {
            handles.push(
                make_handle(
                    "resize-tl",
                    ResizeEdge::TopLeft,
                    CursorStyle::ResizeUpLeftDownRight,
                )
                .top_0()
                .left_0()
                .size(corner_t)
                .into_any_element(),
            );
        }
        if !tiling.top && !tiling.right {
            handles.push(
                make_handle(
                    "resize-tr",
                    ResizeEdge::TopRight,
                    CursorStyle::ResizeUpRightDownLeft,
                )
                .top_0()
                .right_0()
                .size(corner_t)
                .into_any_element(),
            );
        }
        if !tiling.bottom && !tiling.left {
            handles.push(
                make_handle(
                    "resize-bl",
                    ResizeEdge::BottomLeft,
                    CursorStyle::ResizeUpRightDownLeft,
                )
                .bottom_0()
                .left_0()
                .size(corner_t)
                .into_any_element(),
            );
        }
        if !tiling.bottom && !tiling.right {
            handles.push(
                make_handle(
                    "resize-br",
                    ResizeEdge::BottomRight,
                    CursorStyle::ResizeUpLeftDownRight,
                )
                .bottom_0()
                .right_0()
                .size(corner_t)
                .into_any_element(),
            );
        }
        handles
    }

    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let sidebar_width = self.visible_sidebar_width(window);
        let left_pad = if cfg!(target_os = "macos") {
            px(76.0)
        } else {
            px(10.0)
        };

        let active_pane = self.active_pane_entity();
        let (active_cwd, active_branch, branches) = if let Some(p) = &active_pane {
            let pane_ref = p.read(cx);
            (
                pane_ref.cwd(),
                pane_ref.git_branch(),
                pane_ref.git_branches().to_vec(),
            )
        } else {
            (String::new(), None, Vec::new())
        };

        let tabs_info: Vec<(usize, u64, String, Option<String>, usize)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (title, branch) = t
                    .panes
                    .get(&t.active_pane)
                    .map(|p| {
                        let pr = p.read(cx);
                        (pr.tab_title(), pr.git_branch())
                    })
                    .unwrap_or_else(|| ("termite".to_string(), None));
                (i, t.id, title, branch, t.root.pane_count())
            })
            .collect();
        let tab_count = tabs_info.len();
        let active_tab = self.active_tab;

        let sidebar_drag = div().flex_1().h_full();
        #[cfg(target_os = "windows")]
        let sidebar_drag = sidebar_drag.window_control_area(WindowControlArea::Drag);
        #[cfg(not(target_os = "windows"))]
        let sidebar_drag =
            sidebar_drag.on_mouse_down(MouseButton::Left, handle_titlebar_drag_mouse_down);
        #[cfg(target_os = "linux")]
        let sidebar_drag =
            sidebar_drag.on_mouse_down(MouseButton::Right, handle_titlebar_right_click);

        #[cfg(target_os = "linux")]
        let left_linux_controls = self.render_linux_caption_buttons(true, window, cx);
        #[cfg(not(target_os = "linux"))]
        let left_linux_controls: Option<gpui::AnyElement> = {
            let _ = window;
            None
        };

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(TAB_BAR_HEIGHT))
            .w_full()
            .pl(if left_linux_controls.is_some() {
                px(0.0)
            } else {
                left_pad
            })
            .pr(px(8.0))
            .border_b_1()
            .border_color(self.theme.border_subtle);
        #[cfg(not(target_os = "windows"))]
        let header = header.on_mouse_down(MouseButton::Left, handle_titlebar_drag_mouse_down);
        #[cfg(target_os = "linux")]
        let header = header.on_mouse_down(MouseButton::Right, handle_titlebar_right_click);

        let header = header
            .children(left_linux_controls)
            .child(self.render_sidebar_toggle_btn(cx))
            .child(sidebar_drag)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(2.0))
                    .rounded(px(6.0))
                    .bg(gpui::rgba(0x00000033))
                    .child(
                        div()
                            .id("sidebar-tab-sessions")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .bg(if self.sidebar_section == SidebarSection::Sessions {
                                self.theme.bg_tab_active
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_color(if self.sidebar_section == SidebarSection::Sessions {
                                self.theme.text_primary
                            } else {
                                self.theme.text_muted
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_section = SidebarSection::Sessions;
                                cx.notify();
                            }))
                            .child("Tabs"),
                    )
                    .child(
                        div()
                            .id("sidebar-tab-drive")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .bg(if self.sidebar_section == SidebarSection::Drive {
                                self.theme.bg_tab_active
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_color(if self.sidebar_section == SidebarSection::Drive {
                                self.theme.text_primary
                            } else {
                                self.theme.text_muted
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_section = SidebarSection::Drive;
                                cx.notify();
                            }))
                            .child("Drive"),
                    ),
            );

        let body = match self.sidebar_section {
            SidebarSection::Sessions => {
                let mut content = div()
                    .id("sidebar-sessions-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .gap(px(12.0));

                // Open Tabs section
                let mut tabs_col = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(4.0))
                            .pb(px(2.0))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(self.theme.text_muted)
                                    .child("SESSIONS"),
                            )
                            .child(
                                div()
                                    .id("sidebar-new-tab")
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .text_size(px(13.0))
                                    .text_color(self.theme.text_secondary)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| {
                                        s.bg(self.theme.bg_tab_hover)
                                            .text_color(self.theme.text_primary)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let cwd = this.active_cwd(cx);
                                        this.add_tab(cwd, cx);
                                    }))
                                    .child("+"),
                            ),
                    );

                for (idx, tab_id, title, branch, pane_count) in tabs_info {
                    let is_active = idx == active_tab;
                    tabs_col = tabs_col.child(
                        div()
                            .id(("sidebar-tab-item", tab_id))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .w_full()
                            .px(px(8.0))
                            .py(px(7.0))
                            .rounded(px(6.0))
                            .bg(if is_active {
                                self.theme.bg_tab_active
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .border_1()
                            .border_color(if is_active {
                                self.theme.border_subtle
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| {
                                if is_active {
                                    s
                                } else {
                                    s.bg(self.theme.bg_tab_hover)
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_tab(idx, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(22.0))
                                            .rounded(px(5.0))
                                            .flex_shrink_0()
                                            .bg(gpui::rgba(0xFFFFFF12))
                                            .font_family(mono_font_family())
                                            .text_size(px(10.5))
                                            .text_color(if is_active {
                                                self.theme.accent
                                            } else {
                                                self.theme.text_secondary
                                            })
                                            .child(">_"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(if is_active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(self.theme.text_primary)
                                                    .truncate()
                                                    .child(title),
                                            )
                                            .when_some(branch, |el, b| {
                                                el.child(
                                                    div()
                                                        .font_family(mono_font_family())
                                                        .text_size(px(10.5))
                                                        .text_color(self.theme.text_muted)
                                                        .truncate()
                                                        .child(format!("⎇ {b}")),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .when(pane_count > 1, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.0))
                                                .rounded(px(3.0))
                                                .bg(gpui::rgba(0x3B82F626))
                                                .text_size(px(10.0))
                                                .text_color(self.theme.accent)
                                                .child(pane_count.to_string()),
                                        )
                                    })
                                    .when(tab_count > 1, |el| {
                                        el.child(
                                            div()
                                                .id(("sidebar-tab-close", tab_id))
                                                .px(px(4.0))
                                                .rounded(px(3.0))
                                                .text_size(px(12.0))
                                                .text_color(self.theme.text_muted)
                                                .hover(|s| s.text_color(self.theme.danger))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.close_tab_at(idx, window, cx);
                                                }))
                                                .child("×"),
                                        )
                                    }),
                            ),
                    );
                }

                content = content.child(tabs_col);

                // Git Branches section (if inside a git repo)
                if !branches.is_empty() {
                    let mut br_col = div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(self.theme.border_subtle)
                        .child(
                            div()
                                .px(px(4.0))
                                .pb(px(4.0))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(self.theme.text_muted)
                                .child("GIT BRANCHES"),
                        );

                    for (idx, branch) in branches.into_iter().take(14).enumerate() {
                        let is_current = active_branch.as_deref() == Some(branch.as_str());
                        let branch_cmd = format!("git switch {branch}");
                        br_col = br_col.child(
                            div()
                                .id(("sidebar-branch", idx as u64))
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(if is_current {
                                    gpui::rgba(0x3B82F626)
                                } else {
                                    gpui::rgba(0x00000000)
                                })
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| {
                                    if is_current {
                                        s
                                    } else {
                                        s.bg(self.theme.bg_tab_hover)
                                    }
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !is_current {
                                        this.run_in_active_pane(&branch_cmd, cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .font_family(mono_font_family())
                                        .text_size(px(11.5))
                                        .text_color(if is_current {
                                            gpui::rgb(0x93C5FD)
                                        } else {
                                            self.theme.text_secondary
                                        })
                                        .truncate()
                                        .child(format!("⎇ {branch}")),
                                )
                                .when(is_current, |el| {
                                    el.child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(self.theme.accent)
                                            .child("●"),
                                    )
                                }),
                        );
                    }

                    content = content.child(br_col);
                }

                content.into_any_element()
            }
            SidebarSection::Drive => {
                if let Some(nb_id) = self.open_notebook_id
                    && let Some(nb) = self.drive.notebooks.iter().find(|n| n.id == nb_id).cloned()
                {
                    let mut reader = div()
                        .id("sidebar-notebook-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .p(px(10.0))
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("nb-back")
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(gpui::rgba(0xFFFFFF10))
                                        .text_size(px(11.0))
                                        .text_color(self.theme.text_secondary)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(|s| s.text_color(self.theme.text_primary))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_notebook_id = None;
                                            cx.notify();
                                        }))
                                        .child("← Back"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(self.theme.text_primary)
                                        .truncate()
                                        .child(nb.title),
                                ),
                        );

                    for (idx, step) in nb.steps.into_iter().enumerate() {
                        let cmd_insert = step.command.clone();
                        let cmd_run = step.command.clone();
                        reader = reader.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .p(px(9.0))
                                .rounded(px(6.0))
                                .bg(gpui::rgba(0xFFFFFF08))
                                .border_1()
                                .border_color(self.theme.border_subtle)
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(self.theme.text_primary)
                                        .child(step.heading),
                                )
                                .when(!step.note.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(self.theme.text_muted)
                                            .child(step.note),
                                    )
                                })
                                .child(
                                    div()
                                        .p(px(7.0))
                                        .rounded(px(5.0))
                                        .bg(gpui::rgba(0x00000044))
                                        .font_family(mono_font_family())
                                        .text_size(px(11.0))
                                        .text_color(self.theme.syn_command)
                                        .child(step.command),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .id(("nb-insert", idx as u64))
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(gpui::rgba(0xFFFFFF10))
                                                .text_size(px(10.5))
                                                .text_color(self.theme.text_secondary)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.text_color(self.theme.text_primary))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.insert_in_active_pane(&cmd_insert, cx);
                                                }))
                                                .child("Insert"),
                                        )
                                        .child(
                                            div()
                                                .id(("nb-run", idx as u64))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(gpui::rgba(0x3B82F638))
                                                .text_size(px(10.5))
                                                .text_color(gpui::rgb(0xDBEAFE))
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.bg(self.theme.accent))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.run_in_active_pane(&cmd_run, cx);
                                                }))
                                                .child("Run >_"),
                                        ),
                                ),
                        );
                    }

                    reader.into_any_element()
                } else {
                    let proj_ctx = self.cached_project_context(&active_cwd);
                    let project_items = DriveStore::project_workflows(&proj_ctx);
                    let tree_rows: Vec<ExplorerTreeRow> = if !active_cwd.is_empty() && !self.drive_root_collapsed {
                        let expanded = self.drive_expanded_dirs.clone();
                        DriveStore::build_explorer_tree(&active_cwd, &expanded, 4, 120, &mut |dir| {
                            self.cached_dir_entries(dir)
                        })
                    } else {
                        Vec::new()
                    };
                    let recent_folders = self.drive.recent_folders.clone();
                    let personal_items = self.drive.workflows.clone();
                    let notebooks = self.drive.notebooks.clone();

                    let mut col = div()
                        .id("sidebar-drive-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .py(px(8.0))
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(12.0))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(self.theme.text_muted)
                                        .child("EXPLORER"),
                                )
                                .child(
                                    div()
                                        .id("drive-save-current")
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(gpui::rgba(0x3B82F626))
                                        .text_size(px(10.5))
                                        .text_color(gpui::rgb(0x93C5FD))
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(|s| {
                                            s.bg(self.theme.accent).text_color(gpui::rgb(0xFFFFFF))
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_active_workflow(cx);
                                        }))
                                        .child("+ Save"),
                                ),
                        );

                    // VS Code-style Explorer tree (updates automatically on `cd`)
                    if !active_cwd.is_empty() {
                        let short_cwd = shorten_home(&active_cwd);
                        let root_title = if short_cwd == "~" {
                            "~".to_string()
                        } else {
                            folder_name(&active_cwd).to_uppercase()
                        };
                        let root_chevron = if self.drive_root_collapsed {
                            CHEVRON_RIGHT_SVG
                        } else {
                            CHEVRON_DOWN_SVG
                        };

                        let mut explorer_sec = div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .child(
                                div()
                                    .id("explorer-root-row")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .h(px(26.0))
                                    .w_full()
                                    .px(px(8.0))
                                    .bg(gpui::rgba(0xFFFFFF06))
                                    .border_y_1()
                                    .border_color(self.theme.border_subtle)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(gpui::rgba(0xFFFFFF0D)))
                                    .tooltip(hint_tooltip("Toggle folder tree", None))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.drive_root_collapsed = !this.drive_root_collapsed;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(4.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                svg()
                                                    .data(root_chevron)
                                                    .size(px(12.0))
                                                    .text_color(self.theme.text_secondary),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(self.theme.text_primary)
                                                    .truncate()
                                                    .child(root_title),
                                            )
                                            .when_some(active_branch.clone(), |el, b| {
                                                el.child(
                                                    div()
                                                        .px(px(4.0))
                                                        .rounded(px(3.0))
                                                        .bg(gpui::rgba(0x3B82F620))
                                                        .font_family(mono_font_family())
                                                        .text_size(px(9.5))
                                                        .text_color(gpui::rgb(0x93C5FD))
                                                        .truncate()
                                                        .child(b),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .id("drive-new-md")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .px(px(5.0))
                                                    .h(px(20.0))
                                                    .rounded(px(4.0))
                                                    .font_family(mono_font_family())
                                                    .text_size(px(10.0))
                                                    .text_color(gpui::rgb(0x93C5FD))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(gpui::rgba(0xFFFFFF18)))
                                                    .tooltip(hint_tooltip("New Markdown File", None))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener({
                                                        let dir = active_cwd.clone();
                                                        move |this, _, window, cx| {
                                                            cx.stop_propagation();
                                                            this.create_markdown_file(
                                                                &dir, window, cx,
                                                            );
                                                        }
                                                    }))
                                                    .child("+.md"),
                                            )
                                            .child(
                                                div()
                                                    .id("drive-cd-up")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(20.0))
                                                    .rounded(px(4.0))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(gpui::rgba(0xFFFFFF18)))
                                                    .tooltip(hint_tooltip("Parent Folder (cd ..)", None))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.run_in_active_pane("cd ..", cx);
                                                    }))
                                                    .child(
                                                        svg()
                                                            .data(ARROW_UP_SVG)
                                                            .size(px(12.0))
                                                            .text_color(self.theme.text_secondary),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("drive-refresh")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(20.0))
                                                    .rounded(px(4.0))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(gpui::rgba(0xFFFFFF18)))
                                                    .tooltip(hint_tooltip("Refresh Explorer", None))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.drive_dir_cache.clear();
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        svg()
                                                            .data(REFRESH_SVG)
                                                            .size(px(12.0))
                                                            .text_color(self.theme.text_secondary),
                                                    ),
                                            ),
                                    ),
                            );

                        if !self.drive_root_collapsed {
                            let mut tree_col = div().flex().flex_col().w_full().py(px(2.0));
                            if tree_rows.is_empty() {
                                tree_col = tree_col.child(
                                    div()
                                        .px(px(24.0))
                                        .py(px(6.0))
                                        .text_size(px(11.0))
                                        .text_color(self.theme.text_muted)
                                        .child("Empty folder"),
                                );
                            }
                            for (idx, row) in tree_rows.into_iter().enumerate() {
                                let row_path = row.full_path.clone();
                                let row_path_click = row.full_path.clone();
                                let cd_cmd = shell_cd_command(&row.full_path);
                                let cd_cmd_btn = cd_cmd.clone();
                                let rel_path = Path::new(&row.full_path)
                                    .strip_prefix(&active_cwd)
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .unwrap_or_else(|_| row.name.clone());
                                let insert_arg = escape_shell_arg(&rel_path);
                                let insert_arg_btn = insert_arg.clone();
                                let is_dir = row.is_dir;
                                let is_md = !is_dir && is_markdown_filename(&row.name);
                                let is_expanded = row.is_expanded;
                                let is_selected =
                                    self.drive_selected_path.as_deref() == Some(row_path.as_str());

                                let mut indent_guides =
                                    div().flex().flex_row().items_center().h_full();
                                for _ in 0..row.depth {
                                    indent_guides = indent_guides.child(
                                        div()
                                            .w(px(12.0))
                                            .h_full()
                                            .flex()
                                            .flex_row()
                                            .child(
                                                div()
                                                    .w(px(1.0))
                                                    .h_full()
                                                    .ml(px(5.0))
                                                    .bg(gpui::rgba(0xFFFFFF16)),
                                            ),
                                    );
                                }

                                let chevron_slot = div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(16.0))
                                    .h_full()
                                    .when(is_dir, |el| {
                                        el.child(
                                            svg()
                                                .data(if is_expanded {
                                                    CHEVRON_DOWN_SVG
                                                } else {
                                                    CHEVRON_RIGHT_SVG
                                                })
                                                .size(px(11.0))
                                                .text_color(self.theme.text_muted),
                                        )
                                    });

                                let icon_slot = div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(16.0))
                                    .h_full()
                                    .mr(px(5.0))
                                    .child(if is_dir {
                                        svg()
                                            .data(if is_expanded {
                                                FOLDER_OPEN_SVG
                                            } else {
                                                FOLDER_SVG
                                            })
                                            .size(px(14.0))
                                            .text_color(if is_expanded {
                                                gpui::rgb(0x60A5FA)
                                            } else {
                                                gpui::rgb(0x7AA2F7)
                                            })
                                    } else {
                                        svg()
                                            .data(FILE_SVG)
                                            .size(px(13.0))
                                            .text_color(explorer_file_icon_color(&row.name, &self.theme))
                                    });

                                let group_name = SharedString::from(format!("explorer-row-{idx}"));
                                let mut row_el = div()
                                    .id(("drive-dir-entry", idx as u64))
                                    .group(group_name.clone())
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .h(px(22.0))
                                    .w_full()
                                    .pl(px(8.0))
                                    .pr(px(8.0))
                                    .bg(if is_selected {
                                        gpui::rgba(0x3B82F630)
                                    } else {
                                        gpui::rgba(0x00000000)
                                    })
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| {
                                        if is_selected {
                                            s
                                        } else {
                                            s.bg(gpui::rgba(0xFFFFFF0D))
                                        }
                                    })
                                    .tooltip(hint_tooltip(
                                        if is_dir {
                                            "Click to expand · Double-click to cd"
                                        } else if is_md {
                                            "Click to open Markdown Reader & Editor"
                                        } else {
                                            "Click to insert path into prompt"
                                        },
                                        None,
                                    ))
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                        this.drive_selected_path = Some(row_path_click.clone());
                                        if is_dir {
                                            let is_double = matches!(
                                                ev,
                                                ClickEvent::Mouse(m) if m.down.click_count >= 2
                                            );
                                            if is_double {
                                                this.run_in_active_pane(&cd_cmd, cx);
                                            } else {
                                                if !this.drive_expanded_dirs.remove(&row_path_click) {
                                                    this.drive_expanded_dirs
                                                        .insert(row_path_click.clone());
                                                }
                                                cx.notify();
                                            }
                                        } else if is_md {
                                            this.open_markdown_file(
                                                PathBuf::from(&row_path_click),
                                                window,
                                                cx,
                                            );
                                        } else {
                                            this.insert_in_active_pane(&insert_arg, cx);
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .flex_1()
                                            .min_w_0()
                                            .h_full()
                                            .child(indent_guides)
                                            .child(chevron_slot)
                                            .child(icon_slot)
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(if is_dir || is_selected {
                                                        self.theme.text_primary
                                                    } else {
                                                        self.theme.text_secondary
                                                    })
                                                    .truncate()
                                                    .child(row.name),
                                            ),
                                    );

                                if is_dir {
                                    row_el = row_el.child(
                                        div()
                                            .id(("drive-row-cd", idx as u64))
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(3.0))
                                            .bg(gpui::rgba(0x3B82F62E))
                                            .font_family(mono_font_family())
                                            .text_size(px(9.5))
                                            .text_color(gpui::rgb(0x93C5FD))
                                            .opacity(0.0)
                                            .group_hover(group_name, |s| s.opacity(1.0))
                                            .hover(|s| {
                                                s.bg(self.theme.accent)
                                                    .text_color(gpui::rgb(0xFFFFFF))
                                            })
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.run_in_active_pane(&cd_cmd_btn, cx);
                                            }))
                                            .child("cd"),
                                    );
                                } else if is_md {
                                    row_el = row_el.child(
                                        div()
                                            .id(("drive-row-md-insert", idx as u64))
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(3.0))
                                            .bg(gpui::rgba(0xFFFFFF18))
                                            .font_family(mono_font_family())
                                            .text_size(px(9.5))
                                            .text_color(self.theme.text_secondary)
                                            .opacity(0.0)
                                            .group_hover(group_name, |s| s.opacity(1.0))
                                            .hover(|s| {
                                                s.bg(self.theme.accent)
                                                    .text_color(gpui::rgb(0xFFFFFF))
                                            })
                                            .tooltip(hint_tooltip("Insert Path into Prompt", None))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.open_markdown = None;
                                                this.insert_in_active_pane(&insert_arg_btn, cx);
                                                cx.notify();
                                            }))
                                            .child(">_"),
                                    );
                                }

                                tree_col = tree_col.child(row_el);
                            }
                            explorer_sec = explorer_sec.child(tree_col);
                        }

                        col = col.child(explorer_sec);
                    }

                    // Visited / Recent Folders (recorded automatically on `cd`)
                    if !recent_folders.is_empty() {
                        let mut rec_sec = div().flex().flex_col().px(px(10.0)).gap(px(2.0)).child(
                            div()
                                .px(px(4.0))
                                .pb(px(2.0))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(self.theme.text_muted)
                                .child("VISITED FOLDERS"),
                        );

                        for (idx, path) in recent_folders.into_iter().take(8).enumerate() {
                            let is_current = path == active_cwd;
                            let name = folder_name(&path);
                            let short = shorten_home(&path);
                            let cd_cmd = shell_cd_command(&path);
                            let remove_path = path.clone();

                            rec_sec = rec_sec.child(
                                div()
                                    .id(("drive-recent-dir", idx as u64))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(if is_current {
                                        self.theme.bg_tab_active
                                    } else {
                                        gpui::rgba(0x00000000)
                                    })
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !is_current {
                                            this.run_in_active_pane(&cd_cmd, cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(if is_current {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(if is_current {
                                                        self.theme.text_primary
                                                    } else {
                                                        self.theme.text_secondary
                                                    })
                                                    .truncate()
                                                    .child(name),
                                            )
                                            .child(
                                                div()
                                                    .font_family(mono_font_family())
                                                    .text_size(px(10.0))
                                                    .text_color(self.theme.text_muted)
                                                    .truncate()
                                                    .child(short),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(("drive-recent-del", idx as u64))
                                            .px(px(4.0))
                                            .text_size(px(11.0))
                                            .text_color(self.theme.text_muted)
                                            .hover(|s| s.text_color(self.theme.danger))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.drive.remove_folder(&remove_path);
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    ),
                            );
                        }
                        col = col.child(rec_sec);
                    }

                    if !project_items.is_empty() {
                        let mut proj_sec = div().flex().flex_col().px(px(10.0)).gap(px(3.0)).child(
                            div()
                                .px(px(4.0))
                                .pb(px(2.0))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(self.theme.text_muted)
                                .child("PROJECT SCRIPTS"),
                        );

                        for item in project_items.into_iter().take(8) {
                            let cmd_insert = item.command.clone();
                            let cmd_run = item.command.clone();
                            proj_sec = proj_sec.child(
                                div()
                                    .id(("drive-proj", item.id))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .px(px(6.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.insert_in_active_pane(&cmd_insert, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .font_family(mono_font_family())
                                                    .text_size(px(10.5))
                                                    .text_color(self.theme.syn_string)
                                                    .child("$_"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(self.theme.text_primary)
                                                    .truncate()
                                                    .child(item.name),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(("drive-proj-run", item.id))
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(gpui::rgba(0xFFFFFF10))
                                            .text_size(px(10.0))
                                            .text_color(self.theme.text_secondary)
                                            .hover(|s| {
                                                s.bg(self.theme.accent)
                                                    .text_color(gpui::rgb(0xFFFFFF))
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.run_in_active_pane(&cmd_run, cx);
                                            }))
                                            .child("▶"),
                                    ),
                            );
                        }
                        col = col.child(proj_sec);
                    }

                    // Personal Workflows
                    let mut pers_sec = div().flex().flex_col().px(px(10.0)).gap(px(3.0)).child(
                        div()
                            .px(px(4.0))
                            .pb(px(2.0))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_muted)
                            .child("WORKFLOWS"),
                    );

                    for item in personal_items {
                        let cmd_insert = item.command.clone();
                        let cmd_run = item.command.clone();
                        let item_id = item.id;
                        let is_custom = !item.builtin;
                        pers_sec = pers_sec.child(
                            div()
                                .id(("drive-wf", item_id))
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .px(px(6.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(self.theme.bg_tab_hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.insert_in_active_pane(&cmd_insert, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .font_family(mono_font_family())
                                                .text_size(px(10.5))
                                                .text_color(self.theme.syn_string)
                                                .child("$_"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(self.theme.text_primary)
                                                .truncate()
                                                .child(item.name),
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
                                                .id(("drive-wf-run", item_id))
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(gpui::rgba(0xFFFFFF10))
                                                .text_size(px(10.0))
                                                .text_color(self.theme.text_secondary)
                                                .hover(|s| {
                                                    s.bg(self.theme.accent)
                                                        .text_color(gpui::rgb(0xFFFFFF))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.run_in_active_pane(&cmd_run, cx);
                                                }))
                                                .child("▶"),
                                        )
                                        .when(is_custom, |el| {
                                            el.child(
                                                div()
                                                    .id(("drive-wf-del", item_id))
                                                    .px(px(4.0))
                                                    .text_size(px(11.0))
                                                    .text_color(self.theme.text_muted)
                                                    .hover(|s| s.text_color(self.theme.danger))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.drive.delete_workflow(item_id);
                                                        cx.notify();
                                                    }))
                                                    .child("×"),
                                            )
                                        }),
                                ),
                        );
                    }
                    col = col.child(pers_sec);

                    // Notebooks
                    let mut nb_sec = div().flex().flex_col().px(px(10.0)).gap(px(3.0)).child(
                        div()
                            .px(px(4.0))
                            .pb(px(2.0))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_muted)
                            .child("NOTEBOOKS"),
                    );
                    for nb in notebooks {
                        let nb_id = nb.id;
                        nb_sec = nb_sec.child(
                            div()
                                .id(("drive-nb", nb_id))
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(6.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(self.theme.bg_tab_hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_notebook_id = Some(nb_id);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .font_family(mono_font_family())
                                                .text_size(px(10.5))
                                                .text_color(gpui::rgb(0x93C5FD))
                                                .child("≡"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(self.theme.text_primary)
                                                .truncate()
                                                .child(nb.title),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(self.theme.text_muted)
                                        .child("›"),
                                ),
                        );
                    }
                    col = col.child(nb_sec);
                    col.into_any_element()
                }
            }
        };

        let resize_handle = div()
            .id("sidebar-resize")
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(5.0))
            .cursor(CursorStyle::ResizeLeftRight)
            .when(self.sidebar_drag_offset.is_some(), |el| {
                el.bg(self.theme.border_focus)
            })
            .hover(|s| s.bg(self.theme.border_focus))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.sidebar_drag_offset =
                        Some(this.visible_sidebar_width(window) - f32::from(ev.position.x));
                    cx.notify();
                }),
            );

        div()
            .relative()
            .flex()
            .flex_col()
            .w(px(sidebar_width))
            .h_full()
            .flex_shrink_0()
            .bg(self.theme.bg_window)
            .border_r_1()
            .border_color(self.theme.border_subtle)
            .child(header)
            .child(body)
            .child(resize_handle)
            .into_any_element()
    }

    fn render_shortcuts_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let rows: &[(&str, &[(&str, &str)])] = &[
            (
                "TABS & SPLIT PANES",
                &[
                    (shortcuts::NEW_TAB, "New tab"),
                    (shortcuts::CLOSE_PANE, "Close pane / tab"),
                    (shortcuts::SPLIT_RIGHT, "Split right"),
                    (shortcuts::SPLIT_DOWN, "Split down"),
                    (shortcuts::PANE_CYCLE, "Next / previous pane"),
                    (shortcuts::TAB_CYCLE, "Next / previous tab"),
                    ("Drag Tab", "Drop on edge to split"),
                ],
            ),
            (
                "SIDEBAR & PROMPT",
                &[
                    (shortcuts::TOGGLE_SIDEBAR_PAIR, "Toggle sidebar"),
                    ("↑  /  ↓", "Pick suggestion (or history)"),
                    ("Tab / → / ↵", "Accept picked suggestion"),
                    ("Esc", "Hide suggestions"),
                    (shortcuts::NEWLINE, "Insert newline"),
                ],
            ),
            (
                "VIEW & TERMINAL",
                &[
                    (shortcuts::TOGGLE_MODE, "Blocks / Classic mode"),
                    (shortcuts::CLEAR_BLOCKS, "Clear blocks"),
                    (shortcuts::ZOOM_TRIPLE, "Zoom in / out / reset"),
                    (shortcuts::SHORTCUTS, "Toggle shortcuts"),
                ],
            ),
        ];

        let mut card = div()
            .flex()
            .flex_col()
            .w(px(460.0))
            .max_w_full()
            .rounded(px(10.0))
            .bg(gpui::rgb(0x181C24))
            .border_1()
            .border_color(gpui::rgb(0x303746))
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(14.0))
                    .py(px(10.0))
                    .bg(gpui::rgb(0x13161D))
                    .border_b_1()
                    .border_color(gpui::rgb(0x2B313E))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_primary)
                            .child("Keyboard Shortcuts"),
                    )
                    .child(
                        div()
                            .id("shortcuts-close")
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .text_size(px(12.0))
                            .text_color(self.theme.text_muted)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| {
                                s.bg(self.theme.bg_tab_hover)
                                    .text_color(self.theme.text_primary)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shortcuts_open = false;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            );

        let mut body = div().flex().flex_col().p(px(14.0)).gap(px(12.0));
        for &(section, items) in rows {
            let mut sec = div().flex().flex_col().gap(px(5.0)).child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.theme.text_muted)
                    .child(section),
            );
            for &(key, desc) in items {
                sec = sec.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py(px(2.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(self.theme.text_secondary)
                                .child(desc),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(gpui::rgba(0x3B82F624))
                                .font_family(mono_font_family())
                                .text_size(px(11.0))
                                .text_color(gpui::rgb(0x93C5FD))
                                .child(key),
                        ),
                );
            }
            body = body.child(sec);
        }

        card = card.child(body);

        deferred(
            div()
                .id("shortcuts-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000066))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.shortcuts_open = false;
                        cx.notify();
                    }),
                )
                .child(card),
        )
        .into_any_element()
    }

    fn render_close_prompt_overlay(
        &self,
        prompt: ClosePrompt,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let tab_count = self.tabs.len();
        let pane_count: usize = self.tabs.iter().map(|t| t.root.pane_count()).sum();
        let tabs_word = if tab_count == 1 { "tab" } else { "tabs" };
        let summary = if pane_count > tab_count {
            format!("You will close {tab_count} {tabs_word} ({pane_count} panes).")
        } else {
            format!("You will close {tab_count} {tabs_word}.")
        };
        let cancel_selected = prompt.selected == ClosePromptChoice::Cancel;
        let confirm_selected = prompt.selected == ClosePromptChoice::Confirm;
        let action = prompt.action;

        let card = div()
            .id("close-prompt-card")
            .track_focus(&self.close_prompt_focus)
            .flex()
            .flex_col()
            .w(px(380.0))
            .max_w_full()
            .rounded(px(10.0))
            .bg(gpui::rgb(0x161A22))
            .border_1()
            .border_color(gpui::rgb(0x303746))
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                if key.eq_ignore_ascii_case("left") {
                    if let Some(p) = &mut this.close_prompt {
                        p.selected = ClosePromptChoice::Cancel;
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("right") {
                    if let Some(p) = &mut this.close_prompt {
                        p.selected = ClosePromptChoice::Confirm;
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("tab") {
                    if let Some(p) = &mut this.close_prompt {
                        p.selected = match p.selected {
                            ClosePromptChoice::Cancel => ClosePromptChoice::Confirm,
                            ClosePromptChoice::Confirm => ClosePromptChoice::Cancel,
                        };
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("escape") {
                    this.dismiss_close_prompt(window, cx);
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("enter")
                    || key.eq_ignore_ascii_case("return")
                    || key.eq_ignore_ascii_case("space")
                {
                    if let Some(p) = this.close_prompt {
                        match p.selected {
                            ClosePromptChoice::Cancel => this.dismiss_close_prompt(window, cx),
                            ClosePromptChoice::Confirm => this.confirm_close(p.action, window, cx),
                        }
                    }
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(16.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_primary)
                            .child("Close Termite?"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(self.theme.text_primary)
                            .child(summary),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(self.theme.text_secondary)
                            .child("Your tabs, split panes, folders, and command blocks will be saved automatically."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .bg(gpui::rgb(0x11141B))
                    .border_t_1()
                    .border_color(self.theme.border_subtle)
                    .child(
                        div()
                            .id("close-prompt-cancel")
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(if cancel_selected {
                                gpui::rgba(0xFFFFFF24)
                            } else {
                                gpui::rgba(0xFFFFFF12)
                            })
                            .border_2()
                            .border_color(if cancel_selected {
                                gpui::rgba(0x93C5FDCC)
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_size(px(12.0))
                            .text_color(self.theme.text_primary)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(gpui::rgba(0xFFFFFF24)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dismiss_close_prompt(window, cx);
                            }))
                            .child("Cancel"),
                    )
                    .child(
                        div()
                            .id("close-prompt-confirm")
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(if confirm_selected {
                                gpui::rgb(0xEF4444)
                            } else {
                                gpui::rgb(0xB91C1C)
                            })
                            .border_2()
                            .border_color(if confirm_selected {
                                gpui::rgba(0xFCA5A5EE)
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::rgb(0xFFFFFF))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(gpui::rgb(0xEF4444)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_close(action, window, cx);
                            }))
                            .child(format!("Close {tab_count} {tabs_word}")),
                    ),
            );

        deferred(
            div()
                .id("close-prompt-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000077))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.dismiss_close_prompt(window, cx);
                    }),
                )
                .child(card),
        )
        .into_any_element()
    }
}

impl Render for TermiteWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sidebar = self.sidebar_open.then(|| self.render_sidebar(window, cx));
        let tab_bar = self.render_tab_bar(window, cx);
        let body = if let Some(md) = &self.open_markdown {
            md.clone().into_any_element()
        } else if let Some((root, panes, active_pane)) = self.tabs.get(self.active_tab).map(|tab| {
            (tab.root.clone(), tab.panes.clone(), tab.active_pane)
        }) {
            let has_multiple = root.pane_count() > 1;
            self.render_split_node(&root, &panes, active_pane, has_multiple, Vec::new(), cx)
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
                    .bg(gpui::rgba(0x3B82F626))
                    .border_2()
                    .border_color(self.theme.accent)
                    .rounded(px(6.0))
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(gpui::rgb(0x181C24))
                            .border_1()
                            .border_color(self.theme.accent)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::rgb(0xECEFF4))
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
                        .bg(gpui::rgb(0x181C24))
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
                                .text_color(gpui::rgb(0x93C5FD))
                                .child(action_text),
                        ),
                )
                .into_any_element()
            });

        let shortcuts_overlay = self
            .shortcuts_open
            .then(|| self.render_shortcuts_overlay(cx));
        let close_prompt_overlay = self
            .close_prompt
            .map(|prompt| self.render_close_prompt_overlay(prompt, cx));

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
                    } else if this.shortcuts_open {
                        this.shortcuts_open = false;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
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
            .children(close_prompt_overlay);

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
