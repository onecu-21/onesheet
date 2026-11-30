//! 시트를 용지 크기에 맞춰 쪽별 그리기 명령으로 바꾼다. 좌표는 96 DPI 픽셀.
//!
//! 인쇄 창은 다른 스레드에서 쪽을 요청하므로, 필요한 내용을 먼저 복사해 둔다.

use std::collections::{HashMap, HashSet};

use ironcalc_base::types::{
    BorderItem, BorderStyle, CellType, Color, HorizontalAlignment, VerticalAlignment,
};

use crate::{
    book::{Book, LAST_COLUMN, LAST_ROW, Range},
    grid,
};

/// 용지 가장자리의 여백 (0.5인치).
pub const MARGIN: f32 = 48.;
/// 넓은 표는 이 배율까지만 줄여 너비를 맞춘다. 더 넓으면 쪽을 나눈다.
const SMALLEST_SCALE: f32 = 0.6;
const PAGE_LIMIT: usize = 2000;
const CELL_LIMIT: usize = 200_000;
const PADDING: f32 = 4.;
const TEXT: u32 = 0x000000;

/// [x, y, 너비, 높이]
pub type Area = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Start,
    Center,
    End,
}

pub struct Text {
    pub text: String,
    /// 글을 맞추는 상자.
    pub area: Area,
    /// 글자가 보여도 되는 영역.
    pub clip: Area,
    pub horizontal: Align,
    pub vertical: Align,
    /// 상자보다 넓으면 `#`으로 바꾼다.
    pub number: bool,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: u32,
}

pub enum Op {
    Fill { area: Area, color: u32 },
    Text(Text),
}

pub struct Page {
    pub width: f32,
    pub height: f32,
    pub ops: Vec<Op>,
}

struct Cell {
    text: String,
    kind: Option<CellType>,
    fill: Option<u32>,
    /// 왼쪽, 오른쪽, 위, 아래의 (두께, 색).
    borders: [Option<(f32, u32)>; 4],
    horizontal: Align,
    vertical: Align,
    size: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    color: u32,
}

/// 인쇄할 시트의 복사본.
pub struct Sheet {
    /// 1행(열)부터 인쇄할 마지막까지의 크기. 숨긴 것은 0.
    rows: Vec<f32>,
    columns: Vec<f32>,
    cells: HashMap<(i32, i32), Cell>,
    merged: Vec<Range>,
}

fn border(book: &Book, item: &Option<BorderItem>) -> Option<(f32, u32)> {
    let item = item.as_ref()?;
    let width = match item.style {
        BorderStyle::Medium
        | BorderStyle::MediumDashed
        | BorderStyle::MediumDashDot
        | BorderStyle::MediumDashDotDot => 2.,
        BorderStyle::Thick | BorderStyle::Double => 3.,
        _ => 1.,
    };
    Some((width, book.color(&item.color).unwrap_or(TEXT)))
}

fn cell(book: &Book, sheet: u32, row: i32, column: i32) -> Cell {
    let style = book.style(sheet, row, column);
    let kind = book.kind(sheet, row, column);
    let alignment = style.alignment.clone().unwrap_or_default();
    let horizontal = match alignment.horizontal {
        HorizontalAlignment::General => match kind {
            Some(CellType::Number) => Align::End,
            Some(CellType::LogicalValue | CellType::ErrorValue) => Align::Center,
            _ => Align::Start,
        },
        HorizontalAlignment::Right => Align::End,
        HorizontalAlignment::Center | HorizontalAlignment::CenterContinuous => Align::Center,
        _ => Align::Start,
    };
    let vertical = match alignment.vertical {
        VerticalAlignment::Top => Align::Start,
        VerticalAlignment::Center => Align::Center,
        _ => Align::End,
    };
    let color = match &style.font.color {
        Color::None => TEXT,
        color => book.color(color).unwrap_or(TEXT),
    };
    Cell {
        text: book
            .text(sheet, row, column)
            .replace(['\r', '\n', '\t'], " "),
        kind,
        fill: book.color(&style.fill.color),
        borders: [
            border(book, &style.border.left),
            border(book, &style.border.right),
            border(book, &style.border.top),
            border(book, &style.border.bottom),
        ],
        horizontal,
        vertical,
        size: (style.font.sz as f32 * 1.1).clamp(6., 96.),
        bold: style.font.b,
        italic: style.font.i,
        underline: style.font.u,
        strike: style.font.strike,
        color,
    }
}

impl Cell {
    fn is_visible(&self) -> bool {
        !self.text.is_empty() || self.fill.is_some() || self.borders.iter().any(Option::is_some)
    }
}

/// 글꼴을 재지 않고 어림한 글의 너비. 한글처럼 넓은 글자는 글꼴 크기만큼 차지한다.
fn estimated_width(cell: &Cell) -> f32 {
    cell.text
        .chars()
        .map(|c| if c.is_ascii() { 0.6 } else { 1. })
        .sum::<f32>()
        * cell.size
}

impl Sheet {
    pub fn new(book: &Book, index: u32) -> Result<Self, String> {
        let worksheet = book.model().workbook.worksheet(index)?;
        let positions: Vec<(i32, i32)> = worksheet
            .sheet_data
            .cells()
            .map(|(row, column, _)| (row, column))
            .collect();
        if positions.len() > CELL_LIMIT {
            return Err("인쇄하기에는 시트가 너무 큽니다".into());
        }
        let mut cells = HashMap::new();
        let mut last = (0, 0);
        for (row, column) in positions {
            let cell = cell(book, index, row, column);
            if cell.is_visible() {
                last = (last.0.max(row), last.1.max(column));
                cells.insert((row, column), cell);
            }
        }
        if cells.is_empty() {
            return Err("인쇄할 내용이 없습니다".into());
        }
        let merged: Vec<Range> = worksheet
            .merged_cells
            .iter()
            .map(|m| {
                Range::new(
                    (m.row, m.column),
                    (m.row + m.height - 1, m.column + m.width - 1),
                )
            })
            .filter(|m| cells.contains_key(&(m.top, m.left)))
            .collect();
        for range in &merged {
            last = (last.0.max(range.bottom), last.1.max(range.right));
        }
        // 오른쪽으로 넘치는 글이 잘리지 않게 인쇄할 열을 넓힌다.
        let mut widest = last.1;
        for (&(row, column), cell) in &cells {
            if cell.kind != Some(CellType::Text) || cell.horizontal != Align::Start {
                continue;
            }
            let mut room = estimated_width(cell) + 2. * PADDING;
            let mut at = column;
            while at < LAST_COLUMN {
                room -= grid::column_size(book, index, at);
                if room <= 0. || cells.contains_key(&(row, at + 1)) {
                    break;
                }
                at += 1;
            }
            widest = widest.max(at);
        }
        last.1 = widest;
        // 행마다 목록을 훑지 않도록 높이를 한 번에 모은다.
        let default_height = grid::row_size(book, index, LAST_ROW);
        let mut rows = vec![default_height; last.0 as usize];
        for row in &worksheet.rows {
            if let Some(height) = usize::try_from(row.r - 1)
                .ok()
                .and_then(|i| rows.get_mut(i))
            {
                *height = grid::row_size(book, index, row.r);
            }
        }
        let columns = (1..=last.1)
            .map(|column| grid::column_size(book, index, column))
            .collect();
        Ok(Self {
            rows,
            columns,
            cells,
            merged,
        })
    }

    /// 세로 용지에 너무 넓으면 가로 방향을 권한다. `width`는 세로 용지의 너비.
    pub fn is_wide(&self, width: f32) -> bool {
        self.columns.iter().sum::<f32>() * 0.8 > width - 2. * MARGIN
    }

    /// 용지 크기에 맞춰 나눈 쪽들. 순서는 아래로, 그다음 옆으로.
    pub fn pages(&self, paper: (f32, f32)) -> Result<Vec<Page>, String> {
        let area = (
            (paper.0 - 2. * MARGIN).max(50.),
            (paper.1 - 2. * MARGIN).max(50.),
        );
        let total: f32 = self.columns.iter().sum();
        let fit = area.0 / total.max(1.);
        let scale = if (SMALLEST_SCALE..1.).contains(&fit) {
            fit
        } else {
            1.
        };
        // 표의 좌표로 나타낸 한 쪽의 크기.
        let (width, height) = (area.0 / scale + 0.5, area.1 / scale + 0.5);
        let columns = split(&self.columns, width);
        let rows = split(&self.rows, height);
        if columns.len().saturating_mul(rows.len()) > PAGE_LIMIT * 20 {
            return Err("쪽이 너무 많습니다".into());
        }
        // 내용이 있는 쪽만 만든다.
        let page_of =
            |ranges: &[(i32, i32)], index: i32| ranges.partition_point(|&(_, last)| last < index);
        let mut used: HashSet<(usize, usize)> = self
            .cells
            .keys()
            .map(|&(row, column)| (page_of(&columns, column), page_of(&rows, row)))
            .collect();
        for range in &self.merged {
            for x in page_of(&columns, range.left)..=page_of(&columns, range.right) {
                for y in page_of(&rows, range.top)..=page_of(&rows, range.bottom) {
                    used.insert((x, y));
                }
            }
        }
        let mut used: Vec<_> = used.into_iter().collect();
        used.sort_unstable();
        if used.len() > PAGE_LIMIT {
            return Err(format!("쪽이 너무 많습니다 ({}쪽)", used.len()));
        }
        Ok(used
            .into_iter()
            .filter_map(|(x, y)| Some((*columns.get(x)?, *rows.get(y)?)))
            .map(|(columns, rows)| Page {
                width: paper.0,
                height: paper.1,
                ops: self.draw(columns, rows, scale),
            })
            .collect())
    }

    fn draw(&self, columns: (i32, i32), rows: (i32, i32), scale: f32) -> Vec<Op> {
        // 보이는 행과 열의 (번호, 시작, 크기). 위치는 용지 좌표다.
        let place = |sizes: &[f32], (first, last): (i32, i32)| {
            let mut at = MARGIN;
            let mut bands = Vec::new();
            for index in first..=last {
                let size = sizes[index as usize - 1] * scale;
                if size > 0. {
                    bands.push((index, at, size));
                    at += size;
                }
            }
            bands
        };
        let columns = place(&self.columns, columns);
        let rows = place(&self.rows, rows);
        let right = columns.last().map_or(MARGIN, |c| c.1 + c.2);
        let bottom = rows.last().map_or(MARGIN, |r| r.1 + r.2);

        let mut covered = HashSet::new();
        // (내용 칸, 상자, 보이는 영역, 옆으로 넘칠 수 있는 너비)
        let mut boxes = Vec::new();
        for range in &self.merged {
            let inside = |bands: &[(i32, f32, f32)], low: i32, high: i32| {
                let found: Vec<_> = bands
                    .iter()
                    .filter(|b| b.0 >= low && b.0 <= high)
                    .copied()
                    .collect();
                let (first, last) = (found.first()?, found.last()?);
                Some((first.1, last.1 + last.2 - first.1))
            };
            for row in &rows {
                for column in &columns {
                    if range.contains(row.0, column.0) {
                        covered.insert((row.0, column.0));
                    }
                }
            }
            if let (Some((x, w)), Some((y, h))) = (
                inside(&columns, range.left, range.right),
                inside(&rows, range.top, range.bottom),
            ) {
                boxes.push(((range.top, range.left), [x, y, w, h], (0., 0.)));
            }
        }
        for &(row, y, h) in &rows {
            let empty = |column: i32| {
                !covered.contains(&(row, column))
                    && self
                        .cells
                        .get(&(row, column))
                        .is_none_or(|c| c.text.is_empty())
            };
            for (index, &(column, x, w)) in columns.iter().enumerate() {
                if covered.contains(&(row, column)) || !self.cells.contains_key(&(row, column)) {
                    continue;
                }
                let room = |side: &mut dyn Iterator<Item = &(i32, f32, f32)>| {
                    side.take_while(|c| empty(c.0)).map(|c| c.2).sum::<f32>()
                };
                let before = room(&mut columns[..index].iter().rev());
                let after = room(&mut columns[index + 1..].iter());
                boxes.push(((row, column), [x, y, w, h], (before, after)));
            }
        }

        let mut ops = Vec::new();
        for &(at, area, _) in &boxes {
            if let Some(color) = self.cells.get(&at).and_then(|c| c.fill) {
                ops.push(Op::Fill { area, color });
            }
        }
        for &(at, [x, y, w, h], (before, after)) in &boxes {
            let Some(cell) = self.cells.get(&at).filter(|c| !c.text.is_empty()) else {
                continue;
            };
            let (before, after) = match (&cell.kind, cell.horizontal) {
                (Some(CellType::Text), Align::Start) => (0., after),
                (Some(CellType::Text), Align::End) => (before, 0.),
                _ => (0., 0.),
            };
            let left = (x - before).max(MARGIN);
            let clip = [
                left,
                y,
                (x + w + after).min(right) - left,
                h.min(bottom - y),
            ];
            let padding = PADDING * scale;
            ops.push(Op::Text(Text {
                text: cell.text.clone(),
                area: [x + padding, y, (w - 2. * padding).max(0.), h],
                clip,
                horizontal: cell.horizontal,
                vertical: cell.vertical,
                number: cell.kind == Some(CellType::Number),
                size: cell.size * scale,
                bold: cell.bold,
                italic: cell.italic,
                underline: cell.underline,
                strike: cell.strike,
                color: cell.color,
            }));
        }
        for &(at, [x, y, w, h], _) in &boxes {
            let Some(cell) = self.cells.get(&at) else {
                continue;
            };
            for (side, border) in cell.borders.iter().enumerate() {
                let Some((thickness, color)) = *border else {
                    continue;
                };
                let t = (thickness * scale).max(0.5);
                let area = match side {
                    0 => [x - t / 2., y, t, h],
                    1 => [x + w - t / 2., y, t, h],
                    2 => [x, y - t / 2., w, t],
                    _ => [x, y + h - t / 2., w, t],
                };
                ops.push(Op::Fill { area, color });
            }
        }
        ops
    }
}

/// 크기들을 `limit`를 넘지 않는 (처음, 끝) 묶음으로 나눈다. 번호는 1부터.
fn split(sizes: &[f32], limit: f32) -> Vec<(i32, i32)> {
    let mut result = Vec::new();
    let (mut first, mut used) = (1, 0.);
    for (index, &size) in (1..).zip(sizes) {
        if used + size > limit && index > first {
            result.push((first, index - 1));
            first = index;
            used = 0.;
        }
        used += size;
    }
    if !sizes.is_empty() {
        result.push((first, sizes.len() as i32));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: (f32, f32) = (794., 1123.);

    #[test]
    fn splits_sizes() {
        assert_eq!(split(&[10.; 5], 25.), vec![(1, 2), (3, 4), (5, 5)]);
        assert_eq!(split(&[100., 10.], 25.), vec![(1, 1), (2, 2)]);
        assert_eq!(split(&[], 25.), vec![]);
    }

    #[test]
    fn paginates_and_skips_blank_pages() {
        let mut book = Book::new().unwrap();
        book.set(0, 1, 1, "처음").unwrap();
        // 한 쪽에는 40행이 들어간다. 그 사이의 빈 쪽은 만들지 않는다.
        book.set(0, 200, 1, "끝").unwrap();
        let sheet = Sheet::new(&book, 0).unwrap();
        assert!(!sheet.is_wide(A4.0));
        let pages = sheet.pages(A4).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].ops.len(), 1);
    }

    #[test]
    fn includes_columns_covered_by_long_text() {
        let mut book = Book::new().unwrap();
        book.set(0, 1, 1, &"긴 설명 ".repeat(8)).unwrap();
        book.set(0, 2, 1, "짧음").unwrap();
        assert!(Sheet::new(&book, 0).unwrap().columns.len() > 3);
        // 옆 칸에 내용이 있으면 넘치지 않는다.
        book.set(0, 1, 2, "x").unwrap();
        assert_eq!(Sheet::new(&book, 0).unwrap().columns.len(), 2);
    }

    #[test]
    fn prints_fill_colors() {
        let mut book = Book::new().unwrap();
        book.fill(0, Range::new((1, 1), (2, 2)), Some(0xffc000))
            .unwrap();
        let pages = Sheet::new(&book, 0).unwrap().pages(A4).unwrap();
        let filled = pages[0]
            .ops
            .iter()
            .filter(|op| {
                matches!(
                    op,
                    Op::Fill {
                        color: 0xffc000,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(filled, 4);
    }

    #[test]
    fn shrinks_slightly_wide_tables_and_splits_very_wide_ones() {
        let mut book = Book::new().unwrap();
        // 90픽셀 열 9개는 줄여서 한 쪽에 넣는다.
        book.set(0, 1, 9, "x").unwrap();
        book.set(0, 1, 1, "x").unwrap();
        let sheet = Sheet::new(&book, 0).unwrap();
        assert!(!sheet.is_wide(A4.0));
        assert_eq!(sheet.pages(A4).unwrap().len(), 1);
        book.set(0, 1, 30, "x").unwrap();
        assert!(Sheet::new(&book, 0).unwrap().is_wide(A4.0));
        assert_eq!(Sheet::new(&book, 0).unwrap().pages(A4).unwrap().len(), 3);
        assert!(Sheet::new(&Book::new().unwrap(), 0).is_err());
    }
}
