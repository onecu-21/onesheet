//! 저장할 서식의 번호 찾기. 원본에 없는 표시 형식과 채우기 색은 `styles.xml`에 덧붙인다.

use ironcalc_base::types::{Color, Style};

use super::{child, elements, escape, parse};

/// Excel에 내장된 표시 형식 번호.
const BUILTIN: [(&str, u32); 7] = [
    ("general", 0),
    ("0", 1),
    ("0.00", 2),
    ("#,##0", 3),
    ("#,##0.00", 4),
    ("0%", 9),
    ("0.00%", 10),
];

pub struct Styles {
    /// 원본에서 쓰이는 서식과 그 번호.
    known: Vec<(Style, usize)>,
    /// 고친 `styles.xml`. 더한 것이 없으면 `None`.
    pub changed: Option<String>,
    original: String,
}

impl Styles {
    pub fn new(original: String, known: Vec<(Style, usize)>) -> Self {
        Self {
            known,
            changed: None,
            original,
        }
    }

    fn find(&self, style: &Style) -> Option<usize> {
        self.known.iter().find(|(s, _)| s == style).map(|k| k.1)
    }

    /// `style`에 해당하는 번호. 표시 형식이나 채우기만 다른 서식은 새로 만든다.
    pub fn index(&mut self, style: &Style) -> Result<Option<usize>, String> {
        if let Some(index) = self.find(style) {
            return Ok(Some(index));
        }
        // 달라진 것이 적은 서식을 바탕으로 삼는다.
        let base = self
            .known
            .iter()
            .filter(|(s, _)| {
                let mut changed = s.clone();
                changed.num_fmt.clone_from(&style.num_fmt);
                changed.fill.clone_from(&style.fill);
                changed == *style
            })
            .min_by_key(|(s, _)| {
                u8::from(s.num_fmt != style.num_fmt) + u8::from(s.fill != style.fill)
            });
        let Some((base_style, base)) = base else {
            return Ok(None);
        };
        let format = (base_style.num_fmt != style.num_fmt).then_some(style.num_fmt.as_str());
        let fill = (base_style.fill != style.fill).then_some(&style.fill.color);
        let index = self.add(*base, format, fill)?;
        self.known.push((style.clone(), index));
        Ok(Some(index))
    }

    /// `base` 서식을 베껴 주어진 것만 바꾼 서식을 더한다.
    fn add(
        &mut self,
        base: usize,
        format: Option<&str>,
        fill: Option<&Color>,
    ) -> Result<usize, String> {
        let mut xml = self.changed.take().unwrap_or_else(|| self.original.clone());
        let mut replaced = Vec::new();
        if let Some(format) = format {
            let id = format_id(&mut xml, format)?;
            replaced.push(("numFmtId", "applyNumberFormat", id));
        }
        if let Some(color) = fill {
            let id = fill_id(&mut xml, color)?;
            replaced.push(("fillId", "applyFill", id));
        }
        let document = parse(&xml)?;
        let list = child(document.root_element(), "cellXfs").ok_or("서식 목록이 없습니다")?;
        let formats: Vec<_> = elements(list).collect();
        let source = formats.get(base).ok_or("서식 번호가 잘못되었습니다")?;
        // 속성을 바꾸고 안의 요소(맞춤 등)는 그대로 둔다.
        let raw = &xml[source.range()];
        let name = raw[1..]
            .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .next()
            .unwrap_or("xf");
        let mut element = format!("<{name}");
        for (id, apply, value) in &replaced {
            element.push_str(&format!(r#" {id}="{value}" {apply}="1""#));
        }
        for attribute in source.attributes().filter(|a| {
            !replaced
                .iter()
                .any(|(id, apply, _)| a.name() == *id || a.name() == *apply)
        }) {
            element.push(' ');
            element.push_str(&xml[attribute.range()]);
        }
        match source.first_child() {
            Some(first) => {
                element.push('>');
                let end = source
                    .last_child()
                    .map_or(first.range().end, |l| l.range().end);
                element.push_str(&xml[first.range().start..end]);
                element.push_str(&format!("</{name}>"));
            }
            None => element.push_str("/>"),
        }
        let index = formats.len();
        let end = formats
            .last()
            .map(|f| f.range().end)
            .ok_or("서식이 없습니다")?;
        let count = list
            .attributes()
            .find(|a| a.name() == "count")
            .map(|a| a.range());
        xml.insert_str(end, &element);
        // 개수는 목록의 앞에 있어 위치가 변하지 않는다.
        if let Some(range) = count {
            xml.replace_range(range, &format!(r#"count="{}""#, index + 1));
        }
        self.changed = Some(xml);
        Ok(index)
    }
}

/// 단색 채우기의 번호. 없으면 `fills`에 더한다.
fn fill_id(xml: &mut String, color: &Color) -> Result<u32, String> {
    let foreground = match color {
        // 0번은 언제나 채우기 없음이다.
        Color::None => return Ok(0),
        Color::Rgb(rgb) => format!(r#"rgb="FF{}""#, escape(rgb.trim_start_matches('#'))),
        Color::Theme(index, tint) => format!(r#"theme="{index}" tint="{tint}""#),
    };
    let element = format!(
        r#"<fill><patternFill patternType="solid"><fgColor {foreground}/><bgColor indexed="64"/></patternFill></fill>"#
    );
    let document = parse(xml)?;
    let list = child(document.root_element(), "fills").ok_or("채우기 목록이 없습니다")?;
    let items: Vec<_> = elements(list).collect();
    if let Some(found) = items.iter().position(|f| xml[f.range()] == element) {
        return Ok(found as u32);
    }
    let end = items
        .last()
        .map(|f| f.range().end)
        .ok_or("채우기가 없습니다")?;
    let count = list
        .attributes()
        .find(|a| a.name() == "count")
        .map(|a| a.range());
    let id = items.len();
    xml.insert_str(end, &element);
    if let Some(range) = count {
        xml.replace_range(range, &format!(r#"count="{}""#, id + 1));
    }
    Ok(id as u32)
}

/// 표시 형식의 번호. 없으면 `numFmts`에 더한다.
fn format_id(xml: &mut String, format: &str) -> Result<u32, String> {
    if let Some(&(_, id)) = BUILTIN.iter().find(|(code, _)| *code == format) {
        return Ok(id);
    }
    let document = parse(xml)?;
    let root = document.root_element();
    let list = child(root, "numFmts");
    let mut largest = 163;
    for item in list.into_iter().flat_map(elements) {
        let id: u32 = item
            .attribute("numFmtId")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if item.attribute("formatCode") == Some(format) {
            return Ok(id);
        }
        largest = largest.max(id);
    }
    let id = largest + 1;
    let element = format!(
        r#"<numFmt numFmtId="{id}" formatCode="{}"/>"#,
        escape(format)
    );
    match list {
        Some(list) => {
            let items: Vec<_> = elements(list).collect();
            let count = list
                .attributes()
                .find(|a| a.name() == "count")
                .map(|a| a.range());
            let total = items.len() + 1;
            match items.last() {
                Some(last) => {
                    let at = last.range().end;
                    xml.insert_str(at, &element);
                    if let Some(range) = count {
                        xml.replace_range(range, &format!(r#"count="{total}""#));
                    }
                }
                None => {
                    let range = list.range();
                    xml.replace_range(range, &format!(r#"<numFmts count="1">{element}</numFmts>"#));
                }
            }
        }
        // `numFmts`는 `styleSheet`의 첫 요소다.
        None => {
            let at = elements(root)
                .next()
                .map(|n| n.range().start)
                .ok_or("서식 파일이 비어 있습니다")?;
            xml.insert_str(at, &format!(r#"<numFmts count="1">{element}</numFmts>"#));
        }
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_a_number_format_once() {
        let xml = concat!(
            r#"<styleSheet xmlns="x"><fonts count="1"><font/></fonts>"#,
            r#"<cellXfs count="1"><xf numFmtId="0" fontId="0"><alignment wrapText="1"/></xf></cellXfs>"#,
            "</styleSheet>"
        );
        let mut styles = Styles::new(xml.into(), vec![(Style::default(), 0)]);
        let date = Style {
            num_fmt: "yyyy-mm-dd".into(),
            ..Style::default()
        };
        assert_eq!(styles.index(&date).unwrap(), Some(1));
        assert_eq!(styles.index(&date).unwrap(), Some(1));
        let percent = Style {
            num_fmt: "0%".into(),
            ..Style::default()
        };
        assert_eq!(styles.index(&percent).unwrap(), Some(2));
        let result = styles.changed.unwrap();
        assert!(result.contains(
            r#"<numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts><fonts"#
        ));
        assert!(result.contains(r#"<cellXfs count="3">"#));
        assert!(result.contains(
            r#"<xf numFmtId="164" applyNumberFormat="1" fontId="0"><alignment wrapText="1"/></xf>"#
        ));
        assert!(result.contains(r#"numFmtId="9""#));
    }
}
