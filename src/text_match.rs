//! 편집기 찾기와 폴더 검색이 함께 쓰는 문자열 찾기. 대소문자를 가리지 않는다.

use std::ops::Range;

/// needle이 나오는 모든 위치를 바이트 범위로 반환한다. 앞에서부터 겹치지 않게 찾는다.
pub fn find_all(haystack: &str, needle: &str) -> Vec<Range<usize>> {
    let needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut search_from = 0;
    for (start, _) in haystack.char_indices() {
        if start < search_from {
            continue;
        }
        if let Some(len) = match_len(&haystack[start..], &needle) {
            matches.push(start..start + len);
            search_from = start + len;
        }
    }
    matches
}

/// text가 needle로 시작하면 일치한 부분의 바이트 길이를 반환한다.
fn match_len(text: &str, needle: &[char]) -> Option<usize> {
    let mut remaining = needle.iter();
    for (offset, ch) in text.char_indices() {
        for lower in ch.to_lowercase() {
            if remaining.next() != Some(&lower) {
                return None;
            }
        }
        if remaining.len() == 0 {
            return Some(offset + ch.len_utf8());
        }
    }
    None
}

/// 바이트 위치를 글자(char) 위치로 바꾼다. 편집기 커서는 글자 단위다.
pub fn char_index(text: &str, byte_index: usize) -> usize {
    text[..byte_index].chars().count()
}

/// n번째 줄(1부터)이 시작하는 글자 위치. 줄 수보다 크면 글 끝.
pub fn line_start_char(text: &str, line: usize) -> usize {
    let mut chars = 0;
    for (index, content) in text.split('\n').enumerate() {
        if index + 1 >= line {
            break;
        }
        chars += content.chars().count() + 1;
    }
    chars.min(text.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_case_insensitively_without_overlap() {
        assert_eq!(find_all("Abc abc ABC", "abc"), vec![0..3, 4..7, 8..11]);
        assert_eq!(find_all("aaaa", "aa"), vec![0..2, 2..4]);
        assert_eq!(find_all("한글 테스트 한글", "한글"), vec![0..6, 17..23]);
        assert!(find_all("abc", "").is_empty());
    }

    #[test]
    fn converts_lines_to_char_positions() {
        let text = "가나\r\nabc\n끝";
        assert_eq!(line_start_char(text, 1), 0);
        assert_eq!(line_start_char(text, 2), 4);
        assert_eq!(line_start_char(text, 3), 8);
        assert_eq!(line_start_char(text, 99), 9);
        assert_eq!(char_index(text, 6), 2);
    }
}
