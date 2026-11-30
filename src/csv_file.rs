//! CSV 읽기와 쓰기. 고치지 않은 칸은 원래 글자 그대로 저장한다.
//!
//! 한국어 환경의 CSV는 UTF-8이 아니면 CP949(EUC-KR)인 경우가 많다.

use std::collections::HashMap;

use encoding_rs::{EUC_KR, UTF_8};
use ironcalc_base::{Model, types::CellType};

use crate::book::{LAST_COLUMN, LAST_ROW};

/// 읽을 수 있는 칸 수.
const CELL_LIMIT: usize = 1_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Encoding {
    #[default]
    Utf8,
    /// 바이트 순서 표시가 있는 UTF-8. Excel이 한글을 알아본다.
    Utf8Bom,
    Cp949,
}

pub struct CsvFile {
    pub encoding: Encoding,
    rows: Vec<Vec<String>>,
    /// 읽은 직후의 칸 내용. 바뀐 칸을 찾는 데 쓴다.
    loaded: HashMap<(i32, i32), String>,
}

impl Default for CsvFile {
    /// 새로 내보내는 CSV는 Excel에서도 한글이 보이게 한다.
    fn default() -> Self {
        Self {
            encoding: Encoding::Utf8Bom,
            rows: Vec::new(),
            loaded: HashMap::new(),
        }
    }
}

/// 숫자로 읽었다가 다시 써도 글자가 같은지.
fn is_plain_number(field: &str) -> bool {
    field
        .parse::<f64>()
        .is_ok_and(|v| v.is_finite() && v.to_string() == field)
}

impl CsvFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let (text, encoding) = if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
            let text = std::str::from_utf8(rest).map_err(|_| "UTF-8로 읽을 수 없습니다")?;
            (text.to_string(), Encoding::Utf8Bom)
        } else if let Ok(text) = std::str::from_utf8(bytes) {
            (text.to_string(), Encoding::Utf8)
        } else {
            let (text, failed) = EUC_KR.decode_without_bom_handling(bytes);
            if failed {
                return Err("글자 인코딩을 알 수 없습니다 (UTF-8, CP949만 지원)".into());
            }
            (text.into_owned(), Encoding::Cp949)
        };
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(text.as_bytes());
        let mut rows = Vec::new();
        let mut cells = 0;
        for record in reader.records() {
            let record = record.map_err(|e| format!("CSV를 읽지 못했습니다: {e}"))?;
            cells += record.len();
            if cells > CELL_LIMIT
                || rows.len() >= LAST_ROW as usize
                || record.len() > LAST_COLUMN as usize
            {
                return Err("CSV가 너무 큽니다".into());
            }
            rows.push(record.iter().map(str::to_string).collect());
        }
        Ok(Self {
            encoding,
            rows,
            loaded: HashMap::new(),
        })
    }

    /// 칸을 채운다. `007`처럼 모양이 바뀔 값과 수식처럼 보이는 값은 글자로 둔다.
    pub fn fill(&self, model: &mut Model<'_>) -> Result<(), String> {
        for (row, fields) in (1..).zip(&self.rows) {
            for (column, field) in (1..).zip(fields) {
                if field.is_empty() {
                    continue;
                }
                let input = if is_plain_number(field) {
                    field.clone()
                } else {
                    format!("'{field}")
                };
                model.set_user_input(0, row, column, input)?;
            }
        }
        Ok(())
    }

    pub fn with_snapshot(mut self, model: &Model<'_>) -> Result<Self, String> {
        for (row, fields) in (1..).zip(&self.rows) {
            for column in (1..).take(fields.len()) {
                self.loaded.insert(
                    (row, column),
                    model.get_localized_cell_content(0, row, column)?,
                );
            }
        }
        Ok(self)
    }

    /// 저장할 바이트와, 인코딩을 바꿔야 했는지를 돌려준다.
    pub fn write(&self, model: &Model<'_>, sheet: u32) -> Result<(Vec<u8>, bool), String> {
        let dimension = model.workbook.worksheet(sheet)?.dimension();
        let mut used: HashMap<i32, i32> = HashMap::new();
        for (row, column, _) in model.workbook.worksheet(sheet)?.sheet_data.cells() {
            if !model
                .get_localized_cell_content(sheet, row, column)?
                .is_empty()
            {
                let last = used.entry(row).or_default();
                *last = (*last).max(column);
            }
        }
        // 지워서 빈 끝부분은 버리되, 원래 있던 빈 칸은 유지한다.
        let rows = used
            .keys()
            .copied()
            .max()
            .unwrap_or(0)
            .max(self.rows.len().min(dimension.max_row.max(0) as usize) as i32);
        let mut writer = csv::WriterBuilder::new()
            .flexible(true)
            .terminator(csv::Terminator::CRLF)
            .from_writer(Vec::new());
        for row in 1..=rows {
            let original = self.rows.get(row as usize - 1);
            let width = used
                .get(&row)
                .copied()
                .unwrap_or(0)
                .max(original.map_or(0, |r| r.len() as i32));
            let mut record = Vec::with_capacity(width as usize);
            for column in 1..=width {
                let content = model.get_localized_cell_content(sheet, row, column)?;
                let kept = original
                    .and_then(|r| r.get(column as usize - 1))
                    .filter(|_| {
                        self.loaded
                            .get(&(row, column))
                            .is_some_and(|loaded| *loaded == content)
                    });
                record.push(match kept {
                    Some(field) => field.clone(),
                    None if content.starts_with('=') => {
                        // CSV에는 계산 결과를 적는다.
                        match model.workbook.worksheet(sheet)?.cell(row, column) {
                            Some(cell) if cell.get_type() == CellType::Number => {
                                match model.get_cell_value_by_index(sheet, row, column)? {
                                    ironcalc_base::cell::CellValue::Number(v) => v.to_string(),
                                    _ => model.get_formatted_cell_value(sheet, row, column)?,
                                }
                            }
                            _ => model.get_formatted_cell_value(sheet, row, column)?,
                        }
                    }
                    None => content.strip_prefix('\'').unwrap_or(&content).to_string(),
                });
            }
            if record.is_empty() {
                record.push(String::new());
            }
            writer.write_record(&record).map_err(|e| e.to_string())?;
        }
        let bytes = writer.into_inner().map_err(|e| e.to_string())?;
        let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
        Ok(encode(&text, self.encoding))
    }
}

fn encode(text: &str, encoding: Encoding) -> (Vec<u8>, bool) {
    let with_bom = || [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat();
    match encoding {
        Encoding::Utf8 => (UTF_8.encode(text).0.into_owned(), false),
        Encoding::Utf8Bom => (with_bom(), false),
        Encoding::Cp949 => {
            let (bytes, _, unmappable) = EUC_KR.encode(text);
            if unmappable {
                (with_bom(), true)
            } else {
                (bytes.into_owned(), false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(bytes: &[u8]) -> (CsvFile, Model<'static>) {
        let file = CsvFile::parse(bytes).unwrap();
        let mut model = Model::new_empty("t", "en", "UTC", "en").unwrap();
        file.fill(&mut model).unwrap();
        model.evaluate();
        (file.with_snapshot(&model).unwrap(), model)
    }

    #[test]
    fn untouched_values_are_written_back_exactly() {
        let source =
            "이름,코드,금액,비고\r\n김,007,1.50,=1+1\r\n,,\"1,000\",\"따옴표 \"\"안\"\"\"\r\n";
        let (file, model) = load(source.as_bytes());
        // 수식처럼 보이는 값은 실행하지 않는다.
        assert_eq!(model.get_formatted_cell_value(0, 2, 4).unwrap(), "=1+1");
        assert_eq!(model.get_formatted_cell_value(0, 2, 2).unwrap(), "007");
        let (bytes, converted) = file.write(&model, 0).unwrap();
        assert!(!converted);
        assert_eq!(String::from_utf8(bytes).unwrap(), source);
    }

    #[test]
    fn keeps_cp949_and_writes_formula_results() {
        let (bytes, _, _) = EUC_KR.encode("품목,값\r\n사과,3\r\n");
        let (file, mut model) = load(&bytes);
        assert_eq!(file.encoding, Encoding::Cp949);
        assert_eq!(model.get_formatted_cell_value(0, 2, 1).unwrap(), "사과");
        model.set_user_input(0, 3, 2, "=B2*7".into()).unwrap();
        model.evaluate();
        let (written, converted) = file.write(&model, 0).unwrap();
        assert!(!converted);
        let (text, _) = EUC_KR.decode_without_bom_handling(&written);
        assert_eq!(text, "품목,값\r\n사과,3\r\n,21\r\n");
        // CP949에 없는 글자는 UTF-8로 바꿔 저장한다.
        model.set_user_input(0, 1, 1, "😀".into()).unwrap();
        let (written, converted) = file.write(&model, 0).unwrap();
        assert!(converted && written.starts_with(&[0xef, 0xbb, 0xbf]));
    }
}
