//! A launch's console: the build's and the program's output, the debugger's messages, and for a
//! debug session, a line to evaluate expressions in.

use gleipnir_core::{ConsoleKind, ConsoleLine, Debugger, Launch, LaunchId};
use gleipnir_ui::links::{find_links, resolve};
use gleipnir_ui::text_input::TextInput;
use gleipnir_ui::{ContextMenu, MenuDismissed, Theme};
use gpui::{
    App, AppContext as _, Bounds, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    ScrollStrategy, SharedString, Subscription, TextRun, UniformListScrollHandle, Window, actions,
    anchored, canvas, deferred, div, prelude::*, px, uniform_list,
};
use std::cell::Cell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

actions!(debug_console, [Submit, CopySelection, SelectAll]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("enter", Submit, Some("DebugConsoleInput"))]);
    // On the output, not its input line, which copies and selects its own text.
    let output = Some("ConsoleOutput");
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-c", CopySelection, output),
        KeyBinding::new("cmd-a", SelectAll, output),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-c", CopySelection, output),
        KeyBinding::new("ctrl-shift-c", CopySelection, output),
        KeyBinding::new("ctrl-a", SelectAll, output),
    ]);
}

const LINE_HEIGHT: f32 = 18.;
const FONT_SIZE: f32 = 12.5;
/// Space before each line's text.
const LINE_PADDING: f32 = 10.;

/// A place in the output: a line, and a byte in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConsolePoint {
    pub line: usize,
    pub column: usize,
}

/// A place in a file mentioned in the output was clicked: the file, and a line and column from 0.
pub struct OpenLocation(pub PathBuf, pub usize, pub usize);

impl EventEmitter<OpenLocation> for ConsoleView {}

pub struct ConsoleView {
    debugger: Entity<Debugger>,
    launch: Option<LaunchId>,
    /// A node of the launch's test results, to show only its output.
    test: Option<usize>,
    /// That node's output, by the results' version it was gathered at.
    test_lines: Option<(LaunchId, usize, u64, Rc<Vec<ConsoleLine>>)>,
    scroll: UniformListScrollHandle,
    /// Lines last shown, to follow new output.
    shown: usize,
    /// Where input for the program is typed, and in a debug session, expressions while stopped.
    input: Option<Entity<TextInput>>,
    evaluates: bool,
    focus_handle: FocusHandle,
    /// Text selected with the mouse, as where it started and where it's got to.
    selection: Option<(ConsolePoint, ConsolePoint)>,
    /// Whether the mouse is down extending the selection.
    selecting: bool,
    /// Where the lines were last drawn, to turn the mouse's place into a column.
    list_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    font_family: SharedString,
    menu: Option<(Entity<ContextMenu>, Point<Pixels>, Subscription)>,
    _subscription: Subscription,
}

impl ConsoleView {
    pub fn new(debugger: Entity<Debugger>, evaluates: bool, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&debugger, |_, _, cx| cx.notify());
        Self {
            debugger,
            launch: None,
            test: None,
            test_lines: None,
            scroll: UniformListScrollHandle::new(),
            shown: 0,
            input: Some(cx.new(|cx| {
                TextInput::new(
                    if evaluates {
                        "Input to the program, or an expression to evaluate while stopped"
                    } else {
                        "Input to the program"
                    },
                    cx,
                )
            })),
            evaluates,
            focus_handle: cx.focus_handle(),
            selection: None,
            selecting: false,
            list_bounds: Rc::default(),
            font_family: SharedString::default(),
            menu: None,
            _subscription: subscription,
        }
    }

    /// What has focus while the output, rather than the input line, is being used.
    pub fn output_focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    /// The text of one line shown.
    fn line_text(&mut self, line: usize, cx: &App) -> Option<String> {
        if let Some(lines) = self.test_output(cx) {
            return lines.get(line).map(|l| l.text.clone());
        }
        let launch = self.debugger.read(cx).launch(self.launch?)?;
        launch.console.get(line).map(|l| l.text.clone())
    }

    /// The byte in a line under an x position in the window, by shaping the line as it's drawn.
    fn column_at(&mut self, line: usize, x: Pixels, window: &Window, cx: &App) -> usize {
        let Some(text) = self.line_text(line, cx) else {
            return 0;
        };
        let left = self.list_bounds.get().map_or(px(0.), |b| b.left()) + px(LINE_PADDING);
        let font = gpui::Font {
            family: self.font_family.clone(),
            ..gpui::font(self.font_family.clone())
        };
        let run = TextRun {
            len: text.len(),
            font,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            window
                .text_system()
                .shape_line(SharedString::from(text), px(FONT_SIZE), &[run], None);
        gleipnir_ui::closest_index(&shaped, (x - left).max(px(0.)))
    }

    /// Selects from one place to another, as dragging does.
    pub fn select(&mut self, from: ConsolePoint, to: ConsolePoint, cx: &mut Context<Self>) {
        self.selection = Some((from, to));
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let count = self.line_count(cx);
        if count == 0 {
            return;
        }
        let end = self.line_text(count - 1, cx).map_or(0, |t| t.len());
        self.select(
            ConsolePoint { line: 0, column: 0 },
            ConsolePoint {
                line: count - 1,
                column: end,
            },
            cx,
        );
    }

    /// The selected text, lines joined by newlines.
    pub fn selected_text(&mut self, cx: &App) -> Option<String> {
        let (a, b) = self.selection?;
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if start == end {
            return None;
        }
        let mut parts = Vec::new();
        for line in start.line..=end.line {
            let text = self.line_text(line, cx).unwrap_or_default();
            let from = if line == start.line { start.column } else { 0 };
            let to = if line == end.line {
                end.column
            } else {
                text.len()
            };
            parts.push(
                text.get(from.min(to)..to.min(text.len()))
                    .unwrap_or("")
                    .to_string(),
            );
        }
        Some(parts.join("\n"))
    }

    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Everything shown, for Copy All.
    pub fn copy_all(&mut self, cx: &mut Context<Self>) {
        let count = self.line_count(cx);
        let text: Vec<String> = (0..count)
            .map(|line| self.line_text(line, cx).unwrap_or_default())
            .collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.join("\n")));
    }

    /// The part of a line that's selected, as bytes.
    fn selected_in(&self, line: usize, len: usize) -> Option<Range<usize>> {
        let (a, b) = self.selection?;
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if start == end || line < start.line || line > end.line {
            return None;
        }
        let from = if line == start.line { start.column } else { 0 };
        let to = if line == end.line { end.column } else { len };
        Some(from.min(len)..to.min(len))
    }

    fn mouse_down(
        &mut self,
        line: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Copying goes to the output, not the input line below it.
        window.focus(&self.focus_handle, cx);
        let column = self.column_at(line, event.position.x, window, cx);
        let point = ConsolePoint { line, column };
        self.selection = match (event.modifiers.shift, self.selection) {
            (true, Some((anchor, _))) => Some((anchor, point)),
            _ => Some((point, point)),
        };
        self.selecting = true;
        cx.notify();
    }

    fn mouse_moved(
        &mut self,
        line: usize,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selecting || !event.dragging() {
            return;
        }
        let column = self.column_at(line, event.position.x, window, cx);
        if let Some((anchor, _)) = self.selection {
            self.selection = Some((anchor, ConsolePoint { line, column }));
            cx.notify();
        }
    }

    fn deploy_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let console = cx.weak_entity();
        let has_selection = self.selected_text(cx).is_some();
        let menu = cx.new(|cx| {
            let copy_all = console.clone();
            let mut menu = ContextMenu::new(cx);
            if has_selection {
                let console = console.clone();
                menu = menu.item("Copy", None, move |_, cx| {
                    console.update(cx, |c, cx| c.copy_selection(cx)).ok();
                });
            }
            menu.item("Copy All", None, move |_, cx| {
                copy_all.update(cx, |c, cx| c.copy_all(cx)).ok();
            })
        });
        window.focus(&menu.read(cx).focus_handle(cx), cx);
        let subscription =
            cx.subscribe_in(&menu, window, |this, _, _: &MenuDismissed, window, cx| {
                this.menu = None;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            });
        self.menu = Some((menu, position, subscription));
        cx.notify();
    }

    pub fn show(&mut self, launch: Option<LaunchId>, cx: &mut Context<Self>) {
        if self.launch != launch {
            self.launch = launch;
            self.test = None;
            self.shown = 0;
            self.selection = None;
            cx.notify();
        }
    }

    /// Shows only a test's output, or with `None`, everything.
    pub fn show_test(&mut self, test: Option<usize>, cx: &mut Context<Self>) {
        if self.test != test {
            self.test = test;
            self.shown = 0;
            self.selection = None;
            cx.notify();
        }
    }

    /// The lines shown: the launch's console, or the chosen test's output.
    fn test_output(&mut self, cx: &App) -> Option<Rc<Vec<ConsoleLine>>> {
        let (id, test) = (self.launch?, self.test?);
        let launch = self.debugger.read(cx).launch(id)?;
        let tests = launch.tests.as_ref()?;
        if let Some((cached_id, cached_test, version, lines)) = &self.test_lines
            && (*cached_id, *cached_test, *version) == (id, test, tests.version())
        {
            return Some(lines.clone());
        }
        let lines = Rc::new(tests.output_of(test));
        self.test_lines = Some((id, test, tests.version(), lines.clone()));
        Some(lines)
    }

    /// The text shown, for tests and the driver.
    pub fn shown_text(&self, cx: &App) -> String {
        let Some(launch) = self.launch.and_then(|id| self.debugger.read(cx).launch(id)) else {
            return String::new();
        };
        let lines = match (self.test, &launch.tests) {
            (Some(test), Some(tests)) => tests.output_of(test),
            _ => launch.console.clone(),
        };
        lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Opens a place mentioned in the output, looking for a relative path where the launch ran,
    /// and beside its program and tests.
    pub fn open_link(
        &mut self,
        path: &str,
        line: u32,
        column: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let Some(launch) = self.launch.and_then(|id| self.debugger.read(cx).launch(id)) else {
            return;
        };
        if let Some(found) = resolve(path, &link_folders(launch)) {
            cx.emit(OpenLocation(
                found,
                line.saturating_sub(1) as usize,
                column.unwrap_or(1).saturating_sub(1) as usize,
            ));
        }
    }

    pub fn input(&self) -> Option<&Entity<TextInput>> {
        self.input.as_ref()
    }

    /// Types a line and presses Enter, for tests and the driver.
    pub fn enter(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(input) = &self.input {
            input.update(cx, |input, cx| input.set_text(text, cx));
        }
        self.submit(cx);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.input else { return };
        // Input goes as typed, spaces and all, and an empty line is an answer too.
        let expression = input.read(cx).text();
        let Some(id) = self.launch else { return };
        let evaluates = self.evaluates;
        let stopped = {
            let d = self.debugger.read(cx);
            d.is_paused() && d.active_debug_launch().map(|l| l.id) == Some(id)
        };
        if evaluates && stopped && expression.trim().is_empty() {
            return;
        }
        input.update(cx, |input, cx| input.set_text("", cx));
        self.debugger.update(cx, |d, cx| {
            if evaluates && stopped {
                d.evaluate_in_console(expression.trim(), cx);
            } else if d.accepts_input(id) {
                d.send_input(id, &expression, cx);
            } else if evaluates {
                d.evaluate_in_console(expression.trim(), cx);
            }
        });
    }

    fn line_count(&mut self, cx: &App) -> usize {
        if let Some(lines) = self.test_output(cx) {
            return lines.len();
        }
        self.launch
            .and_then(|id| self.debugger.read(cx).launch(id))
            .map_or(0, |l| l.console.len())
    }
}

/// Where a launch's relative paths may be from: where it ran, its program's and source's
/// folders, and the folders its tests were found in.
fn link_folders(launch: &Launch) -> Vec<PathBuf> {
    let target = &launch.target;
    let mut folders = vec![target.cwd.clone()];
    for path in [&target.program, &target.source].into_iter().flatten() {
        let folder = if path.is_dir() {
            path.clone()
        } else {
            path.parent().map(PathBuf::from).unwrap_or_default()
        };
        folders.push(folder);
    }
    if let Some(tests) = &launch.tests {
        for node in tests.nodes() {
            if let Some((file, _)) = &node.location
                && let Some(folder) = file.parent()
                && !folders.iter().any(|f| f == folder)
            {
                folders.push(folder.to_path_buf());
            }
        }
    }
    folders
}

impl Focusable for ConsoleView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.input {
            Some(input) => input.read(cx).focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl Render for ConsoleView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let count = self.line_count(cx);
        if count > self.shown {
            self.scroll
                .scroll_to_item(count.saturating_sub(1), ScrollStrategy::Bottom);
        }
        self.shown = count;
        let lines = cx.processor(|this, range: Range<usize>, _, cx| {
            let theme = cx.global::<Theme>().clone();
            let first = range.start;
            let shown: Vec<ConsoleLine> = match this.test_output(cx) {
                Some(lines) => range.filter_map(|i| lines.get(i).cloned()).collect(),
                None => {
                    let debugger = this.debugger.read(cx);
                    let Some(launch) = this.launch.and_then(|id| debugger.launch(id)) else {
                        return Vec::new();
                    };
                    range
                        .filter_map(|i| launch.console.get(i).cloned())
                        .collect()
                }
            };
            shown
                .into_iter()
                .enumerate()
                .map(|(offset, line)| {
                    let row = first + offset;
                    let color = match line.kind {
                        ConsoleKind::Stdout => theme.text,
                        ConsoleKind::Stderr | ConsoleKind::Error => theme.error,
                        ConsoleKind::Info => theme.text_muted,
                        ConsoleKind::Input => theme.accent,
                        ConsoleKind::Result => theme.syntax.string,
                    };
                    let mut row_div = div()
                        .id(("console-line", row))
                        .h(px(LINE_HEIGHT))
                        .px(px(LINE_PADDING))
                        .flex()
                        .flex_row()
                        .whitespace_nowrap()
                        .cursor_text()
                        .text_color(color)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                this.mouse_down(row, event, window, cx)
                            }),
                        )
                        .on_mouse_move(cx.listener(
                            move |this, event: &MouseMoveEvent, window, cx| {
                                this.mouse_moved(row, event, window, cx)
                            },
                        ));
                    // A selected line is drawn as plain text around its selection.
                    if let Some(selected) = this.selected_in(row, line.text.len()) {
                        let text = &line.text;
                        let at = |i: usize| {
                            let mut i = i.min(text.len());
                            while !text.is_char_boundary(i) {
                                i -= 1;
                            }
                            i
                        };
                        let (from, to) = (at(selected.start), at(selected.end));
                        if from > 0 {
                            row_div = row_div.child(text[..from].to_string());
                        }
                        let chosen = if from < to { &text[from..to] } else { " " };
                        row_div = row_div
                            .child(div().bg(theme.editor_selection).child(chosen.to_string()));
                        if to < text.len() {
                            row_div = row_div.child(text[to..].to_string());
                        }
                        return row_div;
                    }
                    if line.text.is_empty() {
                        return row_div.child(" ");
                    }
                    let mut at = 0;
                    for (index, link) in find_links(&line.text).into_iter().enumerate() {
                        if link.range.start > at {
                            row_div = row_div.child(line.text[at..link.range.start].to_string());
                        }
                        let (path, number, column) = (link.path.clone(), link.line, link.column);
                        row_div = row_div.child(
                            div()
                                .id(("console-link", index))
                                .text_color(theme.accent)
                                .underline()
                                .cursor_pointer()
                                .child(line.text[link.range.clone()].to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_link(&path, number, column, cx)
                                })),
                        );
                        at = link.range.end;
                    }
                    if at < line.text.len() {
                        row_div = row_div.child(line.text[at..].to_string());
                    }
                    row_div
                })
                .collect::<Vec<_>>()
        });
        let font = gleipnir_editor::editor_font_family(window, cx);
        self.font_family = font.clone().into();
        let list_bounds = self.list_bounds.clone();
        let menu = self.menu.as_ref().map(|(menu, position, _)| {
            deferred(
                anchored()
                    .position(*position)
                    .snap_to_window()
                    .child(menu.clone()),
            )
            .with_priority(2)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(font)
            .text_size(px(FONT_SIZE))
            .child(
                div()
                    .key_context("ConsoleOutput")
                    .track_focus(&self.focus_handle)
                    .debug_selector(|| "console-output".into())
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .on_action(
                        cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)),
                    )
                    .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.selecting = false),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.deploy_menu(event.position, window, cx)
                        }),
                    )
                    .child(
                        canvas(move |b, _, _| list_bounds.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(
                        uniform_list("console", count, lines)
                            .track_scroll(&self.scroll)
                            .size_full()
                            .py(px(4.)),
                    ),
            )
            .children(menu)
            .when_some(self.input.clone(), |d, input| {
                d.child(
                    div()
                        .key_context("DebugConsoleInput")
                        .on_action(cx.listener(|this, _: &Submit, _, cx| this.submit(cx)))
                        .flex_none()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .px(px(10.))
                        .py(px(4.))
                        .border_t_1()
                        .border_color(theme.border)
                        .child(div().text_color(theme.accent).child(">"))
                        .child(div().flex_1().child(input)),
                )
            })
    }
}
