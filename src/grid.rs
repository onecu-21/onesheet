//! 표의 화면 배치와 그리기.

use std::collections::HashSet;

use gpui::{
    App, Bounds, ContentMask, FontStyle, FontWeight, Pixels, Point, SharedString,
    StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window, fill, font, point, px, rgb,
    rgba, size,
};
use ironcalc_base::types::{
    BorderItem, BorderStyle, CellType, Color, HorizontalAlignment, VerticalAlignment,
};

use crate::{
    book::{Book, LAST_COLUMN, LAST_ROW, Range, column_name},
    edit::Edit,
    ui,
};

pub const HEADER_HEIGHT: f32 = 22.;
const FONT: &str = "Malgun Gothic";
const PADDING: f32 = 4.;
/// 선택한 범위를 덮는 옅은 색.
const SELECTION: u32 = 0x16a34a1c;

/// 화면에 보이는 행이나 열 하나: (번호, 시작 위치, 크기).
pub type Band = (i32, f32, f32);

/// 마지막으로 배치한 결과. 위치는 표의 왼쪽 위를 기준으로 한다.
#[derive(Default, Clone)]
pub struct Layout {
    pub rows: Vec<Band>,
    pub columns: Vec<Band>,
    pub header_width: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Cell(i32, i32),
    Row(i32),
    Column(i32),
    Corner,
}

/// 행과 열의 화면 크기.
pub fn row_size(book: &Book, sheet: u32, row: i32) -> f32 {
    book.model()
        .get_row_height(sheet, row)
        .map_or(25., |v| v as f32)
}

pub fn column_size(book: &Book, sheet: u32, column: i32) -> f32 {
    book.model()
        .get_column_width(sheet, column)
        .map_or(90., |v| v as f32)
}

/// 고정한 칸 다음에 `first`부터 화면을 채울 때까지의 띠를 만든다.
fn bands(
    start: f32,
    limit: f32,
    frozen: i32,
    first: i32,
    last: i32,
    extent: impl Fn(i32) -> f32,
) -> Vec<Band> {
    let mut result = Vec::new();
    let mut at = start;
    for index in (1..=frozen).chain(first.max(frozen + 1)..=last) {
        if at >= limit {
            break;
        }
        let length = extent(index);
        // 숨긴 행과 열은 크기가 0이다.
        if length > 0. {
            result.push((index, at, length));
            at += length;
        }
    }
    result
}

/// `target`이 보이도록 하는 첫 스크롤 위치.
pub fn reveal(
    first: i32,
    target: i32,
    frozen: i32,
    available: f32,
    extent: impl Fn(i32) -> f32,
) -> i32 {
    if target <= frozen {
        return first;
    }
    let first = first.max(frozen + 1);
    if target <= first {
        return target;
    }
    let frozen_size: f32 = (1..=frozen).map(&extent).sum();
    let mut room = available - frozen_size - extent(target);
    let mut lowest = target;
    while lowest > frozen + 1 {
        let length = extent(lowest - 1);
        if length > room {
            break;
        }
        room -= length;
        lowest -= 1;
    }
    first.max(lowest)
}

impl Layout {
    pub fn new(book: &Book, sheet: u32, top: i32, left: i32, width: f32, height: f32) -> Self {
        let (frozen_rows, frozen_columns) = book
            .model()
            .workbook
            .worksheet(sheet)
            .map_or((0, 0), |w| (w.frozen_rows, w.frozen_columns));
        let rows = bands(HEADER_HEIGHT, height, frozen_rows, top, LAST_ROW, |row| {
            row_size(book, sheet, row)
        });
        let digits = rows.last().map_or(1, |r| r.0.to_string().len());
        let header_width = (digits as f32 * 8. + 14.).max(44.);
        let columns = bands(
            header_width,
            width,
            frozen_columns,
            left,
            LAST_COLUMN,
            |column| column_size(book, sheet, column),
        );
        Self {
            rows,
            columns,
            header_width,
            width,
            height,
        }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let find = |bands: &[Band], at: f32| {
            bands
                .iter()
                .find(|(_, start, length)| at >= *start && at < start + length)
                .map(|band| band.0)
        };
        match (x < self.header_width, y < HEADER_HEIGHT) {
            (true, true) => Some(Hit::Corner),
            (true, false) => find(&self.rows, y).map(Hit::Row),
            (false, true) => find(&self.columns, x).map(Hit::Column),
            (false, false) => Some(Hit::Cell(find(&self.rows, y)?, find(&self.columns, x)?)),
        }
    }

    /// 범위 중 화면에 보이는 부분의 (x, y, 너비, 높이).
    pub fn rect(&self, range: Range) -> Option<(f32, f32, f32, f32)> {
        let span = |bands: &[Band], low: i32, high: i32| {
            let mut visible = bands.iter().filter(|b| b.0 >= low && b.0 <= high);
            let first = visible.next()?;
            let last = visible.next_back().unwrap_or(first);
            Some((first.1, last.1 + last.2 - first.1))
        };
        let (x, width) = span(&self.columns, range.left, range.right)?;
        let (y, height) = span(&self.rows, range.top, range.bottom)?;
        Some((x, y, width, height))
    }
}

/// 그릴 때 필요한 화면 상태.
pub struct Scene<'a> {
    pub book: &'a Book,
    pub sheet: u32,
    pub layout: &'a Layout,
    /// 활성 칸.
    pub active: (i32, i32),
    pub selection: Range,
    pub edit: Option<&'a Edit>,
}

struct Painter<'a, 'b> {
    origin: Point<Pixels>,
    window: &'a mut Window,
    cx: &'b mut App,
}

impl Painter<'_, '_> {
    fn bounds(&self, x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(
            self.origin + point(px(x), px(y)),
            size(px(width.max(0.)), px(height.max(0.))),
        )
    }

    fn quad(&mut self, x: f32, y: f32, width: f32, height: f32, color: u32) {
        let bounds = self.bounds(x, y, width, height);
        self.window.paint_quad(fill(bounds, rgb(color)));
    }

    fn outline(&mut self, (x, y, w, h): (f32, f32, f32, f32), thickness: f32, color: u32) {
        self.quad(x, y, w, thickness, color);
        self.quad(x, y + h - thickness, w, thickness, color);
        self.quad(x, y, thickness, h, color);
        self.quad(x + w - thickness, y, thickness, h, color);
    }

    fn shape(&self, text: &str, size: f32, run: TextRun) -> gpui::ShapedLine {
        self.window.text_system().shape_line(
            SharedString::from(text.to_string()),
            px(size),
            &[run],
            None,
        )
    }

    fn line(&mut self, line: &gpui::ShapedLine, x: f32, y: f32, height: f32) {
        let at = self.origin + point(px(x), px(y));
        if let Err(error) = line.paint(at, px(height), TextAlign::Left, None, self.window, self.cx)
        {
            eprintln!("글자를 그리지 못했습니다: {error}");
        }
    }

    fn clipped(&mut self, area: Bounds<Pixels>, paint: impl FnOnce(&mut Painter)) {
        let origin = self.origin;
        let cx = &mut *self.cx;
        self.window
            .with_content_mask(Some(ContentMask { bounds: area }), |window| {
                paint(&mut Painter { origin, window, cx })
            });
    }
}

fn plain_run(len: usize, color: u32) -> TextRun {
    TextRun {
        len,
        font: font(FONT),
        color: rgb(color).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// 화면의 칸: (위치, 상자, 보이는 열에서의 순서).
type Cell = ((i32, i32), (f32, f32, f32, f32), usize);

/// 병합한 칸은 하나의 상자로 그린다: (병합 범위, 내용이 있는 칸).
struct Block {
    range: Range,
    anchor: (i32, i32),
}

fn blocks(scene: &Scene) -> (Vec<Block>, HashSet<(i32, i32)>) {
    let mut blocks = Vec::new();
    let mut covered = HashSet::new();
    let Ok(worksheet) = scene.book.model().workbook.worksheet(scene.sheet) else {
        return (blocks, covered);
    };
    for merged in &worksheet.merged_cells {
        let range = Range::new(
            (merged.row, merged.column),
            (
                merged.row + merged.height - 1,
                merged.column + merged.width - 1,
            ),
        );
        let mut visible = false;
        for row in &scene.layout.rows {
            for column in &scene.layout.columns {
                if range.contains(row.0, column.0) {
                    covered.insert((row.0, column.0));
                    visible = true;
                }
            }
        }
        if visible {
            blocks.push(Block {
                range,
                anchor: (merged.row, merged.column),
            });
        }
    }
    (blocks, covered)
}

fn border_width(item: &BorderItem) -> f32 {
    match item.style {
        BorderStyle::Medium
        | BorderStyle::MediumDashed
        | BorderStyle::MediumDashDot
        | BorderStyle::MediumDashDotDot => 2.,
        BorderStyle::Thick | BorderStyle::Double => 3.,
        _ => 1.,
    }
}

/// 칸 하나(또는 병합 상자)의 바탕과 테두리.
fn paint_box(
    painter: &mut Painter,
    scene: &Scene,
    (row, column): (i32, i32),
    rect: (f32, f32, f32, f32),
    grid: bool,
) {
    let style = scene.book.style(scene.sheet, row, column);
    let (x, y, w, h) = rect;
    match scene.book.color(&style.fill.color) {
        Some(color) => painter.quad(x, y, w, h, color),
        None => {
            painter.quad(x, y, w, h, ui::SURFACE);
            if grid {
                painter.quad(x + w - 1., y, 1., h, ui::LINE);
                painter.quad(x, y + h - 1., w, 1., ui::LINE);
            }
        }
    }
}

fn paint_borders(
    painter: &mut Painter,
    scene: &Scene,
    (row, column): (i32, i32),
    (x, y, w, h): (f32, f32, f32, f32),
) {
    let border = scene.book.style(scene.sheet, row, column).border;
    let mut side = |item: &Option<BorderItem>, vertical: bool, far: bool| {
        let Some(item) = item else { return };
        let color = scene.book.color(&item.color).unwrap_or(0);
        let t = border_width(item);
        if vertical {
            let left = if far { x + w - t } else { x - 1. };
            painter.quad(left, y - 1., t, h + 1., color);
        } else {
            let top = if far { y + h - t } else { y - 1. };
            painter.quad(x - 1., top, w + 1., t, color);
        }
    };
    side(&border.left, true, false);
    side(&border.right, true, true);
    side(&border.top, false, false);
    side(&border.bottom, false, true);
}

/// 칸의 글. `room`은 글이 넘쳐도 되는 왼쪽과 오른쪽의 빈 너비다.
fn paint_text(
    painter: &mut Painter,
    scene: &Scene,
    (row, column): (i32, i32),
    (x, y, w, h): (f32, f32, f32, f32),
    room: (f32, f32),
) {
    let text = scene.book.text(scene.sheet, row, column);
    if text.is_empty() {
        return;
    }
    let text = text.replace(['\r', '\n', '\t'], " ");
    let style = scene.book.style(scene.sheet, row, column);
    let kind = scene.book.kind(scene.sheet, row, column);
    let color = match &style.font.color {
        Color::None => ui::TEXT,
        color => scene.book.color(color).unwrap_or(ui::TEXT),
    };
    let mut run = plain_run(text.len(), color);
    if style.font.b {
        run.font.weight = FontWeight::BOLD;
    }
    if style.font.i {
        run.font.style = FontStyle::Italic;
    }
    run.underline = style.font.u.then(|| UnderlineStyle {
        color: Some(rgb(color).into()),
        thickness: px(1.),
        wavy: false,
    });
    run.strikethrough = style.font.strike.then(|| StrikethroughStyle {
        color: Some(rgb(color).into()),
        thickness: px(1.),
    });
    let font_size = (style.font.sz as f32 * 1.1).clamp(6., 96.);
    let mut line = painter.shape(&text, font_size, run);
    let alignment = style.alignment.unwrap_or_default();
    let horizontal = match alignment.horizontal {
        HorizontalAlignment::General => match kind {
            Some(CellType::Number) => HorizontalAlignment::Right,
            Some(CellType::LogicalValue | CellType::ErrorValue) => HorizontalAlignment::Center,
            _ => HorizontalAlignment::Left,
        },
        other => other,
    };
    let mut width = f32::from(line.width);
    // 칸에 다 들어가지 않는 숫자는 잘라 보여 주지 않는다.
    if kind == Some(CellType::Number) && width > w - PADDING {
        let hash = painter.shape("#", font_size, plain_run(1, color));
        let count = ((w - 2. * PADDING) / f32::from(hash.width).max(1.)).max(1.) as usize;
        line = painter.shape(&"#".repeat(count), font_size, plain_run(count, color));
        width = f32::from(line.width);
    }
    let left = match horizontal {
        HorizontalAlignment::Right => x + w - PADDING - width,
        HorizontalAlignment::Center | HorizontalAlignment::CenterContinuous => x + (w - width) / 2.,
        _ => x + PADDING,
    };
    let line_height = (font_size * 1.4).ceil();
    let top = match alignment.vertical {
        VerticalAlignment::Top => y,
        VerticalAlignment::Center => y + (h - line_height) / 2.,
        _ => y + (h - line_height).min((h - line_height) / 2. + 1.),
    };
    // 글자만 옆의 빈 칸으로 넘친다.
    let (before, after) = if kind == Some(CellType::Text) {
        match horizontal {
            HorizontalAlignment::Left => (0., room.1),
            HorizontalAlignment::Right => (room.0, 0.),
            _ => (0., 0.),
        }
    } else {
        (0., 0.)
    };
    let needed = (width + 2. * PADDING - w).max(0.);
    let (before, after) = (before.min(needed), after.min(needed));
    // 넘친 곳의 눈금선은 지운다.
    if before > 0. {
        painter.quad(x - before, y, before, h - 1., ui::SURFACE);
    }
    if after > 0. {
        painter.quad(x + w - 1., y, after, h - 1., ui::SURFACE);
    }
    let area = painter.bounds(x - before, y, w + before + after - 1., h - 1.);
    painter.clipped(area, |painter| painter.line(&line, left, top, line_height));
}

/// 옆으로 비어 있는 칸들의 너비.
fn empty_room<'a>(
    scene: &Scene,
    row: i32,
    columns: impl Iterator<Item = &'a Band>,
    covered: &HashSet<(i32, i32)>,
) -> f32 {
    columns
        .take_while(|c| {
            !covered.contains(&(row, c.0)) && scene.book.text(scene.sheet, row, c.0).is_empty()
        })
        .map(|c| c.2)
        .sum()
}

fn paint_headers(painter: &mut Painter, scene: &Scene) {
    let layout = scene.layout;
    painter.quad(0., 0., layout.width, HEADER_HEIGHT, ui::CANVAS);
    painter.quad(0., 0., layout.header_width, layout.height, ui::CANVAS);
    let label = |painter: &mut Painter, text: String, rect: (f32, f32, f32, f32), on: bool| {
        let (x, y, w, h) = rect;
        if on {
            painter.quad(x, y, w, h, ui::ACTIVE);
        }
        painter.quad(x + w - 1., y, 1., h, ui::LINE);
        painter.quad(x, y + h - 1., w, 1., ui::LINE);
        if text.is_empty() {
            return;
        }
        let color = if on { ui::BRAND } else { ui::MUTED };
        let line = painter.shape(&text, 11., plain_run(text.len(), color));
        let area = painter.bounds(x, y, w, h);
        painter.clipped(area, |painter| {
            painter.line(
                &line,
                x + (w - f32::from(line.width)) / 2.,
                y + (h - 16.) / 2.,
                16.,
            );
        });
    };
    for &(column, x, width) in &layout.columns {
        let on = column >= scene.selection.left && column <= scene.selection.right;
        label(
            painter,
            column_name(column),
            (x, 0., width, HEADER_HEIGHT),
            on,
        );
    }
    for &(row, y, height) in &layout.rows {
        let on = row >= scene.selection.top && row <= scene.selection.bottom;
        label(
            painter,
            row.to_string(),
            (0., y, layout.header_width, height),
            on,
        );
    }
    label(
        painter,
        String::new(),
        (0., 0., layout.header_width, HEADER_HEIGHT),
        false,
    );
}

/// 입력 중인 칸의 상자. 커서의 (x, y, 높이)를 돌려준다.
fn paint_editor(painter: &mut Painter, scene: &Scene, edit: &Edit) -> Option<(f32, f32, f32)> {
    let range = scene
        .book
        .merged(scene.sheet, scene.active.0, scene.active.1)
        .unwrap_or(Range::new(scene.active, scene.active));
    let layout = scene.layout;
    // 입력 중인 칸이 화면 밖이면 왼쪽 위에 보여 준다.
    let (x, y, w, h) =
        layout
            .rect(range)
            .unwrap_or((layout.header_width, HEADER_HEIGHT, 120., 25.));
    let display = edit.text.replace(['\r', '\n', '\t'], "↵");
    // 바뀐 글자는 바이트 길이가 달라지므로 원래 위치를 다시 계산한다.
    let shown = |offset: usize| {
        edit.text[..offset]
            .chars()
            .map(|c| {
                if matches!(c, '\r' | '\n' | '\t') {
                    '↵'.len_utf8()
                } else {
                    c.len_utf8()
                }
            })
            .sum::<usize>()
    };
    let marked = edit
        .marked
        .as_ref()
        .map_or(0..0, |m| shown(m.start)..shown(m.end));
    let runs: Vec<TextRun> = [
        (marked.start, false),
        (marked.len(), true),
        (display.len() - marked.end, false),
    ]
    .into_iter()
    .filter(|(len, _)| *len > 0)
    .map(|(len, underlined)| {
        let mut run = plain_run(len, ui::TEXT);
        run.underline = underlined.then(|| UnderlineStyle {
            color: Some(rgb(ui::TEXT).into()),
            thickness: px(1.),
            wavy: false,
        });
        run
    })
    .collect();
    let line =
        painter
            .window
            .text_system()
            .shape_line(SharedString::from(display), px(14.), &runs, None);
    let width = (f32::from(line.width) + 2. * PADDING + 4.)
        .max(w)
        .min((layout.width - x).max(w));
    let caret = f32::from(line.x_for_index(shown(edit.caret)));
    // 상자보다 긴 글은 커서가 보이게 민다.
    let shift = (caret + 2. * PADDING + 2. - width).max(0.);
    painter.quad(x, y, width, h, ui::SURFACE);
    painter.outline((x - 1., y - 1., width + 1., h + 1.), 2., ui::BRAND);
    let top = y + (h - 20.) / 2.;
    let area = painter.bounds(x + 1., y + 1., width - 3., h - 3.);
    let left = x + PADDING - shift;
    painter.clipped(area, |painter| {
        painter.line(&line, left, top, 20.);
        painter.quad(left + caret, top + 2., 1.5, 16., ui::ACCENT);
    });
    Some((left + caret, top, 20.))
}

/// 표를 그린다. 입력 중이면 커서 위치를 돌려준다.
pub fn paint(
    scene: &Scene,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<(f32, f32, f32)> {
    let mut painter = Painter {
        origin: bounds.origin,
        window,
        cx,
    };
    let layout = scene.layout;
    painter.quad(0., 0., layout.width, layout.height, ui::SURFACE);
    let grid = scene
        .book
        .model()
        .workbook
        .worksheet(scene.sheet)
        .is_ok_and(|w| w.show_grid_lines);
    let (blocks, covered) = blocks(scene);
    let cells: Vec<Cell> = layout
        .rows
        .iter()
        .flat_map(|&(row, y, h)| {
            layout
                .columns
                .iter()
                .enumerate()
                .map(move |(index, &(column, x, w))| ((row, column), (x, y, w, h), index))
        })
        .filter(|(at, _, _)| !covered.contains(at))
        .collect();
    let merged: Vec<_> = blocks
        .iter()
        .filter_map(|b| Some((b.anchor, layout.rect(b.range)?)))
        .collect();
    for &(at, rect, _) in &cells {
        paint_box(&mut painter, scene, at, rect, grid);
    }
    for &(at, rect) in &merged {
        paint_box(&mut painter, scene, at, rect, grid);
    }
    for &(at, rect, index) in &cells {
        if scene.book.text(scene.sheet, at.0, at.1).is_empty() {
            continue;
        }
        let room = (
            empty_room(scene, at.0, layout.columns[..index].iter().rev(), &covered),
            empty_room(scene, at.0, layout.columns[index + 1..].iter(), &covered),
        );
        paint_text(&mut painter, scene, at, rect, room);
    }
    for &(at, rect) in &merged {
        paint_text(&mut painter, scene, at, rect, (0., 0.));
    }
    for &(at, rect, _) in &cells {
        paint_borders(&mut painter, scene, at, rect);
    }
    for &(at, rect) in &merged {
        paint_borders(&mut painter, scene, at, rect);
    }

    if let Some(rect) = layout.rect(scene.selection) {
        let (x, y, w, h) = rect;
        let active = scene
            .book
            .merged(scene.sheet, scene.active.0, scene.active.1)
            .unwrap_or(Range::new(scene.active, scene.active));
        if scene.selection != active {
            let area = painter.bounds(x, y, w, h);
            painter.window.paint_quad(fill(area, rgba(SELECTION)));
            if let Some(cell) = layout.rect(active) {
                painter.outline(cell, 1., ui::BRAND);
            }
        }
        painter.outline((x - 1., y - 1., w + 1., h + 1.), 2., ui::BRAND);
    }
    paint_headers(&mut painter, scene);
    let edit = scene.edit?;
    let origin = painter.origin;
    let window = painter.window;
    let cx = painter.cx;
    window.paint_layer(|window| paint_editor(&mut Painter { origin, window, cx }, scene, edit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveals_targets() {
        let size = |_| 10.;
        assert_eq!(reveal(1, 5, 0, 100., size), 1);
        assert_eq!(reveal(1, 30, 0, 100., size), 21);
        assert_eq!(reveal(21, 3, 0, 100., size), 3);
        assert_eq!(reveal(1, LAST_ROW, 0, 100., size), LAST_ROW - 9);
        assert_eq!(reveal(5, 2, 2, 100., size), 5);
        assert_eq!(reveal(3, 30, 2, 100., size), 23);
    }

    #[test]
    fn hit_testing_and_rects() {
        let book = Book::new().unwrap();
        let layout = Layout::new(&book, 0, 1, 1, 400., 200.);
        assert_eq!(layout.hit(1., 1.), Some(Hit::Corner));
        let x = layout.header_width + 95.;
        assert_eq!(layout.hit(x, 30.), Some(Hit::Cell(1, 2)));
        assert_eq!(layout.hit(x, 1.), Some(Hit::Column(2)));
        assert_eq!(layout.hit(1., 50.), Some(Hit::Row(2)));
        let (rx, ry, w, h) = layout.rect(Range::new((2, 2), (3, 3))).unwrap();
        assert_eq!((ry, w, h), (47., 180., 50.));
        assert_eq!(rx, layout.header_width + 90.);
    }
}
