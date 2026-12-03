//! YAML as the app writes it. serde_yaml_ng (libyaml) puts a list under a key at the key's own
//! depth; this writes it two spaces in, as people do. Either style reads back the same.

use serde::Serialize;

const STEP: usize = 2;

pub fn to_string<T: Serialize + ?Sized>(value: &T) -> Result<String, serde_yaml_ng::Error> {
    serde_yaml_ng::to_string(value).map(|t| indent_lists(&t))
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_item(rest: &str) -> bool {
    rest == "-" || rest.starts_with("- ")
}

/// Whether a line starts a block scalar (`key: |`, `- >-`), whose lines are text.
fn opens_text(rest: &str) -> bool {
    let body = rest.trim_end();
    let Some(at) = body.rfind(['|', '>']) else { return false };
    let (head, tail) = body.split_at(at);
    tail[1..].chars().all(|c| matches!(c, '-' | '+' | '0'..='9')) && (head.ends_with(": ") || head.ends_with("- ") || head.is_empty())
}

/// Move every list that libyaml left at its key's depth two spaces in, with all it holds.
pub fn indent_lists(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut lists: Vec<usize> = Vec::new();
    let mut text_under: Option<usize> = None;
    let mut last: Option<(usize, bool)> = None;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        if body.trim().is_empty() {
            out.push_str(line);
            continue;
        }
        let ind = indent_of(body);
        let rest = &body[ind..];
        if let Some(t) = text_under {
            if ind > t {
                out.push_str(&" ".repeat(lists.len() * STEP));
                out.push_str(line);
                continue;
            }
            text_under = None;
        }
        while let Some(&d) = lists.last() {
            if ind > d || (ind == d && is_item(rest)) {
                break;
            }
            lists.pop();
        }
        if is_item(rest) && last.is_some_and(|(i, item)| i == ind && !item) && lists.last() != Some(&ind) {
            lists.push(ind);
        }
        out.push_str(&" ".repeat(lists.len() * STEP));
        out.push_str(line);
        if opens_text(rest) {
            text_under = Some(ind);
        }
        last = Some((ind, is_item(rest)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::indent_lists;

    #[test]
    fn lists_sit_under_their_keys() {
        let flat = "name: Song\ntracks:\n- name: Drums\n  items:\n  - at: 0\n    notes:\n    - 60\n    - 62\n  volume: 0\n- name: Bass\nlooping: true\n";
        let want = "name: Song\ntracks:\n  - name: Drums\n    items:\n      - at: 0\n        notes:\n          - 60\n          - 62\n    volume: 0\n  - name: Bass\nlooping: true\n";
        assert_eq!(indent_lists(flat), want);
    }

    #[test]
    fn text_blocks_move_with_their_list_and_keep_their_dashes() {
        let flat = "xs:\n- note: |\n    - not an item\n    x: y\n- b\nafter: 1\n";
        let want = "xs:\n  - note: |\n      - not an item\n      x: y\n  - b\nafter: 1\n";
        assert_eq!(indent_lists(flat), want);
    }

    #[test]
    fn tagged_lists_and_nested_lists() {
        let flat = "a: !tag\n- - 1\n  - 2\n- 3\n";
        let want = "a: !tag\n  - - 1\n    - 2\n  - 3\n";
        assert_eq!(indent_lists(flat), want);
    }

    #[test]
    fn indented_output_reads_back_the_same() {
        let v: serde_yaml_ng::Value = serde_yaml_ng::from_str("a:\n- b: [1, 2]\n  c:\n  - |\n    text\n    - here\n- d\ne: !x\n  f: 1\n").unwrap();
        let text = super::to_string(&v).unwrap();
        assert_eq!(serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&text).unwrap(), v, "{text}");
    }
}
