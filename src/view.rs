//! 통합 문서 창: 입력, 선택, 파일 동작.

use std::{
    collections::HashMap,
    ops::Range as Span,
    path::{Path, PathBuf},
};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, ElementInputHandler,
    EntityInputHandler, FocusHandle, Focusable, KeyBinding, LongPressEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathPromptOptions, Pixels, Point, PromptLevel,
    ScrollEvent, SharedString, Stateful, TouchPhase, UTF16Selection, Window, actions, canvas, div,
    point, prelude::*, px, rgb, size,
};
use ironcalc_base::cell::CellValue;

use crate::{
    book::{Book, LAST_COLUMN, LAST_ROW, Range, column_name},
    edit::{Edit, utf16_offset},
    grid::{self, HEADER_HEIGHT, Hit, Layout, Scene},
    print::{self, page::Sheet},
    ui,
};

/// 휠을 이만큼 굴리면 한 칸 움직인다.
const WHEEL_ROW: f32 = 25.;
const WHEEL_COLUMN: f32 = 60.;
/// 채우기 색 (진한 색과 옅은 색).
const STRONG: [u32; 8] = [
    0xffff00, 0xffc000, 0xff0000, 0x92d050, 0x00b050, 0x00b0f0, 0x0070c0, 0x7030a0,
];
const PALE: [u32; 8] = [
    0xfff2cc, 0xfce4d6, 0xf8cbad, 0xe2efda, 0xc6e0b4, 0xddebf7, 0xd9d2e9, 0xd9d9d9,
];
/// 합계를 계산하는 칸 수의 한계.
const SUMMARY_LIMIT: i64 = 100_000;

macro_rules! commands {
    ($($key:literal => $action:ident),* $(,)?) => {
        actions!(sheet, [$($action),*]);

        pub fn bind_keys(cx: &mut App) {
            cx.bind_keys([$(KeyBinding::new($key, $action, Some("Sheet"))),*]);
        }
    };
}

commands!(
    "up" => Up,
    "down" => Down,
    "left" => Left,
    "right" => Right,
    "shift-up" => SelectUp,
    "shift-down" => SelectDown,
    "shift-left" => SelectLeft,
    "shift-right" => SelectRight,
    "ctrl-up" => JumpUp,
    "ctrl-down" => JumpDown,
    "ctrl-left" => JumpLeft,
    "ctrl-right" => JumpRight,
    "ctrl-shift-up" => SelectJumpUp,
    "ctrl-shift-down" => SelectJumpDown,
    "ctrl-shift-left" => SelectJumpLeft,
    "ctrl-shift-right" => SelectJumpRight,
    "home" => Home,
    "end" => End,
    "ctrl-home" => First,
    "ctrl-end" => Last,
    "pageup" => PageUp,
    "pagedown" => PageDown,
    "ctrl-pageup" => PreviousSheet,
    "ctrl-pagedown" => NextSheet,
    "enter" => Confirm,
    "shift-enter" => ConfirmUp,
    "tab" => NextCell,
    "shift-tab" => PreviousCell,
    "alt-enter" => Newline,
    "escape" => Cancel,
    "delete" => Delete,
    "backspace" => Backspace,
    "f2" => EditCell,
    "ctrl-a" => SelectAll,
    "ctrl-c" => Copy,
    "ctrl-x" => Cut,
    "ctrl-v" => Paste,
    "ctrl-z" => Undo,
    "ctrl-y" => Redo,
    "ctrl-s" => Save,
    "ctrl-shift-s" => SaveAs,
    "ctrl-o" => Open,
    "ctrl-n" => New,
    "ctrl-p" => Print,
);

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Up,
    Down,
    Left,
    Right,
}

struct Editing {
    buffer: Edit,
    /// 바로 입력을 시작했으면 방향키가 입력을 끝내고 칸을 옮긴다.
    arrows_move: bool,
}

/// 시트마다 기억하는 위치.
#[derive(Clone, Copy)]
struct Position {
    active: (i32, i32),
    extent: (i32, i32),
    top: i32,
    left: i32,
}

impl Default for Position {
    fn default() -> Self {
        Self {
            active: (1, 1),
            extent: (1, 1),
            top: 1,
            left: 1,
        }
    }
}

pub struct SheetView {
    book: Book,
    sheet: u32,
    at: Position,
    positions: HashMap<u32, Position>,
    editing: Option<Editing>,
    focus_handle: FocusHandle,
    /// 마지막으로 그린 표의 배치와 위치.
    layout: Layout,
    origin: Point<Pixels>,
    /// 입력 커서의 위치 (x, y, 높이). IME 창을 여기에 띄운다.
    caret: Option<(f32, f32, f32)>,
    dragging: Option<Hit>,
    wheel: (f32, f32),
    status: Option<SharedString>,
    /// 선택 범위의 합계 표시: (계산한 조건, 글).
    summary: Option<((u64, u32, Range), String)>,
    title: String,
    discard: bool,
}

impl SheetView {
    pub fn new(book: Book, status: Option<String>, cx: &mut Context<Self>) -> Self {
        let sheet = book.sheets().first().map_or(0, |s| s.0);
        let mut view = Self {
            book,
            sheet,
            at: Position::default(),
            positions: HashMap::new(),
            editing: None,
            focus_handle: cx.focus_handle(),
            layout: Layout::default(),
            origin: Point::default(),
            caret: None,
            dragging: None,
            wheel: (0., 0.),
            status: status.map(Into::into),
            summary: None,
            title: String::new(),
            discard: false,
        };
        view.select_cell(1, 1);
        view
    }

    fn selection(&self) -> Range {
        let mut range = Range::new(self.at.active, self.at.extent);
        // 병합한 칸에 걸치면 전체를 포함할 때까지 넓힌다.
        let Ok(worksheet) = self.book.model().workbook.worksheet(self.sheet) else {
            return range;
        };
        loop {
            let before = range;
            for m in &worksheet.merged_cells {
                let (bottom, right) = (m.row + m.height - 1, m.column + m.width - 1);
                if m.row <= range.bottom
                    && bottom >= range.top
                    && m.column <= range.right
                    && right >= range.left
                {
                    range.top = range.top.min(m.row);
                    range.left = range.left.min(m.column);
                    range.bottom = range.bottom.max(bottom);
                    range.right = range.right.max(right);
                }
            }
            if range == before {
                return range;
            }
        }
    }

    /// 병합한 칸이면 내용이 있는 첫 칸으로.
    fn anchor(&self, row: i32, column: i32) -> (i32, i32) {
        self.book
            .merged(self.sheet, row, column)
            .map_or((row, column), |m| (m.top, m.left))
    }

    fn select_cell(&mut self, row: i32, column: i32) {
        self.at.active = self.anchor(row, column);
        self.at.extent = self.at.active;
    }

    /// 화면 밖의 칸이 보이게 스크롤한다.
    fn reveal(&mut self, (row, column): (i32, i32)) {
        if self.layout.height <= 0. {
            return;
        }
        let Ok(worksheet) = self.book.model().workbook.worksheet(self.sheet) else {
            return;
        };
        let (frozen_rows, frozen_columns) = (worksheet.frozen_rows, worksheet.frozen_columns);
        let (book, sheet) = (&self.book, self.sheet);
        self.at.top = grid::reveal(
            self.at.top,
            row,
            frozen_rows,
            self.layout.height - HEADER_HEIGHT,
            |r| grid::row_size(book, sheet, r),
        );
        self.at.left = grid::reveal(
            self.at.left,
            column,
            frozen_columns,
            self.layout.width - self.layout.header_width,
            |c| grid::column_size(book, sheet, c),
        );
    }

    /// `from`에서 한 칸 옮긴 위치. 병합한 칸과 숨긴 칸은 건너뛴다.
    fn neighbor(&self, from: (i32, i32), direction: Direction) -> (i32, i32) {
        let area = self
            .book
            .merged(self.sheet, from.0, from.1)
            .unwrap_or(Range::new(from, from));
        let (mut row, mut column) = from;
        match direction {
            Direction::Up => row = area.top - 1,
            Direction::Down => row = area.bottom + 1,
            Direction::Left => column = area.left - 1,
            Direction::Right => column = area.right + 1,
        }
        loop {
            if !(1..=LAST_ROW).contains(&row) || !(1..=LAST_COLUMN).contains(&column) {
                return from;
            }
            match direction {
                Direction::Up if grid::row_size(&self.book, self.sheet, row) <= 0. => row -= 1,
                Direction::Down if grid::row_size(&self.book, self.sheet, row) <= 0. => row += 1,
                Direction::Left if grid::column_size(&self.book, self.sheet, column) <= 0. => {
                    column -= 1
                }
                Direction::Right if grid::column_size(&self.book, self.sheet, column) <= 0. => {
                    column += 1
                }
                _ => return (row, column),
            }
        }
    }

    /// 데이터 덩어리의 끝이나 다음 덩어리의 시작.
    fn jump_target(&self, (row, column): (i32, i32), direction: Direction) -> (i32, i32) {
        let vertical = matches!(direction, Direction::Up | Direction::Down);
        let forward = matches!(direction, Direction::Down | Direction::Right);
        let Ok(worksheet) = self.book.model().workbook.worksheet(self.sheet) else {
            return (row, column);
        };
        let current = if vertical { row } else { column };
        let mut filled: Vec<i32> = worksheet
            .sheet_data
            .cells()
            .filter(|&(r, c, _)| if vertical { c == column } else { r == row })
            .map(|(r, c, _)| if vertical { r } else { c })
            .filter(|&i| {
                let (r, c) = if vertical { (i, column) } else { (row, i) };
                !self.book.text(self.sheet, r, c).is_empty()
            })
            .collect();
        filled.sort_unstable();
        let target = jump(
            &filled,
            current,
            forward,
            if vertical { LAST_ROW } else { LAST_COLUMN },
        );
        if vertical {
            (target, column)
        } else {
            (row, target)
        }
    }

    fn go(&mut self, direction: Direction, extend: bool, far: bool, cx: &mut Context<Self>) {
        let from = if extend {
            self.at.extent
        } else {
            self.at.active
        };
        let to = if far {
            self.jump_target(from, direction)
        } else if extend {
            // 선택한 범위의 끝에서 옮긴다.
            let (mut row, mut column) = from;
            match direction {
                Direction::Up => row = (row - 1).max(1),
                Direction::Down => row = (row + 1).min(LAST_ROW),
                Direction::Left => column = (column - 1).max(1),
                Direction::Right => column = (column + 1).min(LAST_COLUMN),
            }
            (row, column)
        } else {
            self.neighbor(from, direction)
        };
        if extend {
            self.at.extent = to;
        } else {
            self.select_cell(to.0, to.1);
        }
        self.reveal(to);
        cx.notify();
    }

    /// 방향키. 입력 중이면 커서를 옮기거나 입력을 끝낸다.
    fn arrow(
        &mut self,
        direction: Direction,
        extend: bool,
        far: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editing) = &mut self.editing {
            if !editing.arrows_move {
                match direction {
                    Direction::Left => editing.buffer.step(false),
                    Direction::Right => editing.buffer.step(true),
                    Direction::Up => editing.buffer.move_to_end(false),
                    Direction::Down => editing.buffer.move_to_end(true),
                }
                return self.typed(window, cx);
            }
            if !self.commit(window, cx) {
                return;
            }
        }
        self.go(direction, extend, far, cx);
    }

    fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn start_editing(&mut self, text: String, arrows_move: bool) {
        self.status = None;
        self.reveal(self.at.active);
        self.editing = Some(Editing {
            buffer: Edit::new(text),
            arrows_move,
        });
    }

    fn edit_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.editing {
            Some(editing) => editing.arrows_move = !editing.arrows_move,
            None => {
                let (row, column) = self.at.active;
                let content = self.book.content(self.sheet, row, column);
                self.start_editing(content, false);
            }
        }
        self.typed(window, cx);
    }

    /// 입력 중인 글을 칸에 넣는다. 실패하면 입력 상태를 유지하고 거짓.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(editing) = self.editing.take() else {
            return true;
        };
        let (row, column) = self.at.active;
        let result = self.book.set(self.sheet, row, column, &editing.buffer.text);
        let done = result.is_ok();
        if let Err(error) = result {
            self.status = Some(format!("입력하지 못했습니다: {error}").into());
            self.editing = Some(editing);
        }
        self.typed(window, cx);
        done
    }

    fn confirm(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        if self.commit(window, cx) {
            let to = self.neighbor(self.at.active, direction);
            self.select_cell(to.0, to.1);
            self.reveal(to);
            cx.notify();
        }
    }

    fn report(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.status = result.err().map(Into::into);
        cx.notify();
    }

    fn erase(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            editing.buffer.erase(forward);
            return self.typed(window, cx);
        }
        if forward {
            let result = self.book.clear(self.sheet, self.selection());
            self.report(result, cx);
        } else {
            self.start_editing(String::new(), false);
            self.typed(window, cx);
        }
    }

    fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            cx.write_to_clipboard(ClipboardItem::new_string(editing.buffer.text.clone()));
            return;
        }
        match self.book.copy(self.sheet, self.selection(), cut) {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.status = Some(
                    if cut {
                        "잘라냈습니다"
                    } else {
                        "복사했습니다"
                    }
                    .into(),
                );
            }
            Err(error) => self.status = Some(error.into()),
        }
        cx.notify();
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if let Some(editing) = &mut self.editing {
            editing.buffer.insert(None, &text.replace("\r\n", "\n"));
            return self.typed(window, cx);
        }
        match self.book.paste(self.sheet, self.selection(), &text) {
            Ok(pasted) => {
                self.at.active = (pasted.top, pasted.left);
                self.at.extent = (pasted.bottom, pasted.right);
                self.status = None;
            }
            Err(error) => self.status = Some(error.into()),
        }
        cx.notify();
    }

    fn fill(&mut self, color: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        if self.commit(window, cx) {
            let result = self.book.fill(self.sheet, self.selection(), color);
            self.report(result, cx);
        }
    }

    /// 색 하나를 고르는 작은 네모.
    fn swatch(color: u32, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        div()
            .id(("fill", color as usize))
            .flex_none()
            .size(px(18.))
            .rounded(px(3.))
            .border_1()
            .border_color(rgb(ui::LINE))
            .bg(rgb(color))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(ui::ACCENT)))
            .on_click(cx.listener(move |this, _, window, cx| this.fill(Some(color), window, cx)))
    }

    fn print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit(window, cx) {
            return;
        }
        match Sheet::new(&self.book, self.sheet) {
            Ok(sheet) => print::open_dialog(
                self.file_name(),
                sheet,
                window,
                cx,
                |this: &mut Self, message, cx| {
                    this.status = message.map(Into::into);
                    cx.notify();
                },
            ),
            Err(error) => self.status = Some(error.into()),
        }
        cx.notify();
    }

    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        let result = if redo {
            self.book.redo()
        } else {
            self.book.undo()
        };
        self.report(result, cx);
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        self.at.active = (1, 1);
        self.at.extent = (LAST_ROW, LAST_COLUMN);
        cx.notify();
    }

    fn switch_sheet(&mut self, sheet: u32, window: &mut Window, cx: &mut Context<Self>) {
        if sheet == self.sheet || !self.commit(window, cx) {
            return;
        }
        self.positions.insert(self.sheet, self.at);
        self.at = self.positions.get(&sheet).copied().unwrap_or_default();
        self.sheet = sheet;
        cx.notify();
    }

    fn adjacent_sheet(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sheets = self.book.sheets();
        let Some(index) = sheets.iter().position(|s| s.0 == self.sheet) else {
            return;
        };
        let next = if forward {
            sheets.get(index + 1)
        } else {
            index.checked_sub(1).and_then(|i| sheets.get(i))
        };
        if let Some(&(sheet, _)) = next {
            self.switch_sheet(sheet, window, cx);
        }
    }

    fn mouse_hit(&self, position: Point<Pixels>) -> Option<Hit> {
        let local = position - self.origin;
        self.layout.hit(f32::from(local.x), f32::from(local.y))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let Some(hit) = self.mouse_hit(event.position) else {
            return;
        };
        // 입력 중인 칸을 다시 누른 것은 그대로 둔다.
        if self.editing.is_some() {
            if hit == Hit::Cell(self.at.active.0, self.at.active.1) {
                return;
            }
            if !self.commit(window, cx) {
                return;
            }
        }
        let extend = event.modifiers.shift;
        match hit {
            Hit::Cell(row, column) => {
                if extend {
                    self.at.extent = (row, column);
                } else {
                    self.select_cell(row, column);
                    if event.click_count == 2 {
                        return self.edit_cell(window, cx);
                    }
                }
            }
            Hit::Row(row) => {
                if !extend {
                    self.at.active = (row, 1);
                }
                self.at.extent = (row, LAST_COLUMN);
            }
            Hit::Column(column) => {
                if !extend {
                    self.at.active = (1, column);
                }
                self.at.extent = (LAST_ROW, column);
            }
            Hit::Corner => return self.select_all(cx),
        }
        self.dragging = Some(hit);
        self.typed(window, cx);
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.dragging.is_none() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = None;
            return;
        }
        self.drag_to(event.position, cx);
    }

    /// 끌고 있는 선택을 `position`까지 넓힌다.
    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(start) = self.dragging else { return };
        let local = position - self.origin;
        let (x, y) = (f32::from(local.x), f32::from(local.y));
        // 표 밖으로 끌면 스크롤한다.
        let inside = (
            x.clamp(self.layout.header_width, self.layout.width - 1.),
            y.clamp(HEADER_HEIGHT, self.layout.height - 1.),
        );
        let Some(Hit::Cell(mut row, mut column)) = self.layout.hit(inside.0, inside.1) else {
            return;
        };
        if y > self.layout.height {
            row = (row + 1).min(LAST_ROW);
        } else if y < HEADER_HEIGHT {
            row = (row - 1).max(1);
        }
        if x > self.layout.width {
            column = (column + 1).min(LAST_COLUMN);
        } else if x < self.layout.header_width {
            column = (column - 1).max(1);
        }
        let target = match start {
            Hit::Row(_) => (row, LAST_COLUMN),
            Hit::Column(_) => (LAST_ROW, column),
            _ => (row, column),
        };
        if target != self.at.extent {
            self.at.extent = target;
            match start {
                Hit::Row(_) => self.reveal((row, self.at.left)),
                Hit::Column(_) => self.reveal((self.at.top, column)),
                _ => self.reveal(target),
            }
            cx.notify();
        }
    }

    /// 길게 누른 칸을 고르고, 누른 채 끌면 범위를 넓힌다. 칸이 아니면 거짓.
    fn touch_select(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        window.focus(&self.focus_handle, cx);
        let Some(hit @ Hit::Cell(row, column)) = self.mouse_hit(position) else {
            return false;
        };
        if self.editing.is_some() && !self.commit(window, cx) {
            return false;
        }
        self.select_cell(row, column);
        self.dragging = Some(hit);
        self.typed(window, cx);
        true
    }

    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(WHEEL_ROW));
        let (mut x, mut y) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.shift && x == 0. {
            (x, y) = (y, 0.);
        }
        self.wheel.0 += x;
        self.wheel.1 += y;
        let columns = (self.wheel.0 / WHEEL_COLUMN) as i32;
        let rows = (self.wheel.1 / WHEEL_ROW) as i32;
        if columns == 0 && rows == 0 {
            return;
        }
        self.wheel.0 -= columns as f32 * WHEEL_COLUMN;
        self.wheel.1 -= rows as f32 * WHEEL_ROW;
        self.at.left = (self.at.left - columns).clamp(1, LAST_COLUMN);
        self.at.top = (self.at.top - rows).clamp(1, LAST_ROW);
        cx.notify();
    }

    fn page(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit(window, cx) {
            return;
        }
        let count = (self.layout.rows.len() as i32 - 1).max(1);
        let step = if down { count } else { -count };
        self.at.top = (self.at.top + step).clamp(1, LAST_ROW);
        let row = (self.at.active.0 + step).clamp(1, LAST_ROW);
        self.select_cell(row, self.at.active.1);
        self.reveal(self.at.active);
        cx.notify();
    }

    fn jump_to(&mut self, cell: (i32, i32), cx: &mut Context<Self>) {
        self.select_cell(cell.0, cell.1);
        self.reveal(self.at.active);
        cx.notify();
    }

    fn home_end(&mut self, end: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            editing.buffer.move_to_end(end);
            return self.typed(window, cx);
        }
        let row = self.at.active.0;
        let column = if end {
            self.jump_target((row, LAST_COLUMN), Direction::Left).1
        } else {
            1
        };
        self.jump_to((row, column), cx);
    }

    fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit(window, cx) {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| this.open_chosen(path, cx)).ok();
            }
        })
        .detach();
    }

    /// 손대지 않은 새 문서면 이 창에서, 아니면 새 창에서 연다.
    fn open_chosen(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.book.path.is_some() || self.book.is_modified() || self.editing.is_some() {
            return cx.defer(move |cx| crate::open_window(Some(path), cx));
        }
        match Book::open(&path) {
            Ok(book) => {
                self.sheet = book.sheets().first().map_or(0, |s| s.0);
                self.book = book;
                self.at = Position::default();
                self.positions.clear();
                self.summary = None;
                self.status = None;
                self.select_cell(1, 1);
            }
            Err(error) => self.status = Some(error.into()),
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit(window, cx) {
            return;
        }
        match self.book.path.clone() {
            Some(path) => self.save_to(&path, cx),
            None => self.save_as(window, cx),
        }
    }

    fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit(window, cx) {
            return;
        }
        let directory = self
            .book
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let name = self.file_name();
        let chosen = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut path))) = chosen.await {
                let known = path.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("xlsx") || e.eq_ignore_ascii_case("csv")
                });
                if !known {
                    path.as_mut_os_string().push(".xlsx");
                }
                this.update(cx, |this, cx| this.save_to(&path, cx)).ok();
            }
        })
        .detach();
    }

    fn save_to(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.status = Some(match self.book.save(path, self.sheet) {
            Ok(message) => message.into(),
            Err(error) => format!("저장하지 못했습니다: {error}").into(),
        });
        cx.notify();
    }

    pub fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // 입력 중인 글도 변경 사항이다.
        let committed = self.commit(window, cx);
        if self.discard || (committed && !self.book.is_modified()) {
            return true;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "저장하지 않은 변경 사항이 있습니다",
            Some("저장하지 않고 닫을까요?"),
            &["저장하지 않고 닫기", "취소"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if matches!(answer.await, Ok(0)) {
                this.update_in(cx, |this, window, _| {
                    this.discard = true;
                    window.remove_window();
                })
                .ok();
            }
        })
        .detach();
        false
    }

    fn file_name(&self) -> String {
        self.book
            .path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(
                || "통합 문서.xlsx".into(),
                |name| name.to_string_lossy().into_owned(),
            )
    }

    /// 선택한 숫자들의 개수, 평균, 합계.
    fn summary(&mut self) -> String {
        let range = self.selection();
        let key = (self.book.revision, self.sheet, range);
        if let Some((cached, text)) = &self.summary
            && *cached == key
        {
            return text.clone();
        }
        let mut text = String::new();
        if range.cells() > 1
            && let Ok(worksheet) = self.book.model().workbook.worksheet(self.sheet)
        {
            let (mut count, mut numbers, mut sum, mut seen) = (0, 0, 0.0, 0);
            for (row, column, _) in worksheet.sheet_data.cells() {
                if !range.contains(row, column) {
                    continue;
                }
                seen += 1;
                if seen > SUMMARY_LIMIT {
                    break;
                }
                match self
                    .book
                    .model()
                    .get_cell_value_by_index(self.sheet, row, column)
                {
                    Ok(CellValue::None) | Err(_) => {}
                    Ok(CellValue::Number(value)) => {
                        count += 1;
                        numbers += 1;
                        sum += value;
                    }
                    Ok(_) => count += 1,
                }
            }
            if seen > SUMMARY_LIMIT {
                text = "선택 범위가 넓어 합계를 생략합니다".into();
            } else if numbers > 0 {
                text = format!(
                    "평균 {}   개수 {count}   합계 {}",
                    rounded(sum / f64::from(numbers)),
                    rounded(sum)
                );
            } else if count > 0 {
                text = format!("개수 {count}");
            }
        }
        self.summary = Some((key, text.clone()));
        text
    }

    fn paint_grid(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.layout.height <= 0.;
        self.origin = bounds.origin;
        self.layout = Layout::new(
            &self.book,
            self.sheet,
            self.at.top,
            self.at.left,
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        );
        if first {
            cx.notify();
        }
        window.handle_input(
            &self.focus_handle,
            ElementInputHandler::new(bounds, cx.entity()),
            cx,
        );
        let scene = Scene {
            book: &self.book,
            sheet: self.sheet,
            layout: &self.layout,
            active: self.at.active,
            selection: self.selection(),
            edit: self.editing.as_ref().map(|e| &e.buffer),
        };
        self.caret = grid::paint(&scene, bounds, window, cx);
    }

    /// 이름 상자와 수식 입력줄.
    fn formula_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let range = self.selection();
        let (row, column) = self.at.active;
        let mut name = format!("{}{row}", column_name(column));
        if self.dragging.is_some() && range.cells() > 1 {
            name = format!(
                "{}R × {}C",
                range.bottom - range.top + 1,
                range.right - range.left + 1
            );
        }
        let content = match &self.editing {
            Some(editing) => editing.buffer.text.clone(),
            None => self.book.content(self.sheet, row, column),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(30.))
            .bg(rgb(ui::SURFACE))
            .border_b_1()
            .border_color(rgb(ui::LINE))
            .text_sm()
            .child(
                div()
                    .flex_none()
                    .w(px(96.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_r_1()
                    .border_color(rgb(ui::LINE))
                    .child(name),
            )
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .italic()
                    .text_color(rgb(ui::MUTED))
                    .child("fx"),
            )
            .child(
                div()
                    .id("formula")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .cursor(CursorStyle::IBeam)
                    .child(content.replace(['\r', '\n'], "↵"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.editing.is_none() {
                            this.edit_cell(window, cx);
                        }
                    })),
            )
    }

    fn sheet_tabs(&self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let tabs = self.book.sheets().into_iter().map(|(sheet, name)| {
            let active = sheet == self.sheet;
            div()
                .id(("sheet", sheet as usize))
                .flex()
                .flex_none()
                .items_center()
                .h_full()
                .px_3()
                .cursor_pointer()
                .border_b_2()
                .border_color(rgb(if active { ui::BRAND } else { ui::SURFACE }))
                .when(!active, |tab| tab.text_color(rgb(ui::MUTED)))
                .child(name)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.switch_sheet(sheet, window, cx)),
                )
        });
        div()
            .id("sheets")
            .flex()
            .min_w_0()
            .h_full()
            .overflow_x_scroll()
            .children(tabs)
    }
}

/// `filled`(오름차순)에서 `current` 다음에 멈출 위치.
fn jump(filled: &[i32], current: i32, forward: bool, last: i32) -> i32 {
    let step = if forward { 1 } else { -1 };
    let has = |i: i32| filled.binary_search(&i).is_ok();
    if has(current) && has(current + step) {
        let mut at = current + step;
        while has(at + step) {
            at += step;
        }
        return at;
    }
    let next = if forward {
        filled.iter().copied().find(|&i| i > current)
    } else {
        filled.iter().rev().copied().find(|&i| i < current)
    };
    next.unwrap_or(if forward { last } else { 1 })
}

fn rounded(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

impl Focusable for SheetView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// 입력은 항상 이 창이 받는다. 글자가 들어오면 선택한 칸의 입력이 시작된다.
impl EntityInputHandler for SheetView {
    fn text_for_range(
        &mut self,
        range: Span<usize>,
        adjusted: &mut Option<Span<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let Some(editing) = &self.editing else {
            adjusted.replace(0..0);
            return Some(String::new());
        };
        let range = editing.buffer.range_from_utf16(&range);
        adjusted.replace(editing.buffer.range_to_utf16(&range));
        Some(editing.buffer.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let caret = self
            .editing
            .as_ref()
            .map_or(0, |e| utf16_offset(&e.buffer.text, e.buffer.caret));
        Some(UTF16Selection {
            range: caret..caret,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Span<usize>> {
        let buffer = &self.editing.as_ref()?.buffer;
        buffer.marked.as_ref().map(|m| buffer.range_to_utf16(m))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            editing.buffer.marked = None;
        }
        self.typed(window, cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Span<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_none() {
            if text.is_empty() {
                return;
            }
            self.start_editing(String::new(), true);
        }
        if let Some(editing) = &mut self.editing {
            let range = range.map(|r| editing.buffer.range_from_utf16(&r));
            editing.buffer.insert(range, text);
        }
        self.typed(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Span<usize>>,
        text: &str,
        selected: Option<Span<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_none() {
            if text.is_empty() {
                return;
            }
            self.start_editing(String::new(), true);
        }
        if let Some(editing) = &mut self.editing {
            let range = range.map(|r| editing.buffer.range_from_utf16(&r));
            editing.buffer.compose(range, text, selected);
        }
        self.typed(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _: Span<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // 입력을 시작하기 전에는 선택한 칸의 위치를 알려 준다.
        let (x, y, height) = self.caret.or_else(|| {
            let (row, column) = self.at.active;
            let rect = self.layout.rect(Range::new((row, column), (row, column)))?;
            Some((rect.0 + 4., rect.1, rect.3))
        })?;
        Some(Bounds::new(
            self.origin + point(px(x), px(y)),
            size(px(1.), px(height)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for SheetView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.file_name();
        let modified = if self.book.is_modified() { " •" } else { "" };
        let title = format!("{name}{modified} - OneSheet");
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let entity = cx.entity();

        crate::touch::update(window);
        macro_rules! command {
            ($id:literal, $label:literal, |$this:ident, $window:ident, $cx:ident| $body:expr) => {
                ui::button($id, $label).on_click(cx.listener(|$this, _, $window, $cx| $body))
            };
        }
        let mut files = vec![
            command!("new", "새 문서", |_this, _w, cx| {
                cx.defer(|cx| crate::open_window(None, cx))
            }),
            command!("open", "열기", |this, window, cx| this
                .open_dialog(window, cx)),
            command!("save", "저장", |this, window, cx| this.save(window, cx)),
            command!("save-as", "다른 이름으로", |this, window, cx| {
                this.save_as(window, cx)
            }),
            command!("print-file", "인쇄", |this, window, cx| this
                .print(window, cx)),
        ];
        // 터치 키보드를 보이거나 숨긴다. 마지막 입력이 터치일 때만 둔다.
        if crate::touch::active() {
            files.push(ui::keyboard_button());
        }
        let strong = STRONG.map(|color| Self::swatch(color, cx));
        let pale = PALE.map(|color| Self::swatch(color, cx));
        let ribbon = ui::ribbon()
            .child(ui::group(
                "실행 취소",
                ui::row().child(command!("undo", "↶ 취소", |this, _w, cx| {
                    this.history(false, cx)
                })),
                ui::row().child(command!("redo", "↷ 다시", |this, _w, cx| {
                    this.history(true, cx)
                })),
            ))
            .child(ui::group(
                "클립보드",
                ui::row().child(command!("paste", "붙여넣기", |this, window, cx| {
                    this.paste(window, cx)
                })),
                ui::row()
                    .child(command!("cut", "잘라내기", |this, _w, cx| this.copy(true, cx)))
                    .child(command!("copy", "복사", |this, _w, cx| this.copy(false, cx))),
            ))
            .child(ui::group(
                "채우기 색",
                ui::row().gap_1().children(strong).child(command!(
                    "no-fill",
                    "색 없음",
                    |this, window, cx| { this.fill(None, window, cx) }
                )),
                ui::row().gap_1().children(pale),
            ))
            .child(ui::group(
                "인쇄",
                ui::row().child(command!("print", "인쇄", |this, window, cx| {
                    this.print(window, cx)
                })),
                ui::row(),
            ));

        macro_rules! actions {
            ($element:expr, $($action:ident => |$this:ident, $window:ident, $cx:ident| $body:expr);* $(;)?) => {
                $element$(.on_action(cx.listener(|$this, _: &$action, $window, $cx| $body)))*
            };
        }
        let root = div()
            .key_context("Sheet")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(ui::SURFACE))
            .text_color(rgb(ui::TEXT))
            .font_family("Malgun Gothic");
        let root = actions!(root,
            Up => |this, window, cx| this.arrow(Direction::Up, false, false, window, cx);
            Down => |this, window, cx| this.arrow(Direction::Down, false, false, window, cx);
            Left => |this, window, cx| this.arrow(Direction::Left, false, false, window, cx);
            Right => |this, window, cx| this.arrow(Direction::Right, false, false, window, cx);
            SelectUp => |this, window, cx| this.arrow(Direction::Up, true, false, window, cx);
            SelectDown => |this, window, cx| this.arrow(Direction::Down, true, false, window, cx);
            SelectLeft => |this, window, cx| this.arrow(Direction::Left, true, false, window, cx);
            SelectRight => |this, window, cx| this.arrow(Direction::Right, true, false, window, cx);
            JumpUp => |this, window, cx| this.arrow(Direction::Up, false, true, window, cx);
            JumpDown => |this, window, cx| this.arrow(Direction::Down, false, true, window, cx);
            JumpLeft => |this, window, cx| this.arrow(Direction::Left, false, true, window, cx);
            JumpRight => |this, window, cx| this.arrow(Direction::Right, false, true, window, cx);
            SelectJumpUp => |this, window, cx| this.arrow(Direction::Up, true, true, window, cx);
            SelectJumpDown => |this, window, cx| this.arrow(Direction::Down, true, true, window, cx);
            SelectJumpLeft => |this, window, cx| this.arrow(Direction::Left, true, true, window, cx);
            SelectJumpRight => |this, window, cx| this.arrow(Direction::Right, true, true, window, cx);
            Home => |this, window, cx| this.home_end(false, window, cx);
            End => |this, window, cx| this.home_end(true, window, cx);
            First => |this, window, cx| if this.commit(window, cx) {
                this.jump_to((1, 1), cx)
            };
            Last => |this, window, cx| if this.commit(window, cx) {
                let last = this.book.extent(this.sheet);
                this.jump_to(last, cx)
            };
            PageUp => |this, window, cx| this.page(false, window, cx);
            PageDown => |this, window, cx| this.page(true, window, cx);
            PreviousSheet => |this, window, cx| this.adjacent_sheet(false, window, cx);
            NextSheet => |this, window, cx| this.adjacent_sheet(true, window, cx);
            Confirm => |this, window, cx| this.confirm(Direction::Down, window, cx);
            ConfirmUp => |this, window, cx| this.confirm(Direction::Up, window, cx);
            NextCell => |this, window, cx| this.confirm(Direction::Right, window, cx);
            PreviousCell => |this, window, cx| this.confirm(Direction::Left, window, cx);
            Newline => |this, window, cx| if let Some(editing) = &mut this.editing {
                editing.buffer.insert(None, "\n");
                this.typed(window, cx)
            };
            Cancel => |this, window, cx| {
                this.editing = None;
                this.status = None;
                this.typed(window, cx)
            };
            Delete => |this, window, cx| this.erase(true, window, cx);
            Backspace => |this, window, cx| this.erase(false, window, cx);
            EditCell => |this, window, cx| this.edit_cell(window, cx);
            SelectAll => |this, _w, cx| this.select_all(cx);
            Copy => |this, _w, cx| this.copy(false, cx);
            Cut => |this, _w, cx| this.copy(true, cx);
            Paste => |this, window, cx| this.paste(window, cx);
            Undo => |this, _w, cx| this.history(false, cx);
            Redo => |this, _w, cx| this.history(true, cx);
            Save => |this, window, cx| this.save(window, cx);
            SaveAs => |this, window, cx| this.save_as(window, cx);
            Open => |this, window, cx| this.open_dialog(window, cx);
            New => |_this, _w, cx| cx.defer(|cx| crate::open_window(None, cx));
            Print => |this, window, cx| this.print(window, cx);
        );
        let summary = self.summary();
        let message = match &self.status {
            Some(status) => Some(status.clone()),
            None => (!summary.is_empty()).then(|| summary.clone().into()),
        };
        root.child(ui::title_bar(window, name, files))
            .child(ribbon)
            .child(self.formula_bar(cx))
            .child(
                div()
                    .id("grid")
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_move(cx.listener(|this, event, _, cx| this.mouse_move(event, cx)))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, cx| {
                            this.dragging = None;
                            cx.notify();
                        }),
                    )
                    .on_scroll(cx.listener(|this, event, _, cx| this.scroll(event, cx)))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                select_with_long_press(&entity, window);
                                entity.update(cx, |view, cx| view.paint_grid(bounds, window, cx))
                            },
                        )
                        .size_full(),
                    ),
            )
            .child(
                ui::status_bar()
                    .child(self.sheet_tabs(cx))
                    .child(ui::status(message)),
            )
    }
}

/// 길게 누르면 그 칸을 고르고, 누른 채 끌면 범위를 넓힌다. (한 손가락 끌기는 스크롤이다.)
fn select_with_long_press(entity: &gpui::Entity<SheetView>, window: &mut Window) {
    let entity = entity.clone();
    let area = window.content_mask().bounds;
    window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        match event.phase {
            TouchPhase::Started if area.contains(&event.start_position) => {
                let claimed = entity.update(cx, |view, cx| {
                    view.touch_select(event.start_position, window, cx)
                });
                // 가져가야 이어지는 끌기가 스크롤이 되지 않는다.
                if claimed {
                    window.prevent_default();
                }
            }
            TouchPhase::Moved => {
                entity.update(cx, |view, cx| view.drag_to(event.position, cx));
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                entity.update(cx, |view, cx| {
                    view.dragging = None;
                    cx.notify();
                });
            }
            TouchPhase::Started => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumps_between_blocks() {
        let filled = [2, 3, 4, 8, 9];
        assert_eq!(jump(&filled, 1, true, 100), 2);
        assert_eq!(jump(&filled, 2, true, 100), 4);
        assert_eq!(jump(&filled, 4, true, 100), 8);
        assert_eq!(jump(&filled, 9, true, 100), 100);
        assert_eq!(jump(&filled, 9, false, 100), 8);
        assert_eq!(jump(&filled, 8, false, 100), 4);
        assert_eq!(jump(&filled, 2, false, 100), 1);
        assert_eq!(rounded(2.5), "2.5");
        assert_eq!(rounded(100.0), "100");
    }
}
