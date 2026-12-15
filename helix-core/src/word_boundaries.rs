use icu_segmenter::{options::WordBreakInvariantOptions, WordSegmenter, WordSegmenterBorrowed};
use ropey::RopeSlice;

use crate::chars::char_is_word;

struct SegmentCache {
    start: usize,
    end: usize,
    boundaries: Vec<usize>,
}

pub(crate) struct DictionaryWordBoundaries<'a> {
    slice: RopeSlice<'a>,
    cache: Option<SegmentCache>,
}

impl<'a> DictionaryWordBoundaries<'a> {
    pub(crate) fn new(slice: RopeSlice<'a>) -> Self {
        Self { slice, cache: None }
    }

    pub(crate) fn is_boundary(&mut self, pos: usize) -> bool {
        if pos == 0 || pos >= self.slice.len_chars() {
            return false;
        }

        let (left, right) = (self.slice.char(pos - 1), self.slice.char(pos));
        if !char_is_word(left) || !char_is_word(right) || (!is_han(left) && !is_han(right)) {
            return false;
        }

        if self
            .cache
            .as_ref()
            .is_none_or(|cache| pos <= cache.start || pos >= cache.end)
        {
            self.cache = Some(self.segment_run(pos));
        }

        self.cache
            .as_ref()
            .is_some_and(|cache| cache.boundaries.binary_search(&pos).is_ok())
    }

    fn segment_run(&self, pos: usize) -> SegmentCache {
        let mut start = pos;
        while start > 0 && char_is_word(self.slice.char(start - 1)) {
            start -= 1;
        }

        let mut end = pos;
        while end < self.slice.len_chars() && char_is_word(self.slice.char(end)) {
            end += 1;
        }

        let text = self.slice.slice(start..end).to_string();
        if !text.chars().any(is_han) {
            return SegmentCache {
                start,
                end,
                boundaries: Vec::new(),
            };
        }

        let segmenter: WordSegmenterBorrowed<'static> =
            WordSegmenter::new_dictionary(WordBreakInvariantOptions::default());
        let mut byte_offsets: Vec<usize> = text.char_indices().map(|(offset, _)| offset).collect();
        byte_offsets.push(text.len());

        let boundaries = segmenter
            .segment_str(&text)
            .filter_map(|offset| byte_offsets.binary_search(&offset).ok())
            .map(|offset| start + offset)
            .filter(|&boundary| {
                boundary > start
                    && boundary < end
                    && (is_han(self.slice.char(boundary - 1)) || is_han(self.slice.char(boundary)))
            })
            .collect();

        SegmentCache {
            start,
            end,
            boundaries,
        }
    }
}

fn is_han(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4dbf
            | 0x4e00..=0x9fff
            | 0xf900..=0xfaff
            | 0x20000..=0x3ffff
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ropey::Rope;

    #[test]
    fn dictionary_boundaries_split_chinese_words() {
        let text = Rope::from("中文分词需要词典");
        let slice = text.slice(..);
        let mut boundaries = DictionaryWordBoundaries::new(slice);

        let split_positions: Vec<_> = (1..slice.len_chars())
            .filter(|&pos| boundaries.is_boundary(pos))
            .collect();

        assert!(split_positions.iter().any(|&pos| pos == 2));
        assert!(split_positions.iter().any(|&pos| pos == 6));
    }

    #[test]
    fn dictionary_boundaries_do_not_split_english_words() {
        let text = Rope::from("中文editor词典");
        let slice = text.slice(..);
        let mut boundaries = DictionaryWordBoundaries::new(slice);

        for pos in 3..8 {
            assert!(!boundaries.is_boundary(pos), "unexpected split at {pos}");
        }
    }
}
