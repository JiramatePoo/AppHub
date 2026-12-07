//! First table of a winget output, split into cells by the header's column positions (in display width).

use crate::text::{char_width, width};

/// Cells of the rows of the first table, one `Vec<String>` per row with one entry per requested column (empty when
/// the column is absent or the cell is blank). `None` when no table or not all `required` labels are in the header
/// (e.g. a localized Windows): callers then fall back to token parsing.
pub fn first_table(lines: &[String], labels: &[&str], required: usize) -> Option<Vec<Vec<String>>> {
    let dash = lines.iter().position(|l| is_dashes(l))?;
    let header = lines.get(dash.checked_sub(1)?)?;
    let mut starts: Vec<Option<usize>> = labels.iter().map(|l| label_pos(header, l)).collect();
    if starts.iter().take(required).any(Option::is_none) {
        return None;
    }
    // Columns must be in increasing order; anything else is not a table we understand.
    let present: Vec<usize> = starts.iter().flatten().copied().collect();
    if present.windows(2).any(|w| w[0] >= w[1]) {
        return None;
    }
    let mut rows = Vec::new();
    for l in &lines[dash + 1..] {
        if is_dashes(l) || l.trim().is_empty() {
            break; // second table ("require explicit targeting") or footer
        }
        rows.push(cells(l, &mut starts));
    }
    Some(rows)
}

fn is_dashes(l: &str) -> bool {
    let t = l.trim_end();
    t.len() >= 5 && t.chars().all(|c| c == '-')
}

/// Display column where `label` starts in the header (at a word boundary).
fn label_pos(header: &str, label: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = header[from..].find(label) {
        let at = from + i;
        let before_ok = at == 0 || header[..at].ends_with(' ');
        let after = &header[at + label.len()..];
        let after_ok = after.is_empty() || after.starts_with(' ');
        if before_ok && after_ok {
            return Some(width(&header[..at]));
        }
        from = at + label.len();
    }
    None
}

fn cells(line: &str, starts: &mut [Option<usize>]) -> Vec<String> {
    // Character-accurate split: walk the line once, tracking display position.
    let present: Vec<(usize, usize)> = starts
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.map(|s| (i, s)))
        .collect();
    let mut out = vec![String::new(); starts.len()];
    let mut pos = 0usize;
    for c in line.chars() {
        // A character belongs to the last column that starts at or before its position.
        let col = present.iter().rev().find(|(_, s)| *s <= pos).map(|(i, _)| *i);
        if let Some(i) = col {
            out[i].push(c);
        }
        pos += char_width(c);
    }
    out.iter_mut().for_each(|s| *s = s.trim().to_string());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn splits_by_header_positions_with_empty_cells() {
        let lines = l(&[
            "Name   Id      Version Source",
            "------------------------------",
            "A b    X.Y     1.0     winget",
            "C      Z.W             winget",
        ]);
        let t = first_table(&lines, &["Name", "Id", "Version", "Source"], 4).unwrap();
        assert_eq!(t[0], vec!["A b", "X.Y", "1.0", "winget"]);
        assert_eq!(t[1], vec!["C", "Z.W", "", "winget"]);
    }

    #[test]
    fn missing_header_label_means_none() {
        let lines = l(&["ชื่อ   รหัส", "----------", "a b"]);
        assert!(first_table(&lines, &["Name", "Id"], 2).is_none());
        assert!(first_table(&l(&["no table here"]), &["Name"], 1).is_none());
    }

    #[test]
    fn label_must_be_a_whole_word() {
        assert_eq!(label_pos("Name   Pinned version Pin type", "Pin type"), Some(22));
        assert_eq!(label_pos("Version Available", "Version"), Some(0));
        assert_eq!(label_pos("Versions", "Version"), None);
    }
}
