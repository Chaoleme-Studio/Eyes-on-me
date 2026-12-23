/// Neutralizes spreadsheet formula injection (`=`, `+`, `-`, `@`, `\t`, `\r`)
/// by prefixing dangerous leading characters with a single quote.
pub fn neutralize_csv_cell(value: &str) -> String {
    let trimmed = value.trim_start_matches(' ');
    let dangerous = trimmed
        .chars()
        .next()
        .is_some_and(|ch| matches!(ch, '=' | '+' | '-' | '@' | '\t' | '\r'));
    if dangerous {
        format!("'{value}")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::neutralize_csv_cell;

    #[test]
    fn prefixes_formula_triggers() {
        assert_eq!(neutralize_csv_cell("=CMD()"), "'=CMD()");
        assert_eq!(neutralize_csv_cell("+1+1"), "'+1+1");
        assert_eq!(neutralize_csv_cell("-2"), "'-2");
        assert_eq!(neutralize_csv_cell("@SUM(A1)"), "'@SUM(A1)");
        assert_eq!(neutralize_csv_cell("  =A1"), "'  =A1");
        assert_eq!(neutralize_csv_cell("normal text"), "normal text");
    }
}
