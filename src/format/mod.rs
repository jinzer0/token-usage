pub mod json;
pub mod plain;

// Keep locally supplied titles on one terminal row. JSON retains the raw text.
pub(crate) fn single_line(value: &str) -> String {
    value
        .split(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
