//! スライダー Captcha の画像から穴の位置を求め、`checkslide` でチケットを受け取る。

use crate::error::TbxError;

pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[u8; 3]>,
    /// JPEG にはアルファがないので全画素 true。
    pub opaque: Vec<bool>,
}

impl Image {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        self.pixels[y * self.width + x]
    }
}

/// data URI（`data:image/png;base64,...`）を復号する。
pub fn decode_data_uri(data_uri: &str) -> Result<Image, TbxError> {
    let (mime, b64) = split_data_uri(data_uri)?;
    let bytes = base64_decode(b64)?;
    match mime {
        "image/png" => decode_png(&bytes),
        "image/jpeg" | "image/jpg" => decode_jpeg(&bytes),
        other => Err(TbxError::Other(format!(
            "対応していない画像形式です: {other}"
        ))),
    }
}

fn split_data_uri(data_uri: &str) -> Result<(&str, &str), TbxError> {
    let rest = data_uri
        .strip_prefix("data:")
        .ok_or_else(|| TbxError::Other("data URI ではありません".into()))?;
    let comma = rest
        .find(',')
        .ok_or_else(|| TbxError::Other("data URI にカンマがありません".into()))?;
    let meta = &rest[..comma];
    let body = &rest[comma + 1..];
    if !meta.contains("base64") {
        return Err(TbxError::Other("data URI が base64 ではありません".into()));
    }
    let mime = meta.split(';').next().unwrap_or("");
    Ok((mime, body))
}

fn base64_decode(input: &str) -> Result<Vec<u8>, TbxError> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(input.trim())
        .map_err(|e| TbxError::Other(format!("base64 を復号できません: {e}")))
}

fn decode_png(bytes: &[u8]) -> Result<Image, TbxError> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .map_err(|e| TbxError::Other(format!("PNG を読めません: {e}")))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| TbxError::Other("PNG の出力サイズが分かりません".into()))?;
    let mut buffer = vec![0u8; size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|e| TbxError::Other(format!("PNG の画素を読めません: {e}")))?;
    let (w, h) = (info.width as usize, info.height as usize);
    let line = info.line_size;
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => {
            return Err(TbxError::Other(format!(
                "PNG の色形式に対応していません: {other:?}"
            )))
        }
    };
    let mut pixels = Vec::with_capacity(w * h);
    let mut opaque = Vec::with_capacity(w * h);
    for y in 0..h {
        let start = y * line;
        for x in 0..w {
            let px = &buffer[start + x * channels..start + (x + 1) * channels];
            let (r, g, b, a) = match channels {
                1 => (px[0], px[0], px[0], 255),
                2 => (px[0], px[0], px[0], px[1]),
                3 => (px[0], px[1], px[2], 255),
                _ => (px[0], px[1], px[2], px[3]),
            };
            pixels.push([r, g, b]);
            opaque.push(a >= 160);
        }
    }
    Ok(Image {
        width: w,
        height: h,
        pixels,
        opaque,
    })
}

fn decode_jpeg(bytes: &[u8]) -> Result<Image, TbxError> {
    let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
    let pixels = decoder
        .decode()
        .map_err(|e| TbxError::Other(format!("JPEG を復号できません: {e}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| TbxError::Other("JPEG の情報を取得できません".into()))?;
    let (w, h) = (info.width as usize, info.height as usize);
    if pixels.len() < w * h * 3 {
        return Err(TbxError::Other("JPEG の画素数が寸法と一致しません".into()));
    }
    let mut out = Vec::with_capacity(w * h);
    for i in 0..w * h {
        out.push([pixels[i * 3], pixels[i * 3 + 1], pixels[i * 3 + 2]]);
    }
    Ok(Image {
        width: w,
        height: h,
        pixels: out,
        opaque: vec![true; w * h],
    })
}


/// 全位置で IoU が最も高い 1 点を返す（置き場所の除外なし）。
pub fn locate_hole(master: &Image, tile: &Image) -> Result<(usize, usize, f64), TbxError> {
    let (mw, mh) = (master.width, master.height);
    let (tw, th) = (tile.width, tile.height);
    if tw > mw || th > mh {
        return Err(TbxError::Other(
            "tile が master より大きいため位置を求められません".into(),
        ));
    }
    let (sat_thr, lum_thr) = hole_thresholds(master);
    let mut hole = vec![false; mw * mh];
    for y in 0..mh {
        for x in 0..mw {
            hole[y * mw + x] = is_hole_color(master.at(x, y), sat_thr, lum_thr);
        }
    }
    let tile_px: usize = tile.opaque.iter().filter(|&&v| v).count();
    if tile_px == 0 {
        return Err(TbxError::Other("tile に不透明画素がありません".into()));
    }
    let mut best = (0usize, 0usize, f64::MIN);
    for dy in 0..=(mh - th) {
        for dx in 0..=(mw - tw) {
            let mut inter = 0usize;
            let mut hole_in_window = 0usize;
            for y in 0..th {
                let hrow = (dy + y) * mw + dx;
                for x in 0..tw {
                    if hole[hrow + x] {
                        hole_in_window += 1;
                        if tile.opaque[y * tw + x] {
                            inter += 1;
                        }
                    }
                }
            }
            let union = tile_px + hole_in_window - inter;
            if union == 0 {
                continue;
            }
            let iou = inter as f64 / union as f64;
            if iou > best.2 {
                best = (dx, dy, iou);
            }
        }
    }
    Ok(best)
}
/// 輝度だけで切ると写真の暗部（青い影や黒い物体）を穴と誤認するので、彩度の低さを主な手がかりにする。
fn is_hole_color(px: [u8; 3], sat_threshold: i32, lum_threshold: i32) -> bool {
    let r = px[0] as i32;
    let g = px[1] as i32;
    let b = px[2] as i32;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let sat = max - min;
    let lum = (299 * r + 587 * g + 114 * b) / 1000;
    sat <= sat_threshold && lum <= lum_threshold
}

/// 閾値は固定せず、master 全体の彩度・輝度の下位 5% 点から決める（画像ごとに色づかいが変わるため）。
fn hole_thresholds(master: &Image) -> (i32, i32) {
    let mut hist = [0u32; 256];
    let mut lum_hist = [0u32; 256];
    for y in 0..master.height {
        for x in 0..master.width {
            let px = master.at(x, y);
            let r = px[0] as i32;
            let g = px[1] as i32;
            let b = px[2] as i32;
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            hist[(max - min) as usize] += 1;
            lum_hist[((299 * r + 587 * g + 114 * b) / 1000) as usize] += 1;
        }
    }
    let total: u32 = master.width as u32 * master.height as u32;
    let pick = |h: &[u32; 256]| -> i32 {
        let mut acc = 0u32;
        for (i, &c) in h.iter().enumerate() {
            acc += c;
            if acc * 100 >= total * 5 {
                return i as i32;
            }
        }
        255
    };
    // 輝度は下位 5% より少し広めに取る（穴の縁が明るい場合に備える）。
    let sat = pick(&hist) + 20;
    let lum = pick(&lum_hist) + 10;
    (sat, lum.min(255))
}

/// tile を `scale` 倍に拡大した作業用マスク。
struct ScaledTile {
    width: usize,
    height: usize,
    samples: Vec<(usize, usize)>,
    lums: Vec<f64>,
    mean: f64,
    var: f64,
}

impl ScaledTile {
    fn build(tile: &Image, scale: f64) -> Result<Self, TbxError> {
        let width = ((tile.width as f64 * scale).round() as usize).max(1);
        let height = ((tile.height as f64 * scale).round() as usize).max(1);
        let stride = if width >= 40 && height >= 40 { 2 } else { 1 };
        let mut samples = Vec::new();
        let mut lums = Vec::new();
        for y in (0..height).step_by(stride) {
            for x in (0..width).step_by(stride) {
                let sx = ((x as f64 / scale) as usize).min(tile.width - 1);
                let sy = ((y as f64 / scale) as usize).min(tile.height - 1);
                if !tile.opaque[sy * tile.width + sx] {
                    continue;
                }
                let px = tile.at(sx, sy);
                samples.push((x, y));
                lums.push(luminance(px));
            }
        }
        if samples.is_empty() {
            return Err(TbxError::Other("tile に不透明画素がありません".into()));
        }
        let n = lums.len() as f64;
        let mean = lums.iter().sum::<f64>() / n;
        let var = lums.iter().map(|v| v * v).sum::<f64>() - n * mean * mean;
        Ok(Self {
            width,
            height,
            samples,
            lums,
            mean,
            var,
        })
    }
}

fn luminance(px: [u8; 3]) -> f64 {
    (299.0 * px[0] as f64 + 587.0 * px[1] as f64 + 114.0 * px[2] as f64) / 1000.0
}

/// 指定位置でのマスク付き NCC。
fn ncc_at(master_lum: &[f64], mw: usize, t: &ScaledTile, dx: usize, dy: usize) -> Option<f64> {
    let n = t.samples.len() as f64;
    let mut m_sum = 0.0;
    let mut m_sq = 0.0;
    let mut cross = 0.0;
    for (i, &(x, y)) in t.samples.iter().enumerate() {
        let m = master_lum[(dy + y) * mw + dx + x];
        m_sum += m;
        m_sq += m * m;
        cross += m * t.lums[i];
    }
    let m_mean = m_sum / n;
    let m_var = m_sq - n * m_mean * m_mean;
    if m_var <= 0.0 || t.var <= 0.0 {
        return None;
    }
    Some((cross - n * m_mean * t.mean) / (m_var.sqrt() * t.var.sqrt()))
}

/// 正規化相互相関で穴の候補を返す（`(x, y, ncc)`、位置は穴の左上の master 座標）。
///
/// `scale` は穴の枠が tile より大きい場合に備える。
pub fn ncc_candidates(
    master: &Image,
    tile: &Image,
    scale: f64,
    limit: usize,
) -> Result<Vec<(usize, usize, f64)>, TbxError> {
    let (mw, mh) = (master.width, master.height);
    let t = ScaledTile::build(tile, scale)?;
    if t.width > mw || t.height > mh {
        return Err(TbxError::Other(
            "tile が master より大きいため位置を求められません".into(),
        ));
    }
    let master_lum: Vec<f64> = master.pixels.iter().map(|&p| luminance(p)).collect();
    let max_dx = mw - t.width;
    let max_dy = mh - t.height;

    // 粗く 2px 刻みで探し、最良の周辺を 1px で詰める（全 1px 走査は遅い）。
    let mut coarse: Vec<(usize, usize, f64)> = Vec::new();
    for dy in (0..=max_dy).step_by(2) {
        for dx in (0..=max_dx).step_by(2) {
            if let Some(s) = ncc_at(&master_lum, mw, &t, dx, dy) {
                coarse.push((dx, dy, s));
            }
        }
    }
    coarse.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

    let mut out: Vec<(usize, usize, f64)> = Vec::new();
    let radius = (t.width.max(t.height) as f64 * 0.5).max(8.0);
    for &(bx, by, _) in coarse.iter().take(8) {
        let mut best = (bx, by, f64::MIN);
        for dy in by.saturating_sub(2)..=(by + 2).min(max_dy) {
            for dx in bx.saturating_sub(2)..=(bx + 2).min(max_dx) {
                if let Some(s) = ncc_at(&master_lum, mw, &t, dx, dy) {
                    if s > best.2 {
                        best = (dx, dy, s);
                    }
                }
            }
        }
        if out.iter().any(|&(ox, oy, _)| {
            (best.0 as f64 - ox as f64).abs() <= radius
                && (best.1 as f64 - oy as f64).abs() <= radius
        }) {
            continue;
        }
        out.push(best);
        if out.len() >= limit {
            break;
        }
    }
    if out.is_empty() {
        return Err(TbxError::Other("NCC の候補が見つかりません".into()));
    }
    Ok(out)
}

/// IoU・重み付きスコア・NCC の 3 系統を統合した候補を返す（`live_ticket_for` の本体）。
pub fn merged_candidates(
    master: &Image,
    tile: &Image,
    tile_x: i64,
    tile_y: i64,
    per_source: usize,
) -> Result<Vec<(i64, i64, f64)>, TbxError> {
    // 同じ形の枠が盤面に 2 つ出るので、枠内の数 px 違いで試行を消費しないよう近接候補を 1 つにまとめる。
    let radius = (tile.width.max(tile.height) as f64 * 0.7).max(16.0);
    let mut out: Vec<(i64, i64, f64)> = Vec::new();
    let push = |dx: i64, dy: i64, score: f64, out: &mut Vec<(i64, i64, f64)>| {
        if out.iter().any(|&(ox, oy, _)| {
            (dx as f64 - ox as f64).abs() <= radius && (dy as f64 - oy as f64).abs() <= radius
        }) {
            return;
        }
        out.push((dx, dy, score));
    };
    // 順位付けが外れたときに別の見方で拾えるよう 3 系統を混ぜる。
    if let Ok(list) = ranked_by_ncc(master, tile, tile_x, tile_y, per_source * 2, per_source) {
        for (dx, dy, s) in list {
            push(dx, dy, s, &mut out);
        }
    }
    if let Ok(list) = weighted_candidates(master, tile, tile_x, tile_y, per_source) {
        for (dx, dy, s) in list {
            push(dx, dy, s, &mut out);
        }
    }
    if let Ok(list) = region_candidates(master, tile, tile_x, tile_y, per_source) {
        for (dx, dy, s) in list {
            push(dx, dy, s, &mut out);
        }
    }
    if let Ok(list) = component_candidates(master, tile, tile_x, tile_y, per_source) {
        for (dx, dy, s) in list {
            push(dx, dy, s, &mut out);
        }
    }
    if out.is_empty() {
        return Err(TbxError::Other("候補が見つかりません".into()));
    }
    Ok(out)
}

/// 盤面上の暗いパズル形の領域を連結成分ごとに列挙し、NCC で順位付けして返す。
pub fn component_candidates(
    master: &Image,
    tile: &Image,
    tile_x: i64,
    tile_y: i64,
    limit: usize,
) -> Result<Vec<(i64, i64, f64)>, TbxError> {
    // IoU では正解の穴とダミーの差が小さいので、最終順位は NCC で決める。
    let ranked = component_candidates_by_iou(master, tile, tile_x, tile_y, limit * 2)?;
    let master_lum: Vec<f64> = master.pixels.iter().map(|&p| luminance(p)).collect();
    let scaled = ScaledTile::build(tile, 1.0)?;
    let mut with_ncc: Vec<(i64, i64, f64)> = Vec::new();
    for (dx, dy, _iou) in ranked {
        let x = (dx + tile_x).max(0) as usize;
        let y = (dy + tile_y).max(0) as usize;
        if x + scaled.width > master.width || y + scaled.height > master.height {
            continue;
        }
        let score = ncc_at(&master_lum, master.width, &scaled, x, y).unwrap_or(-1.0);
        with_ncc.push((dx, dy, score));
    }
    with_ncc.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    with_ncc.truncate(limit);
    if with_ncc.is_empty() {
        return Err(TbxError::Other("候補が見つかりません".into()));
    }
    Ok(with_ncc)
}

/// IoU だけで並べた候補（内部用）。
fn component_candidates_by_iou(
    master: &Image,
    tile: &Image,
    tile_x: i64,
    tile_y: i64,
    limit: usize,
) -> Result<Vec<(i64, i64, f64)>, TbxError> {
    let (mw, mh) = (master.width, master.height);
    let (tw, th) = (tile.width, tile.height);
    if tw > mw || th > mh {
        return Err(TbxError::Other(
            "tile が master より大きいため位置を求められません".into(),
        ));
    }
    // 閾値を画像の分布から決めると明るい灰色の背景（彩度が低い）まで拾うので、輝度の上限は固定する。
    let mut mask = vec![false; mw * mh];
    for y in 0..mh {
        for x in 0..mw {
            mask[y * mw + x] = is_hole_color(master.at(x, y), HOLE_SAT_MAX, HOLE_LUM_MAX);
        }
    }
    let tile_px: usize = tile.opaque.iter().filter(|&&v| v).count();
    if tile_px == 0 {
        return Err(TbxError::Other("tile に不透明画素がありません".into()));
    }

    // 連結成分（4 近傍）。
    let mut seen = vec![false; mw * mh];
    let mut boxes: Vec<(usize, usize, usize, usize, usize)> = Vec::new();
    for start in 0..mw * mh {
        if !mask[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        let mut count = 0usize;
        while let Some(p) = stack.pop() {
            let (x, y) = (p % mw, p / mw);
            count += 1;
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for (nx, ny) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if nx >= mw || ny >= mh {
                    continue;
                }
                let np = ny * mw + nx;
                if mask[np] && !seen[np] {
                    seen[np] = true;
                    stack.push(np);
                }
            }
        }
        boxes.push((count, x0, y0, x1, y1));
    }

    // tile と同程度の大きさ・正方形に近い領域だけ残す。
    let bw_min = (tw as f64 * 0.6) as usize;
    let bw_max = (tw as f64 * 1.6) as usize;
    let bh_min = (th as f64 * 0.6) as usize;
    let bh_max = (th as f64 * 1.6) as usize;
    let area_min = (tile_px as f64 * 0.35) as usize;
    let area_max = (tile_px as f64 * 2.5) as usize;

    let mut out: Vec<(i64, i64, f64)> = Vec::new();
    for (_, x0, y0, x1, y1) in boxes {
        let (bw, bh) = (x1 + 1 - x0, y1 + 1 - y0);
        if bw < bw_min || bw > bw_max || bh < bh_min || bh > bh_max {
            continue;
        }
        let area = bw * bh;
        if area < area_min || area > area_max {
            continue;
        }
        // 領域の左上を起点に、数 px の範囲で IoU が最大になる位置を選ぶ。
        let mut best = (x0, y0, 0.0f64);
        for dy in y0.saturating_sub(4)..=(y0 + 4).min(mh.saturating_sub(th)) {
            for dx in x0.saturating_sub(4)..=(x1.min(mw.saturating_sub(tw)) + 2) {
                if dx + tw > mw || dy + th > mh {
                    continue;
                }
                let mut inter = 0usize;
                let mut hw = 0usize;
                for y in 0..th {
                    for x in 0..tw {
                        if mask[(dy + y) * mw + dx + x] {
                            hw += 1;
                            if tile.opaque[y * tw + x] {
                                inter += 1;
                            }
                        }
                    }
                }
                let union = tile_px + hw - inter;
                if union == 0 {
                    continue;
                }
                let iou = inter as f64 / union as f64;
                if iou > best.2 {
                    best = (dx, dy, iou);
                }
            }
        }
        if out.iter().any(|&(ox, oy, _)| {
            ((best.0 as i64 - tile_x) - ox).abs() <= 8 && ((best.1 as i64 - tile_y) - oy).abs() <= 8
        }) {
            continue;
        }
        out.push((best.0 as i64 - tile_x, best.1 as i64 - tile_y, best.2));
    }
    out.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(limit);
    if out.is_empty() {
        return Err(TbxError::Other(
            "パズル形の暗い領域が見つかりません".into(),
        ));
    }
    Ok(out)
}

/// 穴とみなす彩度の上限（固定値）。
pub const HOLE_SAT_MAX: i32 = 90;
/// 穴とみなす輝度の上限（固定値）。
pub const HOLE_LUM_MAX: i32 = 125;

/// 1 つの候補位置の特徴量。
pub struct CandidateFeatures {
    /// tile を重ねたときの NCC（-1〜1）。
    pub ncc: f64,
    pub mean_lum: f64,
    pub std_lum: f64,
    pub area_ratio: f64,
}

/// 位置 `(hx, hy)` に穴があると仮定したときの特徴量を返す。
pub fn candidate_features(
    master: &Image,
    tile: &Image,
    _tile_x: i64,
    _tile_y: i64,
    hx: i64,
    hy: i64,
) -> CandidateFeatures {
    let (mw, mh) = (master.width, master.height);
    let (tw, th) = (tile.width, tile.height);
    let x0 = hx.max(0) as usize;
    let y0 = hy.max(0) as usize;
    if x0 + tw > mw || y0 + th > mh {
        return CandidateFeatures {
            ncc: -1.0,
            mean_lum: 0.0,
            std_lum: 0.0,
            area_ratio: 0.0,
        };
    }
    let mut lums = Vec::new();
    let mut dark = 0usize;
    let mut total = 0usize;
    for y in 0..th {
        for x in 0..tw {
            if !tile.opaque[y * tw + x] {
                continue;
            }
            let px = master.at(x0 + x, y0 + y);
            let l = luminance(px);
            lums.push(l);
            if is_hole_color(px, HOLE_SAT_MAX, HOLE_LUM_MAX) {
                dark += 1;
            }
            total += 1;
        }
    }
    if lums.is_empty() {
        return CandidateFeatures {
            ncc: -1.0,
            mean_lum: 0.0,
            std_lum: 0.0,
            area_ratio: 0.0,
        };
    }
    let n = lums.len() as f64;
    let mean = lums.iter().sum::<f64>() / n;
    let var = lums.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n;
    let std = var.sqrt();

    let mut t_mean = 0.0;
    let mut n_px = 0.0;
    for y in 0..th {
        for x in 0..tw {
            if tile.opaque[y * tw + x] {
                t_mean += luminance(tile.at(x, y));
                n_px += 1.0;
            }
        }
    }
    t_mean /= n_px;
    let mut cross = 0.0;
    let mut t_var = 0.0;
    let mut m_var = 0.0;
    let mut i = 0;
    for y in 0..th {
        for x in 0..tw {
            if !tile.opaque[y * tw + x] {
                continue;
            }
            let t = luminance(tile.at(x, y));
            let m = lums[i];
            cross += (t - t_mean) * (m - mean);
            t_var += (t - t_mean) * (t - t_mean);
            m_var += (m - mean) * (m - mean);
            i += 1;
        }
    }
    let ncc = if t_var > 0.0 && m_var > 0.0 {
        cross / (t_var.sqrt() * m_var.sqrt())
    } else {
        -1.0
    };
    CandidateFeatures {
        ncc,
        mean_lum: mean,
        std_lum: std,
        area_ratio: dark as f64 / total.max(1) as f64,
    }
}

/// 生の候補（`hx, hy` は master 座標の穴の左上）。
pub struct RawCandidate {
    pub hx: i64,
    pub hy: i64,
    pub iou: f64,
}

/// パズル形の暗い領域を全列挙する（除外・並べ替えなし）。
pub fn component_candidates_raw(
    master: &Image,
    tile: &Image,
    _tile_x: i64,
    _tile_y: i64,
    limit: usize,
) -> Result<Vec<RawCandidate>, TbxError> {
    let (mw, mh) = (master.width, master.height);
    let (tw, th) = (tile.width, tile.height);
    let mut mask = vec![false; mw * mh];
    for y in 0..mh {
        for x in 0..mw {
            mask[y * mw + x] = is_hole_color(master.at(x, y), HOLE_SAT_MAX, HOLE_LUM_MAX);
        }
    }
    let tile_px: usize = tile.opaque.iter().filter(|&&v| v).count();
    if tile_px == 0 {
        return Err(TbxError::Other("tile に不透明画素がありません".into()));
    }
    let mut seen = vec![false; mw * mh];
    let mut out: Vec<RawCandidate> = Vec::new();
    for start in 0..mw * mh {
        if !mask[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        while let Some(p) = stack.pop() {
            let (x, y) = (p % mw, p / mw);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for (nx, ny) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if nx >= mw || ny >= mh {
                    continue;
                }
                let np = ny * mw + nx;
                if mask[np] && !seen[np] {
                    seen[np] = true;
                    stack.push(np);
                }
            }
        }
        let (bw, bh) = (x1 + 1 - x0, y1 + 1 - y0);
        if bw < (tw as f64 * 0.6) as usize
            || bw > (tw as f64 * 1.6) as usize
            || bh < (th as f64 * 0.6) as usize
            || bh > (th as f64 * 1.6) as usize
        {
            continue;
        }
        // 領域の左上付近で IoU 最大の位置を選ぶ。
        let mut best = (x0, y0, 0.0f64);
        for dy in y0.saturating_sub(4)..=(y0 + 4).min(mh.saturating_sub(th)) {
            for dx in x0.saturating_sub(4)..=(x0 + 6).min(mw.saturating_sub(tw)) {
                let mut inter = 0usize;
                let mut hw = 0usize;
                for y in 0..th {
                    for x in 0..tw {
                        if mask[(dy + y) * mw + dx + x] {
                            hw += 1;
                            if tile.opaque[y * tw + x] {
                                inter += 1;
                            }
                        }
                    }
                }
                let union = tile_px + hw - inter;
                if union == 0 {
                    continue;
                }
                let iou = inter as f64 / union as f64;
                if iou > best.2 {
                    best = (dx, dy, iou);
                }
            }
        }
        out.push(RawCandidate {
            hx: best.0 as i64,
            hy: best.1 as i64,
            iou: best.2,
        });
    }
    out.truncate(limit);
    if out.is_empty() {
        return Err(TbxError::Other("パズル形の領域が見つかりません".into()));
    }
    Ok(out)
}

/// 穴らしさを `w = (1 - sat/255) * (1 - lum/255)` の平均で連続値採点し、局所最大を返す。
///
/// 二値マスクの連結成分だと背景の暗部と穴がつながり、正解が候補に出ない。
/// 戻り値は `(delta_x, delta_y, score)`。
pub fn weighted_candidates(
    master: &Image,
    tile: &Image,
    tile_x: i64,
    tile_y: i64,
    limit: usize,
) -> Result<Vec<(i64, i64, f64)>, TbxError> {
    let (mw, mh) = (master.width, master.height);
    let (tw, th) = (tile.width, tile.height);
    if tw > mw || th > mh {
        return Err(TbxError::Other(
            "tile が master より大きいため位置を求められません".into(),
        ));
    }
    let mut weight = vec![0.0f64; mw * mh];
    for y in 0..mh {
        for x in 0..mw {
            let px = master.at(x, y);
            let r = px[0] as f64;
            let g = px[1] as f64;
            let b = px[2] as f64;
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let sat = max - min;
            let lum = (299.0 * r + 587.0 * g + 114.0 * b) / 1000.0;
            weight[y * mw + x] = (1.0 - sat / 255.0) * (1.0 - lum / 255.0);
        }
    }
    let opaque: Vec<(usize, usize)> = (0..th)
        .flat_map(|y| (0..tw).map(move |x| (x, y)))
        .filter(|&(x, y)| tile.opaque[y * tw + x])
        .collect();
    if opaque.is_empty() {
        return Err(TbxError::Other("tile に不透明画素がありません".into()));
    }
    // 全ての位置でスコアを出す（2px 刻み）。
    let mut scores: Vec<(usize, usize, f64)> = Vec::new();
    let max_dx = mw - tw;
    let max_dy = mh - th;
    for dy in (0..=max_dy).step_by(2) {
        for dx in (0..=max_dx).step_by(2) {
            let mut sum = 0.0;
            for &(x, y) in &opaque {
                sum += weight[(dy + y) * mw + dx + x];
            }
            scores.push((dx, dy, sum / opaque.len() as f64));
        }
    }
    scores.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

    // 非極大抑制。tile の 0.8 辺より近い候補は同じ面とみなす。
    let radius = (tw.max(th) as f64 * 0.8).max(12.0);
    let mut peaks: Vec<(usize, usize, f64)> = Vec::new();
    for &(dx, dy, s) in &scores {
        if peaks.iter().any(|&(px, py, _)| {
            (dx as f64 - px as f64).abs() <= radius && (dy as f64 - py as f64).abs() <= radius
        }) {
            continue;
        }
        peaks.push((dx, dy, s));
        if peaks.len() >= limit {
            break;
        }
    }
    let mut out: Vec<(i64, i64, f64)> = peaks
        .into_iter()
        .map(|(dx, dy, s)| (dx as i64 - tile_x, dy as i64 - tile_y, s))
        .collect();
    if out.is_empty() {
        return Err(TbxError::Other("候補が見つかりません".into()));
    }
    out.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

/// 盤面上の暗いパズル形の領域を列挙し、置き場所の近傍だけ除いて返す。
///
/// 受理されるのは初期位置から tile の 1 辺以上離れた領域だけなので、順位付けより再現率を優先する。
pub fn region_candidates(
    master: &Image,
    tile: &Image,
    tile_x: i64,
    tile_y: i64,
    limit: usize,
) -> Result<Vec<(i64, i64, f64)>, TbxError> {
    let (mw, mh) = (master.width, master.height);
    let (tw, th) = (tile.width, tile.height);
    if tw > mw || th > mh {
        return Err(TbxError::Other(
            "tile が master より大きいため位置を求められません".into(),
        ));
    }
    // 緩めの閾値で暗部を取り、穴の内部が欠けないようにする。
    let mut mask = vec![false; mw * mh];
    for y in 0..mh {
        for x in 0..mw {
            mask[y * mw + x] = is_hole_color(master.at(x, y), 110, 150);
        }
    }
    let tile_px: usize = tile.opaque.iter().filter(|&&v| v).count();
    if tile_px == 0 {
        return Err(TbxError::Other("tile に不透明画素がありません".into()));
    }

    let mut seen = vec![false; mw * mh];
    let mut boxes: Vec<(usize, usize, usize, usize, usize)> = Vec::new();
    for start in 0..mw * mh {
        if !mask[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        let mut count = 0usize;
        while let Some(p) = stack.pop() {
            let (x, y) = (p % mw, p / mw);
            count += 1;
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for (nx, ny) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if nx >= mw || ny >= mh {
                    continue;
                }
                let np = ny * mw + nx;
                if mask[np] && !seen[np] {
                    seen[np] = true;
                    stack.push(np);
                }
            }
        }
        boxes.push((count, x0, y0, x1, y1));
    }

    // 置き場所の近傍（tile の 1 辺以内）は除外する。
    let place_x = tile_x as f64;
    let place_y = tile_y as f64;
    let near_place = |cx: f64, cy: f64| -> bool {
        (cx - place_x).abs() <= tw as f64 && (cy - place_y).abs() <= th as f64
    };

    let mut out: Vec<(i64, i64, f64)> = Vec::new();
    for (_, x0, y0, x1, y1) in boxes {
        let (bw, bh) = (x1 + 1 - x0, y1 + 1 - y0);
        // 小さすぎる領域（背景の影）は捨てる。
        if bw < (tw as f64 * 0.4) as usize || bh < (th as f64 * 0.4) as usize {
            continue;
        }
        // 領域の左上付近で IoU が最大になる位置へ寄せる。
        let mut best = (x0, y0, 0.0f64);
        let lo_x = x0.saturating_sub(8);
        let hi_x = (x0 + 8).min(mw.saturating_sub(tw));
        let lo_y = y0.saturating_sub(8);
        let hi_y = (y0 + 8).min(mh.saturating_sub(th));
        for dy in lo_y..=hi_y {
            for dx in lo_x..=hi_x {
                let mut inter = 0usize;
                let mut hw = 0usize;
                for y in 0..th {
                    for x in 0..tw {
                        if mask[(dy + y) * mw + dx + x] {
                            hw += 1;
                            if tile.opaque[y * tw + x] {
                                inter += 1;
                            }
                        }
                    }
                }
                let union = tile_px + hw - inter;
                if union == 0 {
                    continue;
                }
                let iou = inter as f64 / union as f64;
                if iou > best.2 {
                    best = (dx, dy, iou);
                }
            }
        }
        let (cx, cy) = (best.0 as f64, best.1 as f64);
        if near_place(cx, cy) {
            continue;
        }
        out.push((best.0 as i64 - tile_x, best.1 as i64 - tile_y, best.2));
    }
    out.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(limit);
    if out.is_empty() {
        return Err(TbxError::Other(
            "置き場所以外にパズル形の領域が見つかりません".into(),
        ));
    }
    Ok(out)
}


/// 位置の候補（重み付きスコアの局所最大）を、倍率 0.92〜1.12・±4 px を探索した NCC で並べ替える。
///
/// 「穴は暗い」とは限らず暗さ・彩度の単独指標では半分程度しか当たらないため、tile との相関で順位を決める。
pub fn ranked_by_ncc(
    master: &Image,
    tile: &Image,
    tile_x: i64,
    tile_y: i64,
    peaks: usize,
    limit: usize,
) -> Result<Vec<(i64, i64, f64)>, TbxError> {
    let positions = weighted_candidates(master, tile, tile_x, tile_y, peaks)?;
    let master_lum: Vec<f64> = master.pixels.iter().map(|&p| luminance(p)).collect();
    // 倍率ごとに `ScaledTile` を作り直すのは重いので、先に全部作る。
    let scales = [0.92f64, 0.96, 1.00, 1.04, 1.08, 1.12];
    let mut scaled: Vec<ScaledTile> = Vec::new();
    for s in scales {
        if let Ok(t) = ScaledTile::build(tile, s) {
            scaled.push(t);
        }
    }
    if scaled.is_empty() {
        return Err(TbxError::Other("tile を拡大できませんでした".into()));
    }

    let mut scored: Vec<(i64, i64, f64)> = Vec::new();
    for (dx, dy, _weight) in positions {
        let hx = dx + tile_x;
        let hy = dy + tile_y;
        let mut best = f64::MIN;
        for t in &scaled {
            for oy in -4i64..=4 {
                for ox in -4i64..=4 {
                    let x = hx + ox;
                    let y = hy + oy;
                    if x < 0 || y < 0 {
                        continue;
                    }
                    let (xu, yu) = (x as usize, y as usize);
                    if xu + t.width > master.width || yu + t.height > master.height {
                        continue;
                    }
                    if let Some(ncc) = ncc_at(&master_lum, master.width, t, xu, yu) {
                        if ncc > best {
                            best = ncc;
                        }
                    }
                }
            }
        }
        if best > f64::MIN {
            scored.push((dx, dy, best));
        }
    }
    if scored.is_empty() {
        return Err(TbxError::Other("NCC を計算できる候補がありません".into()));
    }
    scored.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(limit);
    Ok(scored)
}

/// 穴マスクの統計。
pub struct MaskStats {
    pub hole_px: usize,
    pub sat_thr: i32,
    pub lum_thr: i32,
}

/// master の穴マスクの統計を返す（診断用）。
pub fn mask_stats(master: &Image) -> MaskStats {
    let (sat_thr, lum_thr) = hole_thresholds(master);
    let mut hole_px = 0usize;
    for y in 0..master.height {
        for x in 0..master.width {
            if is_hole_color(master.at(x, y), sat_thr, lum_thr) {
                hole_px += 1;
            }
        }
    }
    MaskStats {
        hole_px,
        sat_thr,
        lum_thr,
    }
}

/// 穴マスクの最大連結領域の外接矩形を返す（診断用、`(画素数, x0, y0, x1, y1)`）。
pub fn largest_hole_bbox(master: &Image) -> Option<(usize, usize, usize, usize, usize)> {
    let (sat_thr, lum_thr) = hole_thresholds(master);
    let (mw, mh) = (master.width, master.height);
    let mut mask = vec![false; mw * mh];
    for y in 0..mh {
        for x in 0..mw {
            mask[y * mw + x] = is_hole_color(master.at(x, y), sat_thr, lum_thr);
        }
    }
    let mut seen = vec![false; mw * mh];
    let mut best: Option<(usize, usize, usize, usize, usize)> = None;
    for start in 0..mw * mh {
        if !mask[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        let mut count = 0;
        while let Some(p) = stack.pop() {
            let (x, y) = (p % mw, p / mw);
            count += 1;
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for (nx, ny) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if nx >= mw || ny >= mh {
                    continue;
                }
                let np = ny * mw + nx;
                if mask[np] && !seen[np] {
                    seen[np] = true;
                    stack.push(np);
                }
            }
        }
        if best.map(|(c, _, _, _, _)| count > c).unwrap_or(true) {
            best = Some((count, x0, y0, x1, y1));
        }
    }
    best
}

/// 位置ごとの IoU を全数計算し、上位候補を返す（置き場所の近傍は除く）。
///
/// 戻り値の `delta` は tile の現在位置からの差。
pub fn candidates(
    master: &Image,
    tile: &Image,
    tile_x: i64,
    tile_y: i64,
    limit: usize,
) -> Result<Vec<(i64, i64, f64)>, TbxError> {
    let (mw, mh) = (master.width, master.height);
    let (tw, th) = (tile.width, tile.height);
    if tw > mw || th > mh {
        return Err(TbxError::Other(
            "tile が master より大きいため位置を求められません".into(),
        ));
    }

    let (sat_thr, lum_thr) = hole_thresholds(master);

    let mut hole = vec![false; mw * mh];
    for y in 0..mh {
        for x in 0..mw {
            hole[y * mw + x] = is_hole_color(master.at(x, y), sat_thr, lum_thr);
        }
    }
    let tile_px: usize = tile.opaque.iter().filter(|&&v| v).count();
    if tile_px == 0 {
        return Err(TbxError::Other("tile に不透明画素がありません".into()));
    }

    let max_dx = mw - tw;
    let max_dy = mh - th;
    let mut scores = Vec::with_capacity((max_dx + 1) * (max_dy + 1));
    for dy in 0..=max_dy {
        for dx in 0..=max_dx {
            let mut inter = 0usize;
            let mut hole_in_window = 0usize;
            for y in 0..th {
                let hrow = (dy + y) * mw + dx;
                for x in 0..tw {
                    if hole[hrow + x] {
                        hole_in_window += 1;
                        if tile.opaque[y * tw + x] {
                            inter += 1;
                        }
                    }
                }
            }
            let union = tile_px + hole_in_window - inter;
            if union == 0 {
                continue;
            }
            scores.push((dx, dy, inter as f64 / union as f64));
        }
    }
    scores.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

    // 置き場所の近傍と既存候補の近傍は除外する。半径を tile の 1 辺より小さくすると置き場所が 1 位に残る。
    let radius = (tw.max(th) as f64 * 0.75).max(12.0);
    let mut out: Vec<(i64, i64, f64)> = Vec::new();
    for &(dx, dy, s) in &scores {
        if out.len() >= limit {
            break;
        }
        let near_origin = (dx as f64 - tile_x as f64).abs() <= radius
            && (dy as f64 - tile_y as f64).abs() <= radius;
        let near_other = out.iter().any(|&(ox, oy, _)| {
            (dx as f64 - (tile_x as f64 + ox as f64)).abs() <= radius
                && (dy as f64 - (tile_y as f64 + oy as f64)).abs() <= radius
        });
        if near_origin || near_other {
            continue;
        }
        out.push((dx as i64 - tile_x, dy as i64 - tile_y, s));
    }
    if out.is_empty() {
        if let Some(&(dx, dy, s)) = scores.first() {
            out.push((dx as i64 - tile_x, dy as i64 - tile_y, s));
        }
    }
    Ok(out)
}

/// 最良の 1 つを返す（`(delta_x, delta_y)`）。
pub fn solve(master: &Image, tile: &Image, tile_x: i64, tile_y: i64) -> Result<(i64, i64), TbxError> {
    let c = candidates(master, tile, tile_x, tile_y, 1)?;
    let (dx, dy, _) = *c
        .first()
        .ok_or_else(|| TbxError::Other("候補が見つかりません".into()))?;
    Ok((dx, dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, px: [u8; 3]) -> Image {
        Image {
            width: w,
            height: h,
            pixels: vec![px; w * h],
            opaque: vec![true; w * h],
        }
    }

    /// 白地に暗い矩形を 2 つ（置き場所と穴）置いた盤面。
    fn board_with_two_holes() -> Image {
        let mut master = solid(200, 120, [235, 240, 245]);
        for (x0, y0) in [(30usize, 20usize), (120, 20)] {
            for y in y0..y0 + 40 {
                for x in x0..x0 + 40 {
                    master.pixels[y * 200 + x] = [45, 48, 52];
                }
            }
        }
        master
    }

    #[test]
    fn ranked_by_ncc_prefers_the_tile_like_patch() {
        // tile と同じ模様の暗い矩形が NCC の上位に来ること。
        let mut tile = Image {
            width: 20,
            height: 20,
            pixels: vec![[128, 128, 128]; 400],
            opaque: vec![true; 400],
        };
        // 左半分を明るく、右半分を暗くする（勾配のある模様）。
        for y in 0..20 {
            for x in 0..20 {
                tile.pixels[y * 20 + x] = if x < 10 {
                    [200, 200, 200]
                } else {
                    [60, 60, 60]
                };
            }
        }
        let mut master = Image {
            width: 120,
            height: 60,
            pixels: vec![[235, 240, 245]; 120 * 60],
            opaque: vec![true; 120 * 60],
        };
        // 正解: tile を半分の明るさで写したもの（左が明るい、右が暗い）。
        for y in 10..30 {
            for x in 20..40 {
                master.pixels[y * 120 + x] = if x < 30 {
                    [100, 100, 100]
                } else {
                    [30, 30, 30]
                };
            }
        }
        // ダミー: 同じ暗さだが模様が逆（左が暗い、右が明るい）。
        for y in 10..30 {
            for x in 70..90 {
                master.pixels[y * 120 + x] = if x < 80 {
                    [30, 30, 30]
                } else {
                    [100, 100, 100]
                };
            }
        }
        let ranked = ranked_by_ncc(&master, &tile, 0, 0, 4, 4).unwrap();
        assert!(!ranked.is_empty(), "候補が空");
        let (dx, dy, ncc) = ranked[0];
        assert!(
            (dx - 20).abs() <= 6 && (dy - 10).abs() <= 6,
            "1 位が正解でない: {ranked:?}"
        );
        assert!(ncc > 0.5, "NCC が低い: {ncc}");
    }

    #[test]
    fn dark_low_sat_detection() {
        assert!(is_hole_color([40, 45, 50], 60, 120));
        assert!(!is_hole_color([200, 210, 220], 60, 120));
        assert!(!is_hole_color([10, 60, 160], 60, 120));
    }

    #[test]
    fn candidates_skip_the_current_placement() {
        let master = board_with_two_holes();
        let tile = solid(40, 40, [120, 130, 140]);
        let out = candidates(&master, &tile, 30, 20, 3).unwrap();
        assert!(!out.is_empty(), "候補が空");
        assert_eq!((out[0].0, out[0].1), (90, 0), "穴を指していない: {out:?}");
        assert!(out[0].2 > 0.9, "IoU が低い: {out:?}");
    }

    #[test]
    fn solve_returns_the_hole_delta() {
        let master = board_with_two_holes();
        let tile = solid(40, 40, [120, 130, 140]);
        assert_eq!(solve(&master, &tile, 30, 20).unwrap(), (90, 0));
    }

    #[test]
    fn rejects_tile_larger_than_master() {
        let master = solid(10, 10, [255, 255, 255]);
        let tile = solid(20, 20, [0, 0, 0]);
        assert!(candidates(&master, &tile, 0, 0, 3).is_err());
    }

    #[test]
    fn data_uri_split_validates_form() {
        assert!(split_data_uri("notadatauri").is_err());
        assert!(split_data_uri("data:image/png,raw").is_err());
        let (mime, body) = split_data_uri("data:image/png;base64,QUJD").unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(body, "QUJD");
    }

    /// 実ネットワークでチケット取得まで 1 回だけ試す（`--ignored`）。
    #[test]
    #[ignore]
    fn live_solves_slide_once() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let (ticket, _expire) = live_ticket().await.expect("ticket");
            assert!(!ticket.is_empty(), "チケットが空");
            println!("チケットを取得できた（{} 文字）", ticket.len());
        });
    }

    /// 実測サンプル画像（`tmp/s3-*`）で、IoU が十分高い位置を返すこと（`--ignored`）。
    #[test]
    #[ignore]
    fn solves_real_captcha_images() {
        let dir = std::env::var("TBX_CAPTCHA_SAMPLE_DIR")
            .unwrap_or_else(|_| "../../tmp".to_string());
        let master = std::path::Path::new(&dir).join("s3-master.jpg");
        let tile = std::path::Path::new(&dir).join("s3-tile.png");
        if !master.exists() || !tile.exists() {
            panic!("サンプル画像がありません: {}", master.display());
        }
        let master_img = decode_jpeg(&std::fs::read(&master).unwrap()).unwrap();
        let tile_img = decode_png(&std::fs::read(&tile).unwrap()).unwrap();
        let out = candidates(&master_img, &tile_img, 130, 150, 3).unwrap();
        println!("候補: {out:?}");
        assert!(out[0].2 > 0.4, "IoU が低い: {out:?}");
    }
}

/// `getslide` が課題を返すかだけを確かめる（`doctor` 用・副作用なし）。
///
/// 試行回数を消費しないよう `checkslide` は送らない。
pub async fn probe_getslide() -> Result<(), TbxError> {
    const ORIGIN: &str = "https://www.terabox.com";
    let http = crate::http::client_builder()?
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let value: serde_json::Value = http
        .get(format!(
            "{ORIGIN}/captcha/getslide?type=dragdrop&lang=en&platform=web"
        ))
        .header(
            reqwest::header::REFERER,
            format!("{ORIGIN}/anticapt"),
        )
        .header(reqwest::header::ORIGIN, ORIGIN)
        .send()
        .await?
        .json()
        .await?;
    let data = value
        .get("data")
        .ok_or_else(|| TbxError::Other("getslide に data がありません".into()))?;
    let has_images = data["master_image"].as_str().is_some()
        && data["tile_image"].as_str().is_some()
        && data["challenge_id"].as_str().is_some();
    if !has_images {
        return Err(TbxError::Other(
            "getslide が challenge_id / master_image / tile_image を返していません".into(),
        ));
    }
    Ok(())
}

/// ブラウザセッションを指定せずにチケットを 1 つ取る。
///
/// `browserid` が無いとログイン側と結び付かず門が開かないので、ログインと組み合わせるときは `live_ticket_for` を使う。
pub async fn live_ticket() -> Result<(String, i64), TbxError> {
    live_ticket_for("").await
}

/// 指定した `browserid` と同じセッションでチケットを取る。
///
/// Cookie と `devuid` / `cuid` に同じ値を載せないと、チケットを付けてもログインの Captcha 門は開かない。
pub async fn live_ticket_for(browserid: &str) -> Result<(String, i64), TbxError> {
    let (token, expire, _cookie) = live_ticket_for_with_relation(browserid, "").await?;
    Ok((token, expire))
}

/// 指定した `browserid` と同じセッションでチケットを取る（`relation_logid` 付き）。
///
/// 戻り値の 3 番目は `checkslide` が返した `Set-Cookie: captcha_ticket`。ブラウザは Cookie を自動で持ち回るため、ログインへ渡す必要がある。
pub async fn live_ticket_for_with_relation(
    browserid: &str,
    relation: &str,
) -> Result<(String, i64, Option<String>), TbxError> {
    const ORIGIN: &str = "https://www.terabox.com";
    // `relation_logid` は getslide に渡しても受理率が変わらないため現状は未使用。
    let _ = relation;
    let mut headers = reqwest::header::HeaderMap::new();
    let referer = reqwest::header::HeaderValue::from_static("https://www.terabox.com/anticapt");
    let origin = reqwest::header::HeaderValue::from_static(ORIGIN);
    headers.insert(reqwest::header::REFERER, referer);
    headers.insert(reqwest::header::ORIGIN, origin);
    if !browserid.is_empty() {
        let cookie = reqwest::header::HeaderValue::from_str(&format!(
            "browserid={browserid}; csrfToken={browserid}"
        ))
        .map_err(|e| TbxError::Other(format!("Cookie ヘッダを作れません: {e}")))?;
        headers.insert(reqwest::header::COOKIE, cookie);
    }
    let http = crate::http::client_builder()?
        .default_headers(headers)
        .timeout(std::time::Duration::from_secs(30))
        .build()?;

    let value: serde_json::Value = http
        .get(format!(
            "{ORIGIN}/captcha/getslide?type=dragdrop&lang=en&platform=web"
        ))
        .send()
        .await?
        .json()
        .await?;
    let data = value
        .get("data")
        .ok_or_else(|| TbxError::Other("getslide に data がありません".into()))?;
    let master = decode_data_uri(
        data["master_image"]
            .as_str()
            .ok_or_else(|| TbxError::Other("master_image がありません".into()))?,
    )?;
    let tile = decode_data_uri(
        data["tile_image"]
            .as_str()
            .ok_or_else(|| TbxError::Other("tile_image がありません".into()))?,
    )?;
    let id = data["challenge_id"]
        .as_str()
        .ok_or_else(|| TbxError::Other("challenge_id がありません".into()))?;
    let tx = data["tile_x"].as_i64().unwrap_or(0);
    let ty = data["tile_y"].as_i64().unwrap_or(0);
    for (dx, dy, _score) in merged_candidates(&master, &tile, tx, ty, 8)? {
        // body に devuid や cuid を足すとどの候補も拒否される。セッションは Cookie で伝える。
        let body = format!(
            "challenge_id={id}&delta_x={dx}&delta_y={dy}&type=dragdrop&platform=web&lang=en"
        );
        let resp = http
            .post(format!("{ORIGIN}/captcha/checkslide"))
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body)
            .send()
            .await?;
        // `checkslide` は `Set-Cookie: captcha_ticket=...` を返す。
        let slide_cookie = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|s| {
                let pair = s.split(';').next().unwrap_or("");
                let (name, _) = pair.split_once('=')?;
                if name.trim().eq_ignore_ascii_case("captcha_ticket") {
                    Some(pair.trim().to_string())
                } else {
                    None
                }
            });
        let r: serde_json::Value = resp.json().await?;
        if r["errno"].as_i64() == Some(0) {
            let token = r["data"]["capt_token"].as_str().unwrap_or("").to_string();
            let expire = r["data"]["expire"].as_i64().unwrap_or(0);
            if token.is_empty() {
                return Err(TbxError::Other("capt_token が空です".into()));
            }
            return Ok((token, expire, slide_cookie));
        }
    }
    Err(TbxError::Other(
        "どの候補でも checkslide が受理されませんでした".into(),
    ))
}
