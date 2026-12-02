//! Windows の 8.3 短縮名。WinFsp のマーカーは短縮名で返るため比較に使う。

pub fn short_name(name: &str) -> String {
    let (stem, ext) = split_name(name);

    let base: String = sanitize(stem).chars().take(8).collect();
    let extension: String = sanitize(ext).chars().take(3).collect();

    if extension.is_empty() {
        base
    } else {
        format!("{base}.{extension}")
    }
}

fn split_name(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(0) | None => (name, ""),
        Some(i) => (&name[..i], &name[i + 1..]),
    }
}

fn sanitize(input: &str) -> String {
    input
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !c.is_control()
                && !matches!(c, '"' | '*' | '?' | '<' | '>' | '|' | ':' | '/' | '\\')
        })
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// マーカーがこの名前を指すか。切り詰められるため 3 文字以上の前方一致も見る。
pub fn marker_matches(marker: &str, name: &str) -> bool {
    if marker.is_empty() {
        return false;
    }
    if marker.eq_ignore_ascii_case(name) {
        return true;
    }
    if marker.eq_ignore_ascii_case(&short_name(name)) {
        return true;
    }
    if marker.chars().count() < 3 {
        return false;
    }
    let needle = marker.to_lowercase();
    if name.to_lowercase().starts_with(&needle) {
        return true;
    }
    short_name(name).to_lowercase().starts_with(&needle)
}

