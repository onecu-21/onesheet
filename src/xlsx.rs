//! 원본을 보존하는 xlsx 저장.
//!
//! 바뀐 칸의 `<c>` 요소만 다시 쓰고, 나머지 XML과 다른 파트는 원본 그대로 둔다.
//! 그래서 이 프로그램이 모르는 차트, 그림, 조건부 서식 등이 사라지지 않는다.

mod styles;

use std::{
    collections::{BTreeMap, HashMap},
    io::{Cursor, Read, Seek, Write},
};

use ironcalc_base::{
    Model,
    cell::CellValue,
    types::{Cell, Style},
};
use roxmltree::Node;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::book::{LAST_COLUMN, LAST_ROW, column_name};
use styles::Styles;

const PART_LIMIT: u64 = 128 * 1024 * 1024;
/// 파일에는 접두사를 붙여 저장하는 비교적 새로운 함수들.
const NEWER_FUNCTIONS: [&str; 16] = [
    "XLOOKUP",
    "XMATCH",
    "IFS",
    "IFNA",
    "MAXIFS",
    "MINIFS",
    "CONCAT",
    "TEXTJOIN",
    "SWITCH",
    "UNIQUE",
    "SEQUENCE",
    "SORT",
    "SORTBY",
    "FILTER",
    "TEXTBEFORE",
    "TEXTAFTER",
];

/// (행, 열)
type Position = (i32, i32);

/// 칸 하나의 저장할 상태.
#[derive(Clone, PartialEq)]
struct State {
    /// `=`로 시작하는 수식, 없으면 `None`.
    formula: Option<String>,
    value: Value,
    style: Style,
    array: Array,
}

/// 배열 수식과의 관계.
#[derive(Clone, Copy, PartialEq)]
enum Array {
    None,
    /// 배열 수식이 있는 칸. `spreads`는 결과가 여러 칸에 펼쳐지는지.
    Anchor {
        spreads: bool,
    },
    /// 펼쳐진 결과가 놓인 칸.
    Spill,
}

#[derive(Clone, PartialEq)]
enum Value {
    Empty,
    Number(f64),
    Text(String),
    Logical(bool),
    Error(String),
}

pub struct Package {
    bytes: Vec<u8>,
    /// 시트 번호 순서의 파트 이름.
    sheets: Vec<String>,
    /// 읽은 직후의 상태.
    loaded: Vec<BTreeMap<Position, State>>,
    /// 원본에서 쓰이는 서식과 그 번호.
    styles: Vec<(Style, usize)>,
}

fn state(model: &Model<'_>, sheet: u32, row: i32, column: i32) -> Result<State, String> {
    let formula = model.get_cell_formula(sheet, row, column)?;
    let value = match model.get_cell_value_by_index(sheet, row, column)? {
        CellValue::None => Value::Empty,
        CellValue::Number(v) => Value::Number(v),
        CellValue::Boolean(v) => Value::Logical(v),
        CellValue::String(text) => {
            let error = model.get_cell_type(sheet, row, column)?
                == ironcalc_base::types::CellType::ErrorValue;
            if error {
                Value::Error(text)
            } else {
                Value::Text(text)
            }
        }
    };
    let array = match model
        .workbook
        .worksheet(sheet)?
        .cell(row, column)
        .as_deref()
    {
        Some(Cell::SpillCell { .. }) => Array::Spill,
        Some(Cell::ArrayFormula { r, .. }) => Array::Anchor {
            spreads: *r != (1, 1),
        },
        _ => Array::None,
    };
    Ok(State {
        formula,
        value,
        style: model.get_style_for_cell(sheet, row, column)?,
        array,
    })
}

fn snapshot(model: &Model<'_>, sheet: u32) -> Result<BTreeMap<Position, State>, String> {
    model
        .workbook
        .worksheet(sheet)?
        .sheet_data
        .cells()
        .map(|(row, column, _)| Ok(((row, column), state(model, sheet, row, column)?)))
        .collect()
}

fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(|n| n.is_element())
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    elements(node).find(|n| n.tag_name().name() == name)
}

fn read_part<R: Read + Seek>(archive: &mut ZipArchive<R>, name: &str) -> Result<String, String> {
    let file = archive
        .by_name(name)
        .map_err(|_| format!("{name}이 없습니다"))?;
    let mut text = String::new();
    file.take(PART_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > PART_LIMIT {
        return Err(format!("{name}이 너무 큽니다"));
    }
    Ok(text)
}

fn parse(xml: &str) -> Result<roxmltree::Document<'_>, String> {
    roxmltree::Document::parse(xml).map_err(|e| format!("XML을 해석하지 못했습니다: {e}"))
}

/// 표 시트의 이름과 파트 이름.
fn sheet_parts<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<Vec<(String, String)>, String> {
    let relations = read_part(archive, "xl/_rels/workbook.xml.rels")?;
    let targets: HashMap<String, String> = elements(parse(&relations)?.root_element())
        .filter(|n| {
            n.attribute("Type")
                .is_some_and(|t| t.ends_with("/worksheet"))
        })
        .filter_map(|n| {
            let target = n.attribute("Target")?;
            let path = match target.strip_prefix('/') {
                Some(absolute) => absolute.to_string(),
                None => format!("xl/{target}"),
            };
            Some((n.attribute("Id")?.to_string(), path))
        })
        .collect();
    let workbook = read_part(archive, "xl/workbook.xml")?;
    let document = parse(&workbook)?;
    let sheets = child(document.root_element(), "sheets").ok_or("시트 목록이 없습니다")?;
    Ok(elements(sheets)
        .filter_map(|sheet| {
            let part = sheet
                .attributes()
                .find(|a| a.name() == "id")
                .and_then(|a| targets.get(a.value()))?;
            Some((sheet.attribute("name")?.to_string(), part.clone()))
        })
        .collect())
}

/// "B12" → (12, 2)
fn position(reference: &str) -> Option<Position> {
    let split = reference.find(|c: char| c.is_ascii_digit())?;
    let column = reference[..split].bytes().try_fold(0i32, |total, b| {
        let digit = i32::from(b.to_ascii_uppercase().checked_sub(b'A')?) + 1;
        (digit <= 26).then(|| total.saturating_mul(26).saturating_add(digit))
    })?;
    Some((reference[split..].parse().ok()?, column))
}

fn escape(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\t' | '\n' | '\r' => result.push(ch),
            // XML에 넣을 수 없는 문자는 버린다.
            c if c < ' ' || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => result.push(c),
        }
    }
    result
}

/// 파일에 저장하는 모양의 수식 (`=` 없음, 새 함수에는 접두사).
fn file_formula(formula: &str) -> String {
    let formula = formula.strip_prefix('=').unwrap_or(formula);
    let mut result = String::new();
    let mut word = String::new();
    let mut quoted = false;
    for ch in formula.chars() {
        if ch == '"' {
            quoted = !quoted;
        }
        if !quoted && (ch.is_ascii_alphanumeric() || ch == '_' || ch == '.') {
            word.push(ch);
            continue;
        }
        if ch == '(' && NEWER_FUNCTIONS.contains(&word.to_ascii_uppercase().as_str()) {
            result.push_str("_xlfn.");
        }
        result.push_str(&word);
        word.clear();
        result.push(ch);
    }
    result + &word
}

/// 저장해야 하는 칸들. `None`은 지워진 칸이다.
///
/// 배열 수식은 수식이 그대로면 원본을 남긴다. 결과는 Excel이 다시 계산한다.
fn changes(
    current: &BTreeMap<Position, State>,
    loaded: &BTreeMap<Position, State>,
) -> Result<BTreeMap<Position, Option<State>>, String> {
    let mut changes = BTreeMap::new();
    for (&at, state) in current {
        let before = loaded.get(&at);
        if before == Some(state) {
            continue;
        }
        match state.array {
            Array::None => {
                changes.insert(at, Some(state.clone()));
            }
            Array::Anchor { spreads } => {
                let kept = before.is_some_and(|b| {
                    matches!(b.array, Array::Anchor { .. }) && b.formula == state.formula
                });
                match (kept, spreads) {
                    (true, _) => {}
                    // 한 칸짜리 새 수식은 보통 수식으로 적는다.
                    (false, false) => {
                        changes.insert(at, Some(state.clone()));
                    }
                    (false, true) => {
                        return Err(format!(
                            "{}{} 칸처럼 여러 칸에 펼쳐지는 새 수식은 아직 xlsx로 저장할 수 없습니다",
                            column_name(at.1),
                            at.0
                        ));
                    }
                }
            }
            // 원래 있던 내용 자리에 결과가 펼쳐졌으면 그 내용을 지운다.
            Array::Spill => {
                if before.is_some_and(|b| b.array != Array::Spill) {
                    let mut empty = state.clone();
                    empty.value = Value::Empty;
                    changes.insert(at, Some(empty));
                }
            }
        }
    }
    for &at in loaded.keys().filter(|at| !current.contains_key(at)) {
        changes.insert(at, None);
    }
    Ok(changes)
}

/// `<c>` 요소. 내용도 서식도 없으면 빈 문자열.
fn cell_xml((row, column): Position, style: Option<&str>, state: Option<&State>) -> String {
    let reference = format!("{}{row}", column_name(column));
    let style = style
        .filter(|s| *s != "0")
        .map(|s| format!(r#" s="{s}""#))
        .unwrap_or_default();
    let formula = state
        .and_then(|s| s.formula.as_deref())
        .map(|f| format!("<f>{}</f>", escape(&file_formula(f))));
    let value = state.map_or(&Value::Empty, |s| &s.value);
    let (kind, body) = match (value, &formula) {
        (Value::Empty, None) => {
            return if style.is_empty() {
                String::new()
            } else {
                format!(r#"<c r="{reference}"{style}/>"#)
            };
        }
        (Value::Empty, Some(_)) => ("", String::new()),
        (Value::Number(v), _) => ("", format!("<v>{v}</v>")),
        (Value::Logical(v), _) => (r#" t="b""#, format!("<v>{}</v>", u8::from(*v))),
        (Value::Error(e), _) => (r#" t="e""#, format!("<v>{}</v>", escape(e))),
        (Value::Text(text), Some(_)) => (r#" t="str""#, format!("<v>{}</v>", escape(text))),
        (Value::Text(text), None) => (
            r#" t="inlineStr""#,
            format!(r#"<is><t xml:space="preserve">{}</t></is>"#, escape(text)),
        ),
    };
    format!(
        r#"<c r="{reference}"{style}{kind}>{}{body}</c>"#,
        formula.unwrap_or_default()
    )
}

/// 원본의 칸들: 위치 → 요소.
fn source_cells<'a, 'input>(
    data: Node<'a, 'input>,
) -> BTreeMap<i32, (Node<'a, 'input>, BTreeMap<i32, Node<'a, 'input>>)> {
    let mut rows = BTreeMap::new();
    let mut next_row = 1;
    for row in elements(data) {
        // 위치를 생략하면 앞 요소 다음이다.
        let number = row
            .attribute("r")
            .and_then(|r| r.parse().ok())
            .unwrap_or(next_row);
        next_row = number + 1;
        let mut cells = BTreeMap::new();
        let mut next_column = 1;
        for cell in elements(row) {
            let column = cell
                .attribute("r")
                .and_then(position)
                .map_or(next_column, |p| p.1);
            next_column = column + 1;
            cells.insert(column, cell);
        }
        rows.insert(number, (row, cells));
    }
    rows
}

/// 바뀐 칸을 반영한 시트 XML. `styles`는 서식 → 원본의 서식 번호.
fn patch_sheet(
    xml: &str,
    changes: &BTreeMap<Position, Option<State>>,
    loaded: &BTreeMap<Position, State>,
    styles: &mut Styles,
) -> Result<String, String> {
    let document = parse(xml)?;
    let data = child(document.root_element(), "sheetData").ok_or("시트 데이터가 없습니다")?;
    let rows = source_cells(data);

    let mut changes = changes.clone();
    // 공유 수식의 기준 칸을 바꾸면, 따라 쓰던 칸들에 수식을 직접 적어야 한다.
    let mut shared: Vec<&str> = Vec::new();
    for (&number, (_, cells)) in &rows {
        for (&column, cell) in cells {
            if let Some(f) = child(*cell, "f")
                && changes.contains_key(&(number, column))
                && f.attribute("ref").is_some()
                && let Some(group) = f.attribute("si")
            {
                shared.push(group);
            }
        }
    }
    for (&number, (_, cells)) in &rows {
        for (&column, cell) in cells {
            let follows = child(*cell, "f")
                .and_then(|f| f.attribute("si"))
                .is_some_and(|group| shared.contains(&group));
            if follows {
                changes
                    .entry((number, column))
                    .or_insert_with(|| loaded.get(&(number, column)).cloned());
            }
        }
    }

    let mut render =
        |at: Position, source: Option<Node>, state: Option<&State>| -> Result<String, String> {
            let original = source.and_then(|c| c.attribute("s"));
            // 서식이 그대로면 원본 번호를, 새 칸이거나 바뀌었으면 맞는 번호를 찾는다.
            let unchanged = match (loaded.get(&at), state) {
                (Some(before), Some(now)) => before.style == now.style,
                (_, None) => true,
                (None, Some(_)) => false,
            };
            let found = match state {
                Some(now) if !unchanged => styles.index(&now.style)?.map(|i| i.to_string()),
                _ => None,
            };
            if !unchanged && found.is_none() && state.is_some_and(|s| s.style != Style::default()) {
                return Err(format!(
                    "{}{} 칸의 서식을 저장할 수 없습니다",
                    column_name(at.1),
                    at.0
                ));
            }
            Ok(cell_xml(at, found.as_deref().or(original), state))
        };

    let mut numbers: Vec<i32> = rows
        .keys()
        .copied()
        .chain(changes.keys().map(|p| p.0))
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    let mut body = String::new();
    for number in numbers {
        let changed: BTreeMap<i32, &Option<State>> = changes
            .range((number, 0)..=(number, i32::MAX))
            .map(|(p, state)| (p.1, state))
            .collect();
        let source = rows.get(&number);
        if changed.is_empty() {
            if let Some((row, _)) = source {
                body.push_str(&xml[row.range()]);
            }
            continue;
        }
        let mut columns: Vec<i32> = source
            .iter()
            .flat_map(|(_, cells)| cells.keys().copied())
            .chain(changed.keys().copied())
            .collect();
        columns.sort_unstable();
        columns.dedup();
        let mut cells = String::new();
        for column in columns {
            let original = source.and_then(|(_, c)| c.get(&column).copied());
            match (changed.get(&column), original) {
                (Some(state), original) => {
                    cells.push_str(&render((number, column), original, state.as_ref())?);
                }
                (None, Some(original)) => cells.push_str(&xml[original.range()]),
                (None, None) => {}
            }
        }
        match source {
            Some((row, _)) => {
                // `spans`는 칸 범위를 알려 주는 선택 정보라, 어긋나지 않게 뺀다.
                body.push_str("<row");
                if row.attribute("r").is_none() {
                    body.push_str(&format!(r#" r="{number}""#));
                }
                for attribute in row.attributes().filter(|a| a.name() != "spans") {
                    body.push(' ');
                    body.push_str(&xml[attribute.range()]);
                }
                body.push('>');
                body.push_str(&cells);
                body.push_str("</row>");
            }
            None if !cells.is_empty() => {
                body.push_str(&format!(r#"<row r="{number}">{cells}</row>"#));
            }
            None => {}
        }
    }

    // 접두사가 붙은 이름도 원본대로 쓴다.
    let raw = &xml[data.range()];
    let name = raw[1..]
        .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .next()
        .unwrap_or("sheetData");
    if name != "sheetData" {
        return Err("지원하지 않는 XML 접두사를 쓰는 파일입니다".into());
    }
    let mut result = String::with_capacity(xml.len());
    result.push_str(&xml[..data.range().start]);
    result.push_str("<sheetData>");
    result.push_str(&body);
    result.push_str("</sheetData>");
    result.push_str(&xml[data.range().end..]);

    // 사용 범위 표시를 넓힌다.
    if let Some(dimension) = child(document.root_element(), "dimension") {
        let used = changes
            .iter()
            .filter(|(_, state)| state.is_some())
            .map(|(&p, _)| p)
            .chain(
                rows.iter()
                    .flat_map(|(&r, (_, c))| c.keys().map(move |&k| (r, k))),
            );
        let bounds = used.fold(None, |bounds: Option<(Position, Position)>, (r, c)| {
            Some(bounds.map_or(((r, c), (r, c)), |(low, high)| {
                ((low.0.min(r), low.1.min(c)), (high.0.max(r), high.1.max(c)))
            }))
        });
        if let Some((low, high)) = bounds {
            let reference = format!(
                r#"<dimension ref="{}{}:{}{}"/>"#,
                column_name(low.1),
                low.0,
                column_name(high.1),
                high.0
            );
            // dimension은 sheetData보다 앞에 있어 위치가 변하지 않는다.
            result.replace_range(dimension.range(), &reference);
        }
    }
    Ok(result)
}

/// Excel이 열 때 모든 수식을 다시 계산하게 한다.
fn request_recalculation(xml: &str) -> Result<String, String> {
    let document = parse(xml)?;
    let root = document.root_element();
    let mut result = xml.to_string();
    if let Some(settings) = child(root, "calcPr") {
        if settings.attribute("fullCalcOnLoad").is_none() {
            let at = settings.range().start + "<calcPr".len();
            result.insert_str(at, r#" fullCalcOnLoad="1""#);
        }
    } else if let Some(previous) = child(root, "definedNames").or_else(|| child(root, "sheets")) {
        result.insert_str(previous.range().end, r#"<calcPr fullCalcOnLoad="1"/>"#);
    }
    Ok(result)
}

/// 이름이 `needle`을 포함하는 자식 요소를 지운다.
fn remove_entries(xml: &str, needle: &str) -> Result<String, String> {
    let document = parse(xml)?;
    let ranges: Vec<_> = elements(document.root_element())
        .filter(|n| n.attributes().any(|a| a.value().ends_with(needle)))
        .map(|n| n.range())
        .collect();
    let mut result = xml.to_string();
    for range in ranges.into_iter().rev() {
        result.replace_range(range, "");
    }
    Ok(result)
}

impl Package {
    /// `model`은 `bytes`를 읽어 계산을 마친 상태여야 한다.
    pub fn new(bytes: Vec<u8>, model: &Model<'_>) -> Result<Self, String> {
        let mut archive = ZipArchive::new(Cursor::new(&bytes)).map_err(|e| e.to_string())?;
        let parts: HashMap<String, String> = sheet_parts(&mut archive)?.into_iter().collect();
        let sheets: Vec<String> = model
            .workbook
            .worksheets
            .iter()
            .map(|w| {
                parts
                    .get(&w.name)
                    .cloned()
                    .ok_or_else(|| format!("'{}' 시트의 파일을 찾지 못했습니다", w.name))
            })
            .collect::<Result<_, _>>()?;
        let loaded: Vec<BTreeMap<Position, State>> = (0..sheets.len() as u32)
            .map(|sheet| snapshot(model, sheet))
            .collect::<Result<_, _>>()?;
        let mut styles: Vec<(Style, usize)> = Vec::new();
        for ((sheet, part), cells) in (0u32..).zip(&sheets).zip(&loaded) {
            let xml = read_part(&mut archive, part)?;
            let document = parse(&xml)?;
            let root = document.root_element();
            let mut add = |index: Option<&str>, style: Option<Style>| {
                if let (Some(index), Some(style)) = (index.and_then(|i| i.parse().ok()), style)
                    && !styles.iter().any(|(s, _)| *s == style)
                {
                    styles.push((style, index));
                }
            };
            // 아무것도 없는 칸에서 기본, 열, 행의 서식을 알아낸다.
            let probe = |row, column| model.get_style_for_cell(sheet, row, column).ok();
            if let Some(data) = child(root, "sheetData") {
                for (row, (element, columns)) in source_cells(data) {
                    for (column, cell) in columns {
                        let style = cells.get(&(row, column)).map(|s| s.style.clone());
                        add(cell.attribute("s"), style);
                    }
                    if element.attribute("customFormat").is_some() {
                        add(element.attribute("s"), probe(row, LAST_COLUMN));
                    }
                }
            }
            for column in child(root, "cols").into_iter().flat_map(elements) {
                if let Some(first) = column.attribute("min").and_then(|v| v.parse().ok()) {
                    add(column.attribute("style"), probe(LAST_ROW, first));
                }
            }
        }
        if let Some(style) = (!sheets.is_empty())
            .then(|| model.get_style_for_cell(0, LAST_ROW, LAST_COLUMN).ok())
            .flatten()
            && !styles.iter().any(|(s, _)| *s == style)
        {
            styles.push((style, 0));
        }
        Ok(Self {
            bytes,
            sheets,
            loaded,
            styles,
        })
    }

    pub fn build(&self, model: &Model<'_>) -> Result<Vec<u8>, String> {
        let mut archive = ZipArchive::new(Cursor::new(&self.bytes)).map_err(|e| e.to_string())?;
        let mut replaced: HashMap<String, String> = HashMap::new();
        let mut formulas_changed = false;
        let styles_xml = read_part(&mut archive, "xl/styles.xml")?;
        let mut styles = Styles::new(styles_xml, self.styles.clone());
        for ((sheet, part), loaded) in (0u32..).zip(&self.sheets).zip(&self.loaded) {
            let changes = changes(&snapshot(model, sheet)?, loaded)?;
            if changes.is_empty() {
                continue;
            }
            formulas_changed |= changes.iter().any(|(at, state)| {
                loaded.get(at).and_then(|s| s.formula.as_ref())
                    != state.as_ref().and_then(|s| s.formula.as_ref())
            });
            let xml = read_part(&mut archive, part)?;
            replaced.insert(
                part.clone(),
                patch_sheet(&xml, &changes, loaded, &mut styles)?,
            );
        }
        if let Some(xml) = styles.changed {
            replaced.insert("xl/styles.xml".into(), xml);
        }

        let mut removed = None;
        if !replaced.is_empty() {
            let workbook = read_part(&mut archive, "xl/workbook.xml")?;
            replaced.insert("xl/workbook.xml".into(), request_recalculation(&workbook)?);
        }
        // 수식 칸이 달라지면 계산 순서 목록은 틀려지므로 지운다. Excel이 다시 만든다.
        if formulas_changed && archive.by_name("xl/calcChain.xml").is_ok() {
            removed = Some("xl/calcChain.xml");
            for part in ["[Content_Types].xml", "xl/_rels/workbook.xml.rels"] {
                let xml = read_part(&mut archive, part)?;
                replaced.insert(part.into(), remove_entries(&xml, "calcChain.xml")?);
            }
        }

        let mut output = ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..archive.len() {
            let file = archive.by_index_raw(index).map_err(|e| e.to_string())?;
            let name = file.name().map_err(|e| e.to_string())?.into_owned();
            if removed == Some(name.as_str()) {
                continue;
            }
            match replaced.get(&name) {
                Some(content) => {
                    // 깨진 XML은 파일에 쓰지 않는다.
                    parse(content)?;
                    output
                        .start_file(name, SimpleFileOptions::default())
                        .map_err(|e| e.to_string())?;
                    output
                        .write_all(content.as_bytes())
                        .map_err(|e| e.to_string())?;
                }
                None => output.raw_copy_file(file).map_err(|e| e.to_string())?,
            }
        }
        Ok(output.finish().map_err(|e| e.to_string())?.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironcalc_base::types::Color;

    #[test]
    fn references_and_formulas() {
        assert_eq!(position("B12"), Some((12, 2)));
        assert_eq!(position("XFD1"), Some((1, 16384)));
        assert_eq!(position("1A"), None);
        assert_eq!(
            file_formula(r#"=XLOOKUP(A1,"IFS(",SUM(B1))"#),
            r#"_xlfn.XLOOKUP(A1,"IFS(",SUM(B1))"#
        );
    }

    /// 모르는 요소, 공유 수식, 서식이 있는 시트.
    fn fixture() -> Vec<u8> {
        let mut model = Model::new_empty("f", "en", "UTC", "en").unwrap();
        model.set_user_input(0, 1, 1, "1".into()).unwrap();
        let bytes = ironcalc::export::save_xlsx_to_writer(&model, Cursor::new(Vec::new()))
            .unwrap()
            .into_inner();
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let parts: Vec<String> = sheet_parts(&mut archive)
            .unwrap()
            .into_iter()
            .map(|p| p.1)
            .collect();
        let sheet = read_part(&mut archive, &parts[0]).unwrap();
        let start = sheet.find("<sheetData").unwrap();
        let end = sheet.find("</sheetData>").unwrap() + "</sheetData>".len();
        let data = concat!(
            "<sheetData>",
            r#"<row r="1" spans="1:2" ht="30" customHeight="1"><c r="A1"><v>1</v></c>"#,
            r#"<c r="B1"><f t="shared" ref="B1:B3" si="0">A1*2</f><v>2</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="shared" si="0"/><v>4</v></c></row>"#,
            r#"<row r="3"><c r="A3"><v>3</v></c><c r="B3"><f t="shared" si="0"/><v>6</v></c></row>"#,
            r#"<row r="4"><c r="A4" t="inlineStr"><is><t>그대로</t></is></c></row>"#,
            "</sheetData>"
        );
        let mut patched = format!("{}{data}{}", &sheet[..start], &sheet[end..]);
        // 이 프로그램이 모르는 확장 요소.
        let at = patched.rfind("</worksheet>").unwrap();
        patched.insert_str(at, r#"<extLst><ext uri="keep-me"/></extLst>"#);
        let mut output = ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..archive.len() {
            let file = archive.by_index_raw(index).unwrap();
            if file.name().unwrap() == parts[0] {
                output
                    .start_file(parts[0].clone(), SimpleFileOptions::default())
                    .unwrap();
                output.write_all(patched.as_bytes()).unwrap();
            } else {
                output.raw_copy_file(file).unwrap();
            }
        }
        output
            .start_file("xl/media/unknown.bin", SimpleFileOptions::default())
            .unwrap();
        output.write_all(b"do not touch").unwrap();
        output.finish().unwrap().into_inner()
    }

    fn load(bytes: &[u8]) -> Model<'static> {
        let workbook = ironcalc::import::load_from_xlsx_bytes(bytes, "t", "en", "UTC").unwrap();
        let mut model = Model::from_workbook(workbook, "en").unwrap();
        model.evaluate();
        model
    }

    fn part(bytes: &[u8], name: &str) -> String {
        read_part(&mut ZipArchive::new(Cursor::new(bytes)).unwrap(), name).unwrap()
    }

    #[test]
    fn unchanged_workbook_keeps_every_sheet_byte() {
        let bytes = fixture();
        let model = load(&bytes);
        let package = Package::new(bytes.clone(), &model).unwrap();
        let saved = package.build(&model).unwrap();
        let name = &package.sheets[0];
        assert_eq!(part(&saved, name), part(&bytes, name));
    }

    #[test]
    fn edits_only_what_changed_and_expands_shared_formulas() {
        let bytes = fixture();
        let mut model = load(&bytes);
        let package = Package::new(bytes.clone(), &model).unwrap();
        // 공유 수식의 기준 칸을 상수로 바꾸고, 새 칸을 더한다.
        model.set_user_input(0, 1, 2, "100".into()).unwrap();
        model.set_user_input(0, 6, 3, "=SUM(B1:B3)".into()).unwrap();
        model.evaluate();
        let saved = package.build(&model).unwrap();
        let sheet = part(&saved, &package.sheets[0]);
        assert!(sheet.contains(r#"<extLst><ext uri="keep-me"/></extLst>"#));
        assert!(
            sheet
                .contains(r#"<row r="4"><c r="A4" t="inlineStr"><is><t>그대로</t></is></c></row>"#)
        );
        assert!(sheet.contains(r#"ht="30" customHeight="1""#));
        assert!(sheet.contains(r#"<f>A2*2</f>"#) && sheet.contains(r#"<f>A3*2</f>"#));
        assert!(!sheet.contains(r#"t="shared""#));
        assert!(part(&saved, "xl/workbook.xml").contains("fullCalcOnLoad"));
        assert_eq!(part(&saved, "xl/media/unknown.bin"), "do not touch");

        let again = load(&saved);
        assert_eq!(again.get_formatted_cell_value(0, 6, 3).unwrap(), "110");
        assert_eq!(
            again.get_cell_formula(0, 3, 2).unwrap().as_deref(),
            Some("=A3*2")
        );
    }

    #[test]
    fn new_number_formats_survive() {
        let bytes = fixture();
        let mut model = load(&bytes);
        let package = Package::new(bytes, &model).unwrap();
        model.set_user_input(0, 7, 1, "2026-03-05".into()).unwrap();
        model.set_user_input(0, 7, 2, "15%".into()).unwrap();
        model.evaluate();
        let shown = |m: &Model, column| m.get_formatted_cell_value(0, 7, column).unwrap();
        let saved = load(&package.build(&model).unwrap());
        assert_eq!(shown(&saved, 1), shown(&model, 1));
        assert_eq!(shown(&saved, 2), "15%");
    }

    #[test]
    fn fill_colors_survive() {
        use ironcalc_base::expressions::types::Area;

        let bytes = fixture();
        let model = load(&bytes);
        let package = Package::new(bytes, &model).unwrap();
        let mut user = ironcalc_base::UserModel::from_model(model);
        // 내용이 있는 칸, 수식 칸, 빈 칸에 색을 칠한다.
        let area = Area {
            sheet: 0,
            row: 1,
            column: 1,
            width: 3,
            height: 8,
        };
        user.update_range_style(&area, "fill.color", "#FFC000")
            .unwrap();
        let saved = package.build(user.get_model()).unwrap();
        let color = |bytes: &[u8], row, column| {
            load(bytes)
                .get_style_for_cell(0, row, column)
                .unwrap()
                .fill
                .color
        };
        for (row, column) in [(1, 1), (2, 2), (4, 1), (8, 3)] {
            assert_eq!(color(&saved, row, column), Color::Rgb("#FFC000".into()));
        }
        assert_eq!(part(&saved, "xl/styles.xml").matches("FFFFC000").count(), 1);

        // 색을 지우고 다시 저장한다.
        let model = load(&saved);
        let package = Package::new(saved, &model).unwrap();
        let mut user = ironcalc_base::UserModel::from_model(model);
        user.update_range_style(&area, "fill.color", "").unwrap();
        let cleared = package.build(user.get_model()).unwrap();
        for (row, column) in [(1, 1), (2, 2), (8, 3)] {
            assert_eq!(color(&cleared, row, column), Color::None);
        }
    }

    #[test]
    fn cleared_cells_are_removed() {
        let bytes = fixture();
        let mut model = load(&bytes);
        let package = Package::new(bytes, &model).unwrap();
        model.set_user_input(0, 4, 1, String::new()).unwrap();
        model.evaluate();
        let saved = package.build(&model).unwrap();
        assert_eq!(load(&saved).get_formatted_cell_value(0, 4, 1).unwrap(), "");
    }
}
