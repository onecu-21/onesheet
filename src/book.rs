//! 화면과 무관한 통합 문서: 계산 엔진, 파일 형식, 저장 상태.

use std::path::{Path, PathBuf};

use ironcalc_base::{
    ClipboardData, Model, UserModel,
    expressions::types::Area,
    types::{CellType, Color, Style},
};

use crate::{csv_file::CsvFile, files, xlsx::Package};

pub const LAST_ROW: i32 = 1_048_576;
pub const LAST_COLUMN: i32 = 16_384;
/// 한 번에 지우거나 붙여넣을 수 있는 칸 수.
const RANGE_LIMIT: i64 = 200_000;
/// 한 번에 색칠할 수 있는 칸 수.
const FILL_LIMIT: i64 = 20_000;
const LOCALE: &str = "en";
const TIMEZONE: &str = "Asia/Seoul";
const LANGUAGE: &str = "en";

/// 칸 범위. 양 끝을 포함한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
}

impl Range {
    pub fn new(a: (i32, i32), b: (i32, i32)) -> Self {
        Self {
            top: a.0.min(b.0),
            left: a.1.min(b.1),
            bottom: a.0.max(b.0),
            right: a.1.max(b.1),
        }
    }

    pub fn contains(&self, row: i32, column: i32) -> bool {
        row >= self.top && row <= self.bottom && column >= self.left && column <= self.right
    }

    pub fn cells(&self) -> i64 {
        i64::from(self.bottom - self.top + 1) * i64::from(self.right - self.left + 1)
    }
}

/// 파일 형식과 저장에 필요한 원본.
enum Format {
    /// 아직 파일이 없는 새 문서.
    New,
    Xlsx(Package),
    Csv(CsvFile),
}

/// 복사해 둔 칸들. 붙여넣을 때 수식의 참조가 옮긴 만큼 바뀐다.
struct Copied {
    /// 클립보드에 함께 넣은 글. 다른 프로그램에서 복사했는지 구별한다.
    text: String,
    sheet: u32,
    range: (i32, i32, i32, i32),
    data: ClipboardData,
    /// 잘라낸 것이면 붙여넣을 때 원래 칸을 비운다.
    cut: bool,
}

pub struct Book {
    model: UserModel<'static>,
    format: Format,
    pub path: Option<PathBuf>,
    /// 덮어쓰기 전에 백업해야 하는 파일.
    needs_backup: Option<PathBuf>,
    copied: Option<Copied>,
    /// 편집 단계 번호들. 저장한 상태와 비교한다.
    done: Vec<u64>,
    undone: Vec<u64>,
    next_step: u64,
    saved_step: u64,
    /// 색을 바꾼 적이 있는지. csv에는 저장되지 않는다.
    colored: bool,
    /// 화면을 다시 계산해야 할 때마다 늘어난다.
    pub revision: u64,
}

/// A열부터의 열 이름.
pub fn column_name(mut column: i32) -> String {
    let mut name = Vec::new();
    while column > 0 {
        column -= 1;
        name.push(b'A' + (column % 26) as u8);
        column /= 26;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

/// 클립보드에 넣는 탭 구분 글의 칸.
fn quoted(field: &str) -> String {
    if field.contains(['\t', '\r', '\n', '"']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// 탭 구분 글의 (행 수, 가장 긴 행의 칸 수).
fn table_size(text: &str) -> (usize, usize) {
    csv::ReaderBuilder::new()
        .delimiter(b'\t')
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes())
        .records()
        .map_while(Result::ok)
        .fold((0, 1), |(rows, width), record| {
            (rows + 1, width.max(record.len()))
        })
}

fn new_model() -> Result<UserModel<'static>, String> {
    UserModel::new_empty("Book", LOCALE, TIMEZONE, LANGUAGE)
}

impl Book {
    pub fn new() -> Result<Self, String> {
        Ok(Self::with(new_model()?, Format::New, None))
    }

    fn with(model: UserModel<'static>, format: Format, path: Option<PathBuf>) -> Self {
        Self {
            model,
            format,
            needs_backup: path.clone(),
            path,
            copied: None,
            done: Vec::new(),
            undone: Vec::new(),
            next_step: 1,
            saved_step: 0,
            colored: false,
            revision: 0,
        }
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes = files::read(path)?;
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        match extension.as_deref() {
            Some("csv") => {
                let csv = CsvFile::parse(&bytes)?;
                let mut model = Model::new_empty("Book", LOCALE, TIMEZONE, LANGUAGE)?;
                csv.fill(&mut model)?;
                model.evaluate();
                let csv = csv.with_snapshot(&model)?;
                Ok(Self::with(
                    UserModel::from_model(model),
                    Format::Csv(csv),
                    Some(path.to_path_buf()),
                ))
            }
            Some("xlsx") => Self::from_xlsx(bytes, Some(path.to_path_buf())),
            _ => Err("xlsx와 csv 파일만 열 수 있습니다".into()),
        }
    }

    fn from_xlsx(bytes: Vec<u8>, path: Option<PathBuf>) -> Result<Self, String> {
        let workbook = ironcalc::import::load_from_xlsx_bytes(&bytes, "Book", LOCALE, TIMEZONE)
            .map_err(|e| format!("xlsx를 읽지 못했습니다: {e}"))?;
        let mut model = Model::from_workbook(workbook, LANGUAGE)?;
        // 저장할 때 바뀐 값만 고치려면 이 엔진으로 계산한 처음 상태가 필요하다.
        model.evaluate();
        let package = Package::new(bytes, &model)?;
        Ok(Self::with(
            UserModel::from_model(model),
            Format::Xlsx(package),
            path,
        ))
    }

    pub fn is_modified(&self) -> bool {
        self.done.last().copied().unwrap_or(0) != self.saved_step
    }

    pub fn model(&self) -> &Model<'_> {
        self.model.get_model()
    }

    /// 보이는 시트의 (번호, 이름).
    pub fn sheets(&self) -> Vec<(u32, String)> {
        self.model
            .get_worksheets_properties()
            .into_iter()
            .zip(0..)
            .filter(|(sheet, _)| sheet.state == "visible")
            .map(|(sheet, index)| (index, sheet.name))
            .collect()
    }

    /// 화면에 보여 줄 값.
    pub fn text(&self, sheet: u32, row: i32, column: i32) -> String {
        self.model
            .get_formatted_cell_value(sheet, row, column)
            .unwrap_or_default()
    }

    /// 칸에 입력된 내용 (수식은 `=`로 시작한다).
    pub fn content(&self, sheet: u32, row: i32, column: i32) -> String {
        self.model
            .get_cell_content(sheet, row, column)
            .unwrap_or_default()
    }

    pub fn style(&self, sheet: u32, row: i32, column: i32) -> Style {
        self.model
            .get_cell_style(sheet, row, column)
            .unwrap_or_default()
    }

    pub fn kind(&self, sheet: u32, row: i32, column: i32) -> Option<CellType> {
        self.model.get_cell_type(sheet, row, column).ok()
    }

    /// 색을 `0xRRGGBB`로. 지정하지 않았으면 `None`.
    pub fn color(&self, color: &Color) -> Option<u32> {
        if matches!(color, Color::None) {
            return None;
        }
        let resolved = self.model.resolve_color(color);
        u32::from_str_radix(resolved.strip_prefix('#')?, 16).ok()
    }

    /// 데이터가 있는 마지막 (행, 열).
    pub fn extent(&self, sheet: u32) -> (i32, i32) {
        self.model()
            .workbook
            .worksheet(sheet)
            .map(|w| {
                let dimension = w.dimension();
                (dimension.max_row, dimension.max_column)
            })
            .unwrap_or((1, 1))
    }

    /// 병합한 칸에 속하면 그 병합 범위.
    pub fn merged(&self, sheet: u32, row: i32, column: i32) -> Option<Range> {
        let worksheet = self.model().workbook.worksheet(sheet).ok()?;
        worksheet
            .merged_cells
            .iter()
            .map(|m| {
                Range::new(
                    (m.row, m.column),
                    (m.row + m.height - 1, m.column + m.width - 1),
                )
            })
            .find(|range| range.contains(row, column))
    }

    fn step(&mut self) {
        self.done.push(self.next_step);
        self.next_step += 1;
        self.undone.clear();
        self.revision += 1;
    }

    pub fn set(&mut self, sheet: u32, row: i32, column: i32, input: &str) -> Result<(), String> {
        if input == self.content(sheet, row, column) {
            return Ok(());
        }
        self.model.set_user_input(sheet, row, column, input)?;
        self.step();
        Ok(())
    }

    fn area(sheet: u32, range: Range) -> Area {
        Area {
            sheet,
            row: range.top,
            column: range.left,
            width: range.right - range.left + 1,
            height: range.bottom - range.top + 1,
        }
    }

    /// 데이터가 있는 곳까지만으로 범위를 줄인다. 행이나 열 전체를 골라도 처리할 수 있다.
    fn clip(&self, sheet: u32, range: Range) -> Result<Range, String> {
        let (rows, columns) = self.extent(sheet);
        let clipped = Range {
            bottom: range.bottom.min(rows.max(range.top)),
            right: range.right.min(columns.max(range.left)),
            ..range
        };
        if clipped.cells() > RANGE_LIMIT {
            return Err("한 번에 처리하기에는 범위가 너무 넓습니다".into());
        }
        Ok(clipped)
    }

    /// 내용을 지운다. 서식은 남는다.
    pub fn clear(&mut self, sheet: u32, range: Range) -> Result<(), String> {
        let range = self.clip(sheet, range)?;
        self.model.range_clear_contents(&Self::area(sheet, range))?;
        self.step();
        Ok(())
    }

    /// 채우기 색(`0xRRGGBB`)을 바꾼다. `None`이면 색을 지운다.
    pub fn fill(&mut self, sheet: u32, range: Range, color: Option<u32>) -> Result<(), String> {
        // 행이나 열 전체를 고르면 데이터가 있는 곳까지만 칠한다.
        let (rows, columns) = self.extent(sheet);
        let mut range = range;
        if range.bottom == LAST_ROW {
            range.bottom = rows.max(range.top);
        }
        if range.right == LAST_COLUMN {
            range.right = columns.max(range.left);
        }
        if range.cells() > FILL_LIMIT {
            return Err("한 번에 색칠하기에는 범위가 너무 넓습니다".into());
        }
        let value = color.map_or_else(String::new, |c| format!("#{c:06X}"));
        self.model
            .update_range_style(&Self::area(sheet, range), "fill.color", &value)?;
        self.colored = true;
        self.step();
        Ok(())
    }

    fn select(&mut self, sheet: u32, cursor: (i32, i32), range: Range) -> Result<(), String> {
        self.model.set_selected_sheet(sheet)?;
        self.model.set_selected_cell(cursor.0, cursor.1)?;
        self.model
            .set_selected_range(range.top, range.left, range.bottom, range.right)
    }

    /// 범위를 복사하고, 시스템 클립보드에 넣을 탭 구분 글을 돌려준다.
    pub fn copy(&mut self, sheet: u32, range: Range, cut: bool) -> Result<String, String> {
        let range = self.clip(sheet, range)?;
        self.select(sheet, (range.top, range.left), range)?;
        let clipboard = self.model.copy_to_clipboard()?;
        // 내용물은 직렬화해야 꺼낼 수 있다.
        let value = serde_json::to_value(&clipboard).map_err(|e| e.to_string())?;
        let field = |name: &str| value.get(name).cloned().unwrap_or_default();
        let source: (i32, i32, i32, i32) =
            serde_json::from_value(field("range")).map_err(|e| e.to_string())?;
        let data = serde_json::from_value(field("data")).map_err(|e| e.to_string())?;
        // 앞쪽의 빈 칸이 사라지지 않게 글은 직접 만든다.
        let text = (source.0..=source.2)
            .map(|row| {
                (source.1..=source.3)
                    .map(|column| quoted(&self.text(sheet, row, column)))
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.copied = Some(Copied {
            text: text.clone(),
            sheet,
            range: source,
            data,
            cut,
        });
        Ok(text)
    }

    /// 범위에 병합한 칸이 걸쳐 있는지.
    fn has_merged(&self, sheet: u32, (top, left, bottom, right): (i32, i32, i32, i32)) -> bool {
        self.model().workbook.worksheet(sheet).is_ok_and(|w| {
            w.merged_cells.iter().any(|m| {
                m.row <= bottom
                    && m.row + m.height > top
                    && m.column <= right
                    && m.column + m.width > left
            })
        })
    }

    /// 선택한 곳에 붙여넣고, 붙여넣은 범위를 돌려준다.
    pub fn paste(&mut self, sheet: u32, target: Range, text: &str) -> Result<Range, String> {
        let normalized = text.replace("\r\n", "\n");
        let normalized = normalized.strip_suffix('\n').unwrap_or(&normalized);
        // 이 문서에서 복사한 것이라면 수식과 서식까지 붙여넣는다.
        // 병합한 칸은 저장할 수 없으므로 값만 붙여넣는다.
        let own = self
            .copied
            .as_ref()
            .filter(|c| c.text == normalized)
            .is_some_and(|c| !self.has_merged(c.sheet, c.range));
        let (height, width) = match &self.copied {
            Some(c) if own => (
                (c.range.2 - c.range.0 + 1) as usize,
                (c.range.3 - c.range.1 + 1) as usize,
            ),
            _ => table_size(normalized),
        };
        if height == 0 {
            return Ok(target);
        }
        let pasted = Range::new(
            (target.top, target.left),
            (
                target.top.saturating_add(height as i32 - 1).min(LAST_ROW),
                target
                    .left
                    .saturating_add(width as i32 - 1)
                    .min(LAST_COLUMN),
            ),
        );
        if pasted.cells() > RANGE_LIMIT {
            return Err("붙여넣을 내용이 너무 큽니다".into());
        }
        self.select(sheet, (pasted.top, pasted.left), pasted)?;
        match &self.copied {
            Some(c) if own => {
                // 잘라내어 옮기기는 같은 시트 안에서만 한다.
                let cut = c.cut && c.sheet == sheet;
                self.model
                    .paste_from_clipboard(c.sheet, c.range, &c.data, cut)?;
                if cut {
                    self.copied = None;
                }
            }
            _ => self
                .model
                .paste_csv_string(&Self::area(sheet, pasted), normalized)?,
        }
        self.step();
        Ok(pasted)
    }

    pub fn undo(&mut self) -> Result<(), String> {
        if let Some(step) = self.done.pop() {
            self.model.undo()?;
            self.undone.push(step);
            self.revision += 1;
        }
        Ok(())
    }

    pub fn redo(&mut self) -> Result<(), String> {
        if let Some(step) = self.undone.pop() {
            self.model.redo()?;
            self.done.push(step);
            self.revision += 1;
        }
        Ok(())
    }

    /// `path`의 확장자에 맞는 형식으로 저장한다. 사용자에게 알릴 말을 돌려준다.
    /// `sheet`는 csv로 저장할 때의 시트다.
    pub fn save(&mut self, path: &Path, sheet: u32) -> Result<String, String> {
        let csv = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
        let mut notes = Vec::new();
        let bytes = if csv {
            let (bytes, converted) = match &self.format {
                Format::Csv(file) => file.write(self.model.get_model(), 0)?,
                _ => CsvFile::default().write(self.model.get_model(), sheet)?,
            };
            if converted {
                notes.push("원래 인코딩에 없는 글자가 있어 UTF-8로 저장했습니다");
            }
            if self.colored {
                notes.push("csv에는 색이 저장되지 않습니다");
            }
            if self.sheets().len() > 1 {
                notes.push("csv에는 현재 시트만 저장됩니다");
            }
            bytes
        } else {
            match &self.format {
                Format::Xlsx(package) => package.build(self.model.get_model())?,
                // 원본 xlsx가 없으면 처음부터 만든다.
                _ => ironcalc::export::save_xlsx_to_writer(
                    self.model.get_model(),
                    std::io::Cursor::new(Vec::new()),
                )
                .map_err(|e| format!("xlsx를 만들지 못했습니다: {e}"))?
                .into_inner(),
            }
        };
        if self.needs_backup.as_deref() == Some(path) {
            if files::backup(path).map_err(|e| format!("백업하지 못해 저장을 멈췄습니다: {e}"))?
            {
                notes.push("원본은 .bak으로 보관");
            }
            self.needs_backup = None;
        }
        files::write_atomic(path, &bytes).map_err(|e| format!("파일을 쓰지 못했습니다: {e}"))?;
        // xlsx 문서를 csv로 내보내면 서식과 수식이 빠지므로, 저장한 것으로 치지 않는다.
        let export = csv && matches!(self.format, Format::Xlsx(_) | Format::New);
        let done = if export {
            "csv로 내보냈습니다"
        } else {
            self.path = Some(path.to_path_buf());
            self.saved_step = self.done.last().copied().unwrap_or(0);
            "저장했습니다"
        };
        Ok(if notes.is_empty() {
            done.into()
        } else {
            format!("{done} ({})", notes.join(", "))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("onesheet-{}-{name}", std::process::id()))
    }

    #[test]
    fn column_names() {
        for (column, name) in [(1, "A"), (26, "Z"), (27, "AA"), (702, "ZZ"), (703, "AAA")] {
            assert_eq!(column_name(column), name);
        }
        assert_eq!(column_name(LAST_COLUMN), "XFD");
    }

    #[test]
    fn calculates_and_tracks_changes() {
        let mut book = Book::new().unwrap();
        book.set(0, 1, 1, "10").unwrap();
        book.set(0, 2, 1, "32").unwrap();
        book.set(0, 3, 1, "=SUM(A1:A2)").unwrap();
        book.set(0, 4, 1, "합계").unwrap();
        assert_eq!(book.text(0, 3, 1), "42");
        assert_eq!(book.content(0, 3, 1), "=SUM(A1:A2)");
        assert_eq!(book.text(0, 4, 1), "합계");
        assert!(book.is_modified());
        book.set(0, 1, 1, "100").unwrap();
        assert_eq!(book.text(0, 3, 1), "132");
        book.undo().unwrap();
        assert_eq!(book.text(0, 3, 1), "42");
        book.redo().unwrap();
        assert_eq!(book.text(0, 3, 1), "132");
    }

    #[test]
    fn copy_paste_moves_references() {
        let mut book = Book::new().unwrap();
        book.set(0, 1, 1, "1").unwrap();
        book.set(0, 2, 1, "2").unwrap();
        book.set(0, 1, 2, "=A1*10").unwrap();
        let one = Range::new((1, 2), (1, 2));
        let text = book.copy(0, one, false).unwrap();
        assert_eq!(text, "10");
        book.paste(0, Range::new((2, 2), (2, 2)), &text).unwrap();
        assert_eq!(book.content(0, 2, 2), "=A2*10");
        assert_eq!(book.text(0, 2, 2), "20");
        // 다른 프로그램에서 복사한 표.
        book.paste(0, Range::new((4, 1), (4, 1)), "가\t1\r\n나\t2\r\n")
            .unwrap();
        assert_eq!(book.text(0, 5, 1), "나");
        assert_eq!(book.text(0, 5, 2), "2");
        book.clear(0, Range::new((4, 1), (5, 2))).unwrap();
        assert_eq!(book.text(0, 5, 1), "");
    }

    #[test]
    fn cut_moves_and_blank_cells_survive_copy() {
        let mut book = Book::new().unwrap();
        book.set(0, 1, 2, "5").unwrap();
        book.set(0, 2, 1, "=B1+1").unwrap();
        let range = Range::new((1, 1), (1, 2));
        let text = book.copy(0, range, true).unwrap();
        assert_eq!(text, "\t5");
        book.paste(0, Range::new((4, 1), (4, 1)), "\t5\r\n")
            .unwrap();
        assert_eq!(book.text(0, 4, 2), "5");
        assert_eq!(book.text(0, 1, 2), "");
        // 옮긴 칸을 가리키던 수식이 따라간다.
        assert_eq!(book.content(0, 2, 1), "=B4+1");
        book.undo().unwrap();
        assert_eq!(book.text(0, 1, 2), "5");
        assert_eq!(book.text(0, 4, 2), "");
        assert_eq!(book.content(0, 2, 1), "=B1+1");
    }

    #[test]
    fn colors_cells_with_undo_and_saves_them() {
        let mut book = Book::new().unwrap();
        book.set(0, 1, 1, "색").unwrap();
        let whole_row = Range::new((1, 1), (1, LAST_COLUMN));
        book.fill(0, whole_row, Some(0x00b050)).unwrap();
        let color = |book: &Book| book.color(&book.style(0, 1, 1).fill.color);
        assert_eq!(color(&book), Some(0x00b050));
        book.undo().unwrap();
        assert_eq!(color(&book), None);
        book.redo().unwrap();
        let path = temporary("fill.xlsx");
        book.save(&path, 0).unwrap();
        let mut again = Book::open(&path).unwrap();
        assert_eq!(color(&again), Some(0x00b050));
        again
            .fill(0, Range::new((3, 3), (4, 4)), Some(0xff0000))
            .unwrap();
        again.save(&path, 0).unwrap();
        let third = Book::open(&path).unwrap();
        assert_eq!(
            third.color(&third.style(0, 4, 4).fill.color),
            Some(0xff0000)
        );
        assert_eq!(color(&third), Some(0x00b050));
        std::fs::remove_file(&path).unwrap();
        let _ = std::fs::remove_file(temporary("fill.xlsx.bak"));
    }

    #[test]
    fn exporting_csv_keeps_the_workbook_unsaved() {
        let mut book = Book::new().unwrap();
        book.set(0, 1, 1, "1").unwrap();
        let path = temporary("export.csv");
        book.save(&path, 0).unwrap();
        assert!(book.is_modified());
        assert_eq!(book.path, None);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn csv_file_round_trips() {
        let path = temporary("round.csv");
        let source = "이름,번호\r\n김,007\r\n";
        std::fs::write(&path, source).unwrap();
        let mut book = Book::open(&path).unwrap();
        book.set(0, 3, 1, "이").unwrap();
        book.save(&path, 0).unwrap();
        assert!(!book.is_modified());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{source}이\r\n")
        );
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(temporary("round.csv.bak")).unwrap();
    }

    #[test]
    fn new_book_round_trips_through_xlsx() {
        let mut book = Book::new().unwrap();
        book.set(0, 1, 1, "7").unwrap();
        book.set(0, 2, 1, "=A1*6").unwrap();
        book.set(0, 3, 1, "한글 <&>").unwrap();
        let path = temporary("new.xlsx");
        book.save(&path, 0).unwrap();
        assert!(!book.is_modified());
        let mut again = Book::open(&path).unwrap();
        assert_eq!(again.text(0, 2, 1), "42");
        assert_eq!(again.text(0, 3, 1), "한글 <&>");
        // 원본이 있는 xlsx를 고쳐 저장한다.
        again.set(0, 1, 1, "8").unwrap();
        again.set(0, 5, 3, "=A2+1").unwrap();
        again.save(&path, 0).unwrap();
        let third = Book::open(&path).unwrap();
        assert_eq!(third.text(0, 2, 1), "48");
        assert_eq!(third.text(0, 5, 3), "49");
        std::fs::remove_file(&path).unwrap();
        let _ = std::fs::remove_file(temporary("new.xlsx.bak"));
    }

    /// 모든 칸의 (시트, 행, 열) → (입력 내용, 보이는 값).
    fn contents(book: &Book) -> std::collections::BTreeMap<(u32, i32, i32), (String, String)> {
        book.model()
            .get_all_cells()
            .into_iter()
            .map(|c| {
                let key = (c.index, c.row, c.column);
                let value = (
                    book.content(c.index, c.row, c.column),
                    book.text(c.index, c.row, c.column),
                );
                (key, value)
            })
            .filter(|(_, (content, _))| !content.is_empty())
            .collect()
    }

    /// 폴더의 실제 xlsx들을 고쳐 저장한 뒤 다시 읽어 비교한다.
    /// `ONESHEET_CORPUS=폴더 cargo test corpus -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn corpus_round_trip() {
        let mut folders = vec![PathBuf::from(std::env::var("ONESHEET_CORPUS").unwrap())];
        let (mut opened, mut refused, mut failed) = (0, Vec::new(), Vec::new());
        let path = temporary("corpus.xlsx");
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let source = entry.unwrap().path();
                if source.is_dir() {
                    folders.push(source);
                    continue;
                }
                if source.extension().is_none_or(|e| e != "xlsx") {
                    continue;
                }
                let name = source.file_name().unwrap().to_string_lossy().into_owned();
                let mut book = match std::panic::catch_unwind(|| Book::open(&source)) {
                    Ok(Ok(book)) => book,
                    Ok(Err(error)) => {
                        refused.push(format!("{name}: {error}"));
                        continue;
                    }
                    Err(_) => {
                        refused.push(format!("{name}: panic"));
                        continue;
                    }
                };
                opened += 1;
                book.needs_backup = None;
                // 첫 시트의 A1을 바꾸고 먼 곳에 칸을 더한다.
                let result = book
                    .set(0, 1, 1, "123")
                    .and_then(|()| book.set(0, 3000, 30, "=A1*2"))
                    .and_then(|()| book.save(&path, 0))
                    .and_then(|_| Book::open(&path));
                match result {
                    Ok(again) => {
                        let (before, after) = (contents(&book), contents(&again));
                        let different: Vec<_> = before
                            .keys()
                            .chain(after.keys())
                            .filter(|k| before.get(k) != after.get(k))
                            .collect();
                        if let Some(&first) = different.first() {
                            failed.push(format!(
                                "{name}: {} differences, {first:?} {:?} -> {:?}",
                                different.len(),
                                before.get(first),
                                after.get(first)
                            ));
                        }
                    }
                    Err(error) => failed.push(format!("{name}: {error}")),
                }
            }
        }
        let _ = std::fs::remove_file(&path);
        println!(
            "opened {opened}, refused {}, mismatched {}",
            refused.len(),
            failed.len()
        );
        for line in refused.iter().chain(&failed) {
            println!("  {line}");
        }
    }
}
