//! 칸에 입력 중인 글. 한글 IME의 조합 상태를 함께 관리한다.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub struct Edit {
    pub text: String,
    /// 커서의 바이트 위치.
    pub caret: usize,
    /// 조합 중인 부분.
    pub marked: Option<Range<usize>>,
}

pub fn utf16_offset(text: &str, offset: usize) -> usize {
    text[..offset].encode_utf16().count()
}

pub fn byte_offset(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units >= utf16 {
            return index;
        }
        units += ch.len_utf16();
    }
    text.len()
}

impl Edit {
    pub fn new(text: String) -> Self {
        Self {
            caret: text.len(),
            text,
            marked: None,
        }
    }

    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let start = byte_offset(&self.text, range.start);
        start..byte_offset(&self.text, range.end).max(start)
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        utf16_offset(&self.text, range.start)..utf16_offset(&self.text, range.end)
    }

    /// 입력이 바꿀 범위: 지정한 곳, 조합 중인 곳, 커서 순서로 고른다.
    fn target(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .or_else(|| self.marked.clone())
            .unwrap_or(self.caret..self.caret)
    }

    /// 확정된 글을 넣는다.
    pub fn insert(&mut self, range: Option<Range<usize>>, text: &str) {
        let range = self.target(range);
        self.caret = range.start + text.len();
        self.text.replace_range(range, text);
        self.marked = None;
    }

    /// 조합 중인 글을 넣는다. `selected`는 넣는 글 안의 UTF-16 위치다.
    pub fn compose(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
    ) {
        let range = self.target(range);
        let start = range.start;
        self.text.replace_range(range, text);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        self.caret = start + selected.map_or(text.len(), |s| byte_offset(text, s.end));
    }

    fn previous(&self) -> usize {
        self.text[..self.caret]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next(&self) -> usize {
        self.text[self.caret..]
            .graphemes(true)
            .next()
            .map_or(self.caret, |g| self.caret + g.len())
    }

    pub fn step(&mut self, forward: bool) {
        self.marked = None;
        self.caret = if forward {
            self.next()
        } else {
            self.previous()
        };
    }

    pub fn move_to_end(&mut self, end: bool) {
        self.marked = None;
        self.caret = if end { self.text.len() } else { 0 };
    }

    pub fn erase(&mut self, forward: bool) {
        let range = if forward {
            self.caret..self.next()
        } else {
            self.previous()..self.caret
        };
        self.caret = range.start;
        self.text.replace_range(range, "");
        self.marked = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hangul_composition() {
        let mut edit = Edit::default();
        edit.compose(None, "ㅎ", None);
        edit.compose(None, "하", None);
        edit.compose(None, "한", None);
        edit.insert(None, "한");
        edit.compose(None, "ㄱ", None);
        edit.compose(None, "글", None);
        assert_eq!(edit.text, "한글");
        assert_eq!(edit.marked, Some(3..6));
        assert_eq!(edit.range_to_utf16(&(3..6)), 1..2);
        edit.insert(None, "글");
        assert_eq!((edit.text.as_str(), edit.caret), ("한글", 6));
    }

    #[test]
    fn moves_and_erases_whole_characters() {
        let mut edit = Edit::new("가👨‍👩‍👧b".into());
        edit.step(false);
        edit.erase(false);
        assert_eq!(edit.text, "가b");
        edit.move_to_end(false);
        edit.erase(true);
        assert_eq!(edit.text, "b");
    }
}
