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

        let run = self.slice.slice(start..end);
        let text = run.to_string();
        if !text.chars().any(is_han) {
            return SegmentCache {
                start,
                end,
                boundaries: Vec::new(),
            };
        }

        let segmenter: WordSegmenterBorrowed<'static> =
            WordSegmenter::new_dictionary(WordBreakInvariantOptions::default());

        let boundaries = segmenter
            .segment_str(&text)
            .map(|offset| start + run.byte_to_char(offset))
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
    use crate::graphemes::ensure_grapheme_boundary_next;
    use crate::movement::{move_next_word_end, move_next_word_start, move_prev_word_start};
    use crate::textobject::{textobject_word, TextObject};
    use crate::Range;
    use ropey::Rope;

    fn dictionary_boundaries(slice: RopeSlice) -> Vec<usize> {
        let mut boundaries = DictionaryWordBoundaries::new(slice);
        let mut positions = vec![0];
        positions.extend((1..slice.len_chars()).filter(|&pos| boundaries.is_boundary(pos)));
        positions.push(slice.len_chars());
        positions
    }

    #[test]
    fn dictionary_boundaries_split_chinese_words() {
        let text = Rope::from("中文分词需要词典");
        let slice = text.slice(..);
        let mut boundaries = DictionaryWordBoundaries::new(slice);

        let split_positions: Vec<_> = (1..slice.len_chars())
            .filter(|&pos| boundaries.is_boundary(pos))
            .collect();

        assert_eq!(split_positions, [2, 4, 6]);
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

    #[test]
    fn word_operations_agree_on_dictionary_boundaries() {
        let text = Rope::from("中文分词需要词典");
        let slice = text.slice(..);
        let boundaries = dictionary_boundaries(slice);

        for pair in boundaries.windows(2) {
            let (start, end) = (pair[0], pair[1]);

            assert_eq!(
                move_next_word_start(slice, Range::point(start), 1).head,
                end
            );
            assert_eq!(move_next_word_end(slice, Range::point(start), 1).head, end);
            assert_eq!(
                move_prev_word_start(slice, Range::point(end), 1).head,
                start
            );

            let object = textobject_word(
                slice,
                Range::point(start + (end - start) / 2),
                TextObject::Inside,
                1,
                false,
            );
            assert_eq!(object, Range::new(start, end));
        }
    }

    #[test]
    fn repeated_word_moves_match_counted_moves() {
        let text = Rope::from("中文分词需要词典");
        let slice = text.slice(..);

        for count in 1..=5 {
            let mut stepped = Range::point(0);
            for _ in 0..count {
                stepped = move_next_word_start(slice, stepped, 1);
            }
            assert_eq!(move_next_word_start(slice, Range::point(0), count), stepped);

            let end = slice.len_chars();
            let mut stepped = Range::point(end);
            for _ in 0..count {
                stepped = move_prev_word_start(slice, stepped, 1);
            }
            assert_eq!(
                move_prev_word_start(slice, Range::point(end), count),
                stepped
            );
        }
    }

    #[test]
    fn mixed_script_word_operations_agree_on_boundaries() {
        let text = Rope::from("中文editor词典");
        let slice = text.slice(..);
        let boundaries = dictionary_boundaries(slice);
        assert_eq!(boundaries, [0, 2, 8, 10]);

        let object = textobject_word(slice, Range::point(4), TextObject::Inside, 1, false);
        assert_eq!(object, Range::new(2, 8));
        assert_eq!(move_next_word_start(slice, Range::point(2), 1).head, 8);
        assert_eq!(move_prev_word_start(slice, Range::point(8), 1).head, 2);
    }

    #[test]
    fn punctuation_preserves_counting_semantics() {
        let text = Rope::from("中文，分词需要词典");
        let slice = text.slice(..);

        for count in 1..=5 {
            let mut stepped = Range::point(0);
            for _ in 0..count {
                stepped = move_next_word_start(slice, stepped, 1);
            }
            assert_eq!(move_next_word_start(slice, Range::point(0), count), stepped);
        }
    }

    #[test]
    fn dictionary_boundaries_stay_on_grapheme_boundaries() {
        let text = Rope::from("中文分词\u{0301}需要词典");
        let slice = text.slice(..);
        let boundaries = dictionary_boundaries(slice);
        assert!(boundaries.len() > 2);

        for boundary in boundaries {
            assert_eq!(
                ensure_grapheme_boundary_next(slice, boundary),
                boundary,
                "dictionary boundary split a grapheme at {boundary}"
            );
        }
    }
}
