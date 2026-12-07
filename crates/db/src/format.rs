use std::fmt::Write;

pub(crate) const BINARY_PREVIEW_BYTES: usize = 32;

pub fn compact_count(value: u64) -> String {
    const UNITS: [(f64, &str); 3] = [(1e9, "B"), (1e6, "M"), (1e3, "k")];
    for (scale, suffix) in UNITS {
        let scaled = value as f64 / scale;
        if scaled >= 1.0 {
            let text = if scaled >= 100.0 {
                format!("{scaled:.0}")
            } else {
                let rounded = format!("{scaled:.1}");
                rounded
                    .strip_suffix(".0")
                    .map_or(rounded.clone(), str::to_owned)
            };
            return format!("{text}{suffix}");
        }
    }
    value.to_string()
}

pub fn pretty_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["kB", "MB", "GB", "TB", "PB"];
    const LIMIT: u64 = 10 * 1024;
    if bytes < LIMIT {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= LIMIT as f64 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.0} {}", UNITS[unit])
}

pub(crate) fn printable_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    let printable = !text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
    printable.then_some(text)
}

pub(crate) fn binary_preview(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::from("<0 bytes>");
    }
    let shown = bytes.len().min(BINARY_PREVIEW_BYTES);
    let mut output = String::with_capacity(2 + shown * 2 + 20);
    output.push_str("0x");
    for byte in &bytes[..shown] {
        let _ = write!(output, "{byte:02x}");
    }
    if bytes.len() > shown {
        output.push('…');
    }
    let _ = write!(output, " ({} bytes)", bytes.len());
    output
}

pub(crate) fn bytes_display(bytes: &[u8]) -> String {
    printable_text(bytes)
        .filter(|text| !text.is_empty())
        .map_or_else(|| binary_preview(bytes), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_compacted_like_the_explorer_expects() {
        assert_eq!(compact_count(42), "42");
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(2_100), "2.1k");
        assert_eq!(compact_count(12_400), "12.4k");
        assert_eq!(compact_count(96_000), "96k");
        assert_eq!(compact_count(184_302), "184k");
        assert_eq!(compact_count(1_300_000), "1.3M");
        assert_eq!(compact_count(2_800_000_000), "2.8B");
    }

    #[test]
    fn sizes_follow_pg_size_pretty() {
        assert_eq!(pretty_size(8_192), "8192 bytes");
        assert_eq!(pretty_size(286_720), "280 kB");
        assert_eq!(pretty_size(52_428_800), "50 MB");
    }

    #[test]
    fn binary_values_render_as_text_or_a_bounded_preview() {
        assert_eq!(bytes_display(b"hello\n"), "hello\n");
        assert_eq!(bytes_display(&[0, 1, 255]), "0x0001ff (3 bytes)");
        let preview = bytes_display(&[7u8; 100]);
        assert!(preview.ends_with("… (100 bytes)"));
        assert!(preview.len() < 100);
        assert_eq!(bytes_display(&[]), "<0 bytes>");
    }
}
