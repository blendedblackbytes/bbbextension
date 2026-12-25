use crate::config::CatalogItem;
use crate::state::{lock_unpoison, AppState};
use rusqlite::{Connection, OpenFlags};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const ABLETON_COLOR_HEX: [&str; 7] = [
    "#f87171", // 0 Red (XMP 1)
    "#fb923c", // 1 Orange (XMP 2)
    "#facc15", // 2 Yellow (XMP 3)
    "#4ade80", // 3 Green (XMP 4)
    "#60a5fa", // 4 Blue (XMP 5)
    "#c084fc", // 5 Purple (XMP 6)
    "#94a3b8", // 6 Grey (XMP 7)
];

const STOCK_DEVICES: &[(&str, &str)] = &[
    ("Utility", "Audio Effect"),
    ("EQ Eight", "Audio Effect"),
    ("EQ Three", "Audio Effect"),
    ("Compressor", "Audio Effect"),
    ("Glue Compressor", "Audio Effect"),
    ("Multiband Dynamics", "Audio Effect"),
    ("Limiter", "Audio Effect"),
    ("Gate", "Audio Effect"),
    ("Auto Filter", "Audio Effect"),
    ("Auto Pan", "Audio Effect"),
    ("Saturator", "Audio Effect"),
    ("Overdrive", "Audio Effect"),
    ("Roar", "Audio Effect"),
    ("Pedal", "Audio Effect"),
    ("Drum Buss", "Audio Effect"),
    ("Erosion", "Audio Effect"),
    ("Redux", "Audio Effect"),
    ("Vinyl Distortion", "Audio Effect"),
    ("Reverb", "Audio Effect"),
    ("Hybrid Reverb", "Audio Effect"),
    ("Delay", "Audio Effect"),
    ("Echo", "Audio Effect"),
    ("Grain Delay", "Audio Effect"),
    ("Chorus-Ensemble", "Audio Effect"),
    ("Phaser-Flanger", "Audio Effect"),
    ("Shifter", "Audio Effect"),
    ("Resonators", "Audio Effect"),
    ("Corpus", "Audio Effect"),
    ("Spectral Resonator", "Audio Effect"),
    ("Spectral Time", "Audio Effect"),
    ("Vocoder", "Audio Effect"),
    ("Tuner", "Audio Effect"),
    ("Spectrum", "Audio Effect"),
    ("Audio Effect Rack", "Rack"),
    ("Instrument Rack", "Rack"),
    ("Drum Rack", "Rack"),
    ("MIDI Effect Rack", "Rack"),
    ("Simpler", "Instrument"),
    ("Sampler", "Instrument"),
    ("Wavetable", "Instrument"),
    ("Operator", "Instrument"),
    ("Analog", "Instrument"),
    ("Drift", "Instrument"),
    ("Meld", "Instrument"),
    ("Collision", "Instrument"),
    ("Electric", "Instrument"),
    ("Tension", "Instrument"),
    ("Arpeggiator", "MIDI Effect"),
    ("Chord", "MIDI Effect"),
    ("Note Length", "MIDI Effect"),
    ("Pitch", "MIDI Effect"),
    ("Random", "MIDI Effect"),
    ("Scale", "MIDI Effect"),
    ("Velocity", "MIDI Effect"),
];

#[derive(Debug, Clone)]
struct DbPluginRecord {
    dev_identifier: String,
    name: String,
    vendor: String,
    format: String,
    enabled: bool,
}

fn format_from_dev_identifier(dev_id: &str) -> String {
    let l = dev_id.to_lowercase();
    if l.starts_with("device:vst3:instr:") {
        "VST3 Inst".to_string()
    } else if l.starts_with("device:vst3:") {
        "VST3".to_string()
    } else if l.starts_with("device:au:") || l.starts_with("device:auv") {
        if l.contains(":instr:") {
            "AU Inst".to_string()
        } else {
            "AU".to_string()
        }
    } else if l.starts_with("device:vst:") {
        if l.contains(":instr:") {
            "VST2 Inst".to_string()
        } else {
            "VST2".to_string()
        }
    } else {
        "Plugin".to_string()
    }
}

fn normalize_vendor_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [
        ", Inc.",
        " Inc.",
        ", Inc",
        " Inc",
        ", LLC",
        " LLC",
        ", Ltd.",
        " Ltd.",
        ", Ltd",
        " Ltd",
        " GmbH & Co. KG",
        " GmbH",
        " Co., Ltd.",
        " Co.",
        " S.A.S.",
        " B.V.",
        " AB",
        " AG",
        " Pty Ltd",
    ] {
        if s.len() > suffix.len() && s.ends_with(suffix) {
            s = s[..s.len() - suffix.len()]
                .trim_end_matches([',', ' '])
                .to_string();
        }
    }
    let lower = s.to_lowercase();
    if lower.contains("universal audio") || lower == "uaudio" {
        return "Universal Audio".to_string();
    }
    if lower.contains("fabfilter") {
        return "FabFilter".to_string();
    }
    if lower.contains("izotope") {
        return "iZotope".to_string();
    }
    if lower.contains("xfer") {
        return "Xfer Records".to_string();
    }
    if lower.contains("valhalla") {
        return "Valhalla DSP".to_string();
    }
    if lower.contains("native instruments") {
        return "Native Instruments".to_string();
    }
    if lower.contains("cableguys") {
        return "Cableguys".to_string();
    }
    if lower.contains("softube") {
        return "Softube".to_string();
    }
    if lower.contains("soundtoys") {
        return "Soundtoys".to_string();
    }
    if lower.contains("sylredhel") {
        return "Sylredhel".to_string();
    }
    if lower.contains("solid state logic") {
        return "Solid State Logic".to_string();
    }
    if lower.contains("plugin alliance") || lower.contains("brainworx") {
        return "Plugin Alliance".to_string();
    }
    s
}

fn find_ableton_plugins_db() -> Option<PathBuf> {
    let mut db_dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    if let Some(local) = dirs::data_local_dir() {
        db_dirs.push(local.join("Ableton").join("Live Database"));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        db_dirs.push(
            home.join("Library")
                .join("Application Support")
                .join("Ableton")
                .join("Live Database"),
        );
    }

    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for dir in db_dirs {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    let fname = entry.file_name().to_string_lossy().to_lowercase();
                    if fname.starts_with("live-plugins") && fname.ends_with(".db") {
                        let mtime = entry
                            .metadata()
                            .and_then(|m| m.modified())
                            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                        candidates.push((mtime, p));
                    }
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().next().map(|(_, p)| p)
}

fn read_rows_from_sqlite_conn(conn: &Connection) -> Vec<DbPluginRecord> {
    let mut out = Vec::new();
    let sql = "SELECT dev_identifier, name, vendor, enabled FROM plugins \
               WHERE dev_identifier IS NOT NULL AND dev_identifier != '' \
               AND name IS NOT NULL AND name != ''";
    if let Ok(mut stmt) = conn.prepare(sql) {
        if let Ok(rows) = stmt.query_map([], |row| {
            let dev_id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let vendor: Option<String> = row.get(2).ok().flatten();
            let enabled: i64 = row.get(3).unwrap_or(1);
            Ok((dev_id, name, vendor, enabled))
        }) {
            for (dev_id, name, vendor_opt, enabled) in rows.flatten() {
                let clean_name = name.trim().to_string();
                if clean_name.is_empty() {
                    continue;
                }
                let raw_vendor = vendor_opt.unwrap_or_default().trim().to_string();
                let vendor = if raw_vendor.is_empty() {
                    "Plugin".to_string()
                } else {
                    normalize_vendor_name(&raw_vendor)
                };
                out.push(DbPluginRecord {
                    format: format_from_dev_identifier(&dev_id),
                    dev_identifier: dev_id.trim().to_string(),
                    name: clean_name,
                    vendor,
                    enabled: enabled != 0,
                });
            }
        }
    }
    out
}

fn load_ableton_plugins_db() -> Vec<DbPluginRecord> {
    let db_path = match find_ableton_plugins_db() {
        Some(p) => p,
        None => return Vec::new(),
    };

    if let Ok(conn) = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        let _ = conn.busy_timeout(Duration::from_millis(300));
        let rows = read_rows_from_sqlite_conn(&conn);
        if !rows.is_empty() {
            return rows;
        }
    }

    let tmp_base = std::env::temp_dir().join("bbb_live_plugins_snapshot.db");
    let mut rows = Vec::new();
    if fs::copy(&db_path, &tmp_base).is_ok() {
        for suffix in ["-wal", "-shm"] {
            let src_side = PathBuf::from(format!("{}{}", db_path.to_string_lossy(), suffix));
            let dst_side = PathBuf::from(format!("{}{}", tmp_base.to_string_lossy(), suffix));
            if src_side.exists() {
                let _ = fs::copy(&src_side, &dst_side);
            } else {
                let _ = fs::remove_file(&dst_side);
            }
        }
        if let Ok(conn) = Connection::open_with_flags(
            &tmp_base,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            rows = read_rows_from_sqlite_conn(&conn);
        }
        let _ = fs::remove_file(&tmp_base);
        for suffix in ["-wal", "-shm"] {
            let dst_side = PathBuf::from(format!("{}{}", tmp_base.to_string_lossy(), suffix));
            let _ = fs::remove_file(&dst_side);
        }
    }

    rows
}

pub fn find_ableton_user_library(custom_path: Option<&str>) -> Option<PathBuf> {
    if let Some(c) = custom_path {
        let trimmed = c.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.exists() {
                return Some(p);
            }
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Some(doc) = dirs::document_dir() {
            candidates.push(doc.join("Ableton").join("User Library"));
        }
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Documents").join("Ableton").join("User Library"));
            candidates.push(
                home.join("OneDrive")
                    .join("Documents")
                    .join("Ableton")
                    .join("User Library"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Music").join("Ableton").join("User Library"));
        }
    }

    candidates.into_iter().find(|p| p.exists())
}

fn xml_unescape(input: &str) -> String {
    let mut s = input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    if s.contains('%') {
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                    if let Ok(val) = u8::from_str_radix(hex, 16) {
                        out.push(val);
                        i += 3;
                        continue;
                    }
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        if let Ok(decoded) = String::from_utf8(out) {
            s = decoded;
        }
    }
    s
}

fn extract_tag_value(block: &str, tag_name: &str) -> Option<String> {
    let open = format!("<{}>", tag_name);
    let close = format!("</{}>", tag_name);
    if let Some(s) = block.find(&open) {
        let start = s + open.len();
        if let Some(e) = block[start..].find(&close) {
            return Some(xml_unescape(block[start..start + e].trim()));
        }
    }
    let attr = format!("{}=\"", tag_name);
    if let Some(s) = block.find(&attr) {
        let start = s + attr.len();
        if let Some(e) = block[start..].find('"') {
            return Some(xml_unescape(block[start..start + e].trim()));
        }
    }
    None
}

fn extract_top_level_rdf_li_blocks(content: &str) -> Vec<&str> {
    let region = if let Some(s) = content.find("<ablFR:items>") {
        let start = s + "<ablFR:items>".len();
        if let Some(e) = content[start..].find("</ablFR:items>") {
            &content[start..start + e]
        } else {
            &content[start..]
        }
    } else {
        content
    };

    let bytes = region.as_bytes();
    let n = bytes.len();
    let mut blocks = Vec::new();
    let mut depth: usize = 0;
    let mut item_start: Option<usize> = None;
    let mut i: usize = 0;

    while i < n {
        let open_rel = region[i..].find("<rdf:li");
        let close_rel = region[i..].find("</rdf:li>");

        let is_open = match (open_rel, close_rel) {
            (None, None) => break,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (Some(o), Some(c)) => o < c,
        };

        if is_open {
            let o = open_rel.unwrap();
            let open_idx = i + o;
            let after = open_idx + 7;
            let is_tag_boundary = after < n
                && matches!(bytes[after], b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n');
            if is_tag_boundary {
                if let Some(gt_rel) = region[after..].find('>') {
                    let gt = after + gt_rel;
                    let self_closing = gt > open_idx && bytes[gt - 1] == b'/';
                    if self_closing {
                        if depth == 0 {
                            blocks.push(&region[open_idx..=gt]);
                        }
                    } else {
                        if depth == 0 {
                            item_start = Some(open_idx);
                        }
                        depth += 1;
                    }
                    i = gt + 1;
                } else {
                    break;
                }
            } else {
                i = after;
            }
        } else {
            let c = close_rel.unwrap();
            let close_idx = i + c;
            if depth > 0 {
                depth -= 1;
                if depth == 0 {
                    if let Some(st) = item_start.take() {
                        blocks.push(&region[st..close_idx]);
                    }
                }
            }
            i = close_idx + "</rdf:li>".len();
        }
    }
    blocks
}

fn push_ableton_color_id(raw_id: u8, colors: &mut Vec<u8>) {
    if (1..=7).contains(&raw_id) {
        let zero_based = raw_id - 1;
        if !colors.contains(&zero_based) {
            colors.push(zero_based);
        }
    }
}

fn extract_colors_from_block(block: &str) -> Vec<u8> {
    let mut colors = Vec::new();
    if let Some(s) = block.find("<ablFR:colors>") {
        let rest = &block[s + "<ablFR:colors>".len()..];
        if let Some(e) = rest.find("</ablFR:colors>") {
            let inner = &rest[..e];
            let mut cur = 0;
            while let Some(li_s) = inner[cur..].find("<rdf:li>") {
                let val_s = cur + li_s + "<rdf:li>".len();
                if let Some(li_e) = inner[val_s..].find("</rdf:li>") {
                    if let Ok(raw_id) = inner[val_s..val_s + li_e].trim().parse::<u8>() {
                        push_ableton_color_id(raw_id, &mut colors);
                    }
                    cur = val_s + li_e + "</rdf:li>".len();
                } else {
                    break;
                }
            }
        }
    }
    if let Some(v) = extract_tag_value(block, "ablFR:color") {
        if let Ok(raw_id) = v.parse::<u8>() {
            push_ableton_color_id(raw_id, &mut colors);
        }
    }
    colors
}

pub fn classify_and_clean_ableton_file(raw_path: &str) -> Option<(String, String)> {
    let file_part = raw_path
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw_path)
        .trim();
    let lower = file_part.to_lowercase();
    for (ext, kind) in [
        (".vst3", "VST3"),
        (".component", "AU"),
        (".dll", "VST2"),
        (".vst", "VST2"),
        (".vstpreset", "Preset"),
        (".aupreset", "Preset"),
        (".fxp", "Preset"),
        (".amxd", "M4L"),
        (".adv", "Device"),
        (".adg", "Rack"),
    ] {
        if lower.ends_with(ext) {
            let clean = file_part[..file_part.len() - ext.len()].trim().to_string();
            if !clean.is_empty() {
                return Some((clean, kind.to_string()));
            }
        }
    }
    None
}

fn collect_xmp_files_in_dir(
    dir: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    seen_paths: &mut HashSet<PathBuf>,
) {
    if depth == 0 || !dir.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(ext) = p.extension() {
                    if ext.to_string_lossy().eq_ignore_ascii_case("xmp")
                        && seen_paths.insert(p.clone())
                    {
                        out.push(p);
                    }
                }
            } else if p.is_dir() {
                collect_xmp_files_in_dir(&p, depth - 1, out, seen_paths);
            }
        }
    }
}

fn find_ableton_folder_info_xmps(
    root: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    seen_paths: &mut HashSet<PathBuf>,
) {
    if depth == 0 || !root.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.eq_ignore_ascii_case("Ableton Folder Info") {
                    collect_xmp_files_in_dir(&p, 4, out, seen_paths);
                } else if !name.starts_with('.') {
                    find_ableton_folder_info_xmps(&p, depth - 1, out, seen_paths);
                }
            }
        }
    }
}

fn collect_user_library_presets(
    dir: &Path,
    depth: usize,
    seen: &mut HashSet<String>,
    name_colors: &HashMap<String, u8>,
    out: &mut Vec<CatalogItem>,
) {
    if depth == 0 || !dir.exists() || out.len() > 2500 {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let fname = entry.file_name().to_string_lossy().to_string();
            let low = fname.to_lowercase();
            if p.is_dir() {
                if low.starts_with('.')
                    || matches!(
                        low.as_str(),
                        "samples"
                            | "clips"
                            | "projects"
                            | "backup"
                            | "ableton project info"
                            | "ableton folder info"
                            | "remote scripts"
                            | "grooves"
                            | "templates"
                    )
                {
                    continue;
                }
                collect_user_library_presets(&p, depth - 1, seen, name_colors, out);
            } else if p.is_file() {
                if let Some((clean, kind)) = classify_and_clean_ableton_file(&fname) {
                    if matches!(kind.as_str(), "Rack" | "Device" | "M4L" | "Preset") {
                        let key = format!("preset:{}", clean.to_lowercase());
                        if seen.insert(key) {
                            let c_idx = name_colors.get(&clean.to_lowercase()).copied();
                            out.push(CatalogItem {
                                name: clean.clone(),
                                search_query: clean,
                                sub: "User Library".to_string(),
                                kind,
                                vendor: None,
                                dev_id: None,
                                uri: None,
                                color_index: c_idx,
                                color_hex: c_idx.map(|c| ABLETON_COLOR_HEX[c as usize].to_string()),
                            });
                        }
                    }
                }
            }
        }
    }
}

pub fn build_local_catalog(custom_user_library: Option<&str>) -> Vec<CatalogItem> {
    let db_plugins = load_ableton_plugins_db();
    let user_lib = find_ableton_user_library(custom_user_library);

    let mut xmp_files = Vec::new();
    let mut seen_xmps = HashSet::new();
    if let Some(ref lib_path) = user_lib {
        find_ableton_folder_info_xmps(lib_path, 4, &mut xmp_files, &mut seen_xmps);
    }

    let mut dev_id_colors: HashMap<String, u8> = HashMap::new();
    let mut name_colors: HashMap<String, u8> = HashMap::new();
    let mut xmp_file_items: Vec<(String, String, u8)> = Vec::new();

    for xmp in &xmp_files {
        if let Ok(content) = fs::read_to_string(xmp) {
            let resource = extract_tag_value(&content, "ablFR:resource").unwrap_or_default();
            if resource.eq_ignore_ascii_case("plugin") || content.contains("<ablFR:deviceId>") {
                if let Some(dev_id) = extract_tag_value(&content, "ablFR:deviceId") {
                    let colors = extract_colors_from_block(&content);
                    if let Some(&first_c) = colors.first() {
                        dev_id_colors
                            .entry(dev_id.to_lowercase())
                            .or_insert(first_c);
                    }
                }
                continue;
            }
            if content.contains("<ablFR:items>") {
                for block in extract_top_level_rdf_li_blocks(&content) {
                    if let Some(raw_path) = extract_tag_value(block, "ablFR:filePath") {
                        let colors = extract_colors_from_block(block);
                        if let Some(&first_c) = colors.first() {
                            if let Some((clean, kind)) = classify_and_clean_ableton_file(&raw_path) {
                                name_colors
                                    .entry(clean.to_lowercase())
                                    .or_insert(first_c);
                                xmp_file_items.push((clean, kind, first_c));
                            }
                        }
                    }
                }
            }
        }
    }

    let mut out: Vec<CatalogItem> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 1. Ableton Live-plugins-*.db plugins
    if !db_plugins.is_empty() {
        let has_any_enabled = db_plugins.iter().any(|p| p.enabled);
        let mut by_key: HashMap<String, usize> = HashMap::new();

        for rec in &db_plugins {
            if has_any_enabled && !rec.enabled {
                continue;
            }
            let dev_key = rec.dev_identifier.to_lowercase();
            let name_key = format!(
                "plugin:{}::{}",
                rec.vendor.to_lowercase(),
                rec.name.to_lowercase()
            );
            let c_idx = dev_id_colors
                .get(&dev_key)
                .copied()
                .or_else(|| name_colors.get(&rec.name.to_lowercase()).copied());

            let item = CatalogItem {
                name: rec.name.clone(),
                search_query: rec.name.clone(),
                sub: rec.vendor.clone(),
                kind: rec.format.clone(),
                vendor: Some(rec.vendor.clone()),
                dev_id: Some(rec.dev_identifier.clone()),
                uri: None,
                color_index: c_idx,
                color_hex: c_idx.map(|c| ABLETON_COLOR_HEX[c as usize].to_string()),
            };

            if let Some(&idx) = by_key.get(&name_key) {
                if item.kind.starts_with("VST3") && !out[idx].kind.starts_with("VST3") {
                    out[idx] = item;
                } else if out[idx].color_index.is_none() && item.color_index.is_some() {
                    out[idx].color_index = item.color_index;
                    out[idx].color_hex = item.color_hex;
                }
            } else {
                by_key.insert(name_key, out.len());
                seen.insert(format!("name:{}", rec.name.to_lowercase()));
                out.push(item);
            }
        }
    }

    // 2. XMP tagged racks/presets/devices (skip plugin binaries already indexed from Live DB)
    for (clean, kind, c_idx) in xmp_file_items {
        let low = clean.to_lowercase();
        let is_plugin_binary = matches!(kind.as_str(), "VST3" | "AU" | "VST2");
        if is_plugin_binary && seen.contains(&format!("name:{}", low)) {
            continue;
        }
        let key = format!("preset:{}", low);
        if seen.insert(key) {
            out.push(CatalogItem {
                name: clean.clone(),
                search_query: clean,
                sub: if is_plugin_binary {
                    "Plugin".to_string()
                } else {
                    "User Library".to_string()
                },
                kind,
                vendor: None,
                dev_id: None,
                uri: None,
                color_index: Some(c_idx),
                color_hex: Some(ABLETON_COLOR_HEX[c_idx as usize].to_string()),
            });
        }
    }

    // 3. Ableton stock devices
    for &(name, kind) in STOCK_DEVICES {
        let low = name.to_lowercase();
        let c_idx = name_colors.get(&low).copied();
        if seen.insert(format!("stock:{}", low)) {
            out.push(CatalogItem {
                name: name.to_string(),
                search_query: name.to_string(),
                sub: "Ableton".to_string(),
                kind: kind.to_string(),
                vendor: Some("Ableton".to_string()),
                dev_id: None,
                uri: None,
                color_index: c_idx,
                color_hex: c_idx.map(|c| ABLETON_COLOR_HEX[c as usize].to_string()),
            });
        }
    }

    // 4. User Library racks / presets / M4L
    if let Some(ref lib_path) = user_lib {
        collect_user_library_presets(lib_path, 4, &mut seen, &name_colors, &mut out);
    }

    out.sort_by(|a, b| {
        b.color_index
            .is_some()
            .cmp(&a.color_index.is_some())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// Single-flight cached catalog lookup (prevents concurrent full DB+XMP rescans on fast typing).
pub fn get_or_build_local_catalog(state: &AppState) -> Vec<CatalogItem> {
    {
        let cache = lock_unpoison(&state.catalog_cache);
        if let Some((built_at, items)) = cache.as_ref() {
            if built_at.elapsed() < Duration::from_secs(120) {
                return items.clone();
            }
        }
    }

    let _build_guard = lock_unpoison(&state.catalog_build_lock);
    // Double-check after acquiring build lock
    {
        let cache = lock_unpoison(&state.catalog_cache);
        if let Some((built_at, items)) = cache.as_ref() {
            if built_at.elapsed() < Duration::from_secs(120) {
                return items.clone();
            }
        }
    }

    let custom_lib = lock_unpoison(&state.config).ableton_user_library.clone();
    let built = build_local_catalog(custom_lib.as_deref());
    *lock_unpoison(&state.catalog_cache) = Some((Instant::now(), built.clone()));
    built
}
