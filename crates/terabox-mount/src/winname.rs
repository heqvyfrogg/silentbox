//! Windows の 8.3 短縮名を生成する。
//! WinFsp のディレクトリマーカーは短縮名で返るため、比較に使う。

/// ベース名 8 文字・拡張子 3 文字の 8.3 短縮名を作る。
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

/// 名前を「最後の `.` より前」と「後ろ」に分ける（先頭 `.` は拡張子なし）。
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

/// マーカーがこの名前を指すか（フル名・8.3 短縮名・3 文字以上の前方一致）。
/// WinFsp はバッファの都合でマーカーを切り詰めるため、前方一致が要る。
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

