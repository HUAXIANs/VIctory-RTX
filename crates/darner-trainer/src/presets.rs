//! Companion preset loader & user saved locations (`%LOCALAPPDATA%\darner\`).
//!
//! Policy note (`docs/asset-policy.md`): all preset location/name tables live
//! OUTSIDE the repository in `%LOCALAPPDATA%\darner\americas_presets.json` and
//! `%LOCALAPPDATA%\darner\locations.txt`, validated with
//! `darner_core::ensure_outside_repo` before any write.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LocationEntry {
    pub category: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone)]
pub struct NamedHash64 {
    pub name: String,
    pub hash: u64,
}

#[derive(Debug, Clone)]
pub struct NamedHash32 {
    pub name: String,
    pub hash: u32,
}

#[derive(Debug, Default)]
pub struct CompanionPresets {
    pub locations: Vec<LocationEntry>,
    pub location_categories: Vec<String>,
    pub vehicles: Vec<NamedHash64>,
    pub peds: Vec<NamedHash64>,
    pub items: Vec<NamedHash32>,
    pub presets: HashMap<u32, String>,
    pub recipes: HashMap<u32, String>,
    pub weathers: Vec<String>,
    pub clothing: HashMap<u32, String>,
    pub loaded_from_disk: bool,
}

/// Resolves `%LOCALAPPDATA%\darner` (outside the repository).
pub fn data_dir() -> Option<PathBuf> {
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return Some(PathBuf::from(local).join("darner"));
    }
    std::env::var("USERPROFILE").ok().map(|p| PathBuf::from(p).join("AppData").join("Local").join("darner"))
}

pub fn presets_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("americas_presets.json"))
}

pub fn saved_locations_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("locations.txt"))
}

impl CompanionPresets {
    pub fn load() -> Self {
        let Some(path) = presets_path() else {
            return Self::default();
        };
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        match parse_presets_json(&raw) {
            Ok(mut p) => {
                p.loaded_from_disk = true;
                tracing::info!(
                    path = %path.display(),
                    locations = p.locations.len(),
                    vehicles = p.vehicles.len(),
                    peds = p.peds.len(),
                    items = p.items.len(),
                    "trainer companion presets loaded"
                );
                p
            }
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "failed to parse trainer companion presets");
                Self::default()
            }
        }
    }

    pub fn locations_in_category(&self, cat: &str) -> Vec<&LocationEntry> {
        self.locations.iter().filter(|l| l.category == cat).collect()
    }

    pub fn lookup_recipe_name(&self, hash: u32) -> Option<&str> {
        self.recipes.get(&hash).map(String::as_str)
    }

    pub fn lookup_preset_name(&self, hash: u32) -> Option<&str> {
        self.presets.get(&hash).map(String::as_str)
    }

    pub fn lookup_clothing_name(&self, hash: u32) -> Option<&str> {
        self.clothing.get(&hash).map(String::as_str)
    }

    pub fn lookup_vehicle_name(&self, hash: u64) -> Option<&str> {
        self.vehicles.iter().find(|v| v.hash == hash).map(|v| v.name.as_str())
    }
}

/// Loads user-saved locations from `%LOCALAPPDATA%\darner\locations.txt` (`x y z [label]`).
pub fn load_saved_locations() -> Vec<LocationEntry> {
    let Some(path) = saved_locations_path() else {
        return Vec::new();
    };
    load_saved_locations_from(&path)
}

pub fn load_saved_locations_from(path: &Path) -> Vec<LocationEntry> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(4, char::is_whitespace).filter(|s| !s.is_empty());
        let (Some(xs), Some(ys), Some(zs)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(x), Ok(y), Ok(z)) = (xs.parse::<f32>(), ys.parse::<f32>(), zs.parse::<f32>()) else {
            continue;
        };
        let label = parts
            .next()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("#{}: {:.0}, {:.0}, {:.0}", idx + 1, x, y, z));
        out.push(LocationEntry { category: "Saved".to_string(), name: label, x, y, z });
    }
    out
}

/// Appends a saved location line to `%LOCALAPPDATA%\darner\locations.txt` (enforcing outside-repo).
pub fn append_saved_location(x: f32, y: f32, z: f32, label: Option<&str>) -> Result<PathBuf, String> {
    let path = saved_locations_path().ok_or_else(|| "LOCALAPPDATA not set".to_string())?;
    append_saved_location_to(&path, x, y, z, label)?;
    Ok(path)
}

pub fn append_saved_location_to(path: &Path, x: f32, y: f32, z: f32, label: Option<&str>) -> Result<(), String> {
    darner_core::ensure_outside_repo(path).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    match label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(lbl) => writeln!(f, "{x:.2} {y:.2} {z:.2} {lbl}").map_err(|e| e.to_string())?,
        None => writeln!(f, "{x:.2} {y:.2} {z:.2}").map_err(|e| e.to_string())?,
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency JSON parser for `americas_presets.json`.
// ---------------------------------------------------------------------------

struct Json<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Json<'a> {
    fn new(s: &'a str) -> Self {
        Self { bytes: s.as_bytes(), pos: 0 }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, ch: u8) -> Result<(), String> {
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&ch) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at {}", ch as char, self.pos))
        }
    }

    fn parse_str(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                let esc = *self.bytes.get(self.pos).ok_or("eof in escape")?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = std::str::from_utf8(self.bytes.get(self.pos..self.pos + 4).ok_or("eof in \\u")?)
                            .map_err(|_| "bad utf8")?;
                        self.pos += 4;
                        if let Ok(cp) = u32::from_str_radix(hex, 16)
                            && let Some(ch) = char::from_u32(cp)
                        {
                            out.push(ch);
                        }
                    }
                    other => out.push(other as char),
                }
            } else {
                // Fast UTF-8 copy for non-ASCII strings.
                let start = self.pos - 1;
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'"' && self.bytes[self.pos] != b'\\' {
                    self.pos += 1;
                }
                let chunk = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| "bad utf8")?;
                out.push_str(chunk);
            }
        }
        Err("unterminated string".to_string())
    }

    fn parse_f32(&mut self) -> Result<f32, String> {
        self.skip_ws();
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| "bad num")?;
        s.parse::<f32>().map_err(|e| e.to_string())
    }

    fn skip_value(&mut self) -> Result<(), String> {
        match self.peek().ok_or("eof")? {
            b'"' => {
                let _ = self.parse_str()?;
                Ok(())
            }
            b'{' => {
                self.pos += 1;
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    let _ = self.parse_str()?;
                    self.expect(b':')?;
                    self.skip_value()?;
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err("bad object".to_string()),
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value()?;
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err("bad array".to_string()),
                    }
                }
            }
            _ => {
                while self.pos < self.bytes.len() && !matches!(self.bytes[self.pos], b',' | b'}' | b']') {
                    self.pos += 1;
                }
                Ok(())
            }
        }
    }

    fn parse_hash_map32(&mut self) -> Result<HashMap<u32, String>, String> {
        let mut map = HashMap::new();
        self.expect(b'{')?;
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(map);
        }
        loop {
            let k = self.parse_str()?;
            self.expect(b':')?;
            let v = self.parse_str()?;
            if let Ok(h) = u32::from_str_radix(k.trim_start_matches("0x"), 16) {
                map.insert(h, v);
            }
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(map);
                }
                _ => return Err("bad map".to_string()),
            }
        }
    }
}

fn parse_presets_json(raw: &str) -> Result<CompanionPresets, String> {
    let mut j = Json::new(raw);
    let mut out = CompanionPresets::default();
    j.expect(b'{')?;
    if j.peek() == Some(b'}') {
        return Ok(out);
    }
    loop {
        let key = j.parse_str()?;
        j.expect(b':')?;
        match key.as_str() {
            "locations" => {
                j.expect(b'[')?;
                if j.peek() != Some(b']') {
                    loop {
                        j.expect(b'{')?;
                        let mut c = String::new();
                        let mut n = String::new();
                        let (mut x, mut y, mut z) = (0.0f32, 0.0f32, 0.0f32);
                        if j.peek() != Some(b'}') {
                            loop {
                                let fk = j.parse_str()?;
                                j.expect(b':')?;
                                match fk.as_str() {
                                    "c" => c = j.parse_str()?,
                                    "n" => n = j.parse_str()?,
                                    "x" => x = j.parse_f32()?,
                                    "y" => y = j.parse_f32()?,
                                    "z" => z = j.parse_f32()?,
                                    _ => j.skip_value()?,
                                }
                                match j.peek() {
                                    Some(b',') => j.pos += 1,
                                    Some(b'}') => {
                                        j.pos += 1;
                                        break;
                                    }
                                    _ => return Err("bad loc obj".to_string()),
                                }
                            }
                        } else {
                            j.pos += 1;
                        }
                        if !c.is_empty() && !out.location_categories.contains(&c) {
                            out.location_categories.push(c.clone());
                        }
                        out.locations.push(LocationEntry { category: c, name: n, x, y, z });
                        match j.peek() {
                            Some(b',') => j.pos += 1,
                            Some(b']') => {
                                j.pos += 1;
                                break;
                            }
                            _ => return Err("bad loc array".to_string()),
                        }
                    }
                } else {
                    j.pos += 1;
                }
            }
            "vehicles" | "peds" => {
                let is_veh = key == "vehicles";
                j.expect(b'[')?;
                if j.peek() != Some(b']') {
                    loop {
                        j.expect(b'{')?;
                        let mut n = String::new();
                        let mut h = 0u64;
                        if j.peek() != Some(b'}') {
                            loop {
                                let fk = j.parse_str()?;
                                j.expect(b':')?;
                                match fk.as_str() {
                                    "n" => n = j.parse_str()?,
                                    "h" => {
                                        let hs = j.parse_str()?;
                                        h = u64::from_str_radix(hs.trim_start_matches("0x"), 16).unwrap_or(0);
                                    }
                                    _ => j.skip_value()?,
                                }
                                match j.peek() {
                                    Some(b',') => j.pos += 1,
                                    Some(b'}') => {
                                        j.pos += 1;
                                        break;
                                    }
                                    _ => return Err("bad named64".to_string()),
                                }
                            }
                        } else {
                            j.pos += 1;
                        }
                        if h != 0 && !n.is_empty() {
                            let entry = NamedHash64 { name: n, hash: h };
                            if is_veh {
                                out.vehicles.push(entry);
                            } else {
                                out.peds.push(entry);
                            }
                        }
                        match j.peek() {
                            Some(b',') => j.pos += 1,
                            Some(b']') => {
                                j.pos += 1;
                                break;
                            }
                            _ => return Err("bad named64 arr".to_string()),
                        }
                    }
                } else {
                    j.pos += 1;
                }
            }
            "items" => {
                j.expect(b'[')?;
                if j.peek() != Some(b']') {
                    loop {
                        j.expect(b'{')?;
                        let mut n = String::new();
                        let mut h = 0u32;
                        if j.peek() != Some(b'}') {
                            loop {
                                let fk = j.parse_str()?;
                                j.expect(b':')?;
                                match fk.as_str() {
                                    "n" => n = j.parse_str()?,
                                    "h" => {
                                        let hs = j.parse_str()?;
                                        h = u32::from_str_radix(hs.trim_start_matches("0x"), 16).unwrap_or(0);
                                    }
                                    _ => j.skip_value()?,
                                }
                                match j.peek() {
                                    Some(b',') => j.pos += 1,
                                    Some(b'}') => {
                                        j.pos += 1;
                                        break;
                                    }
                                    _ => return Err("bad item".to_string()),
                                }
                            }
                        } else {
                            j.pos += 1;
                        }
                        if h != 0 && !n.is_empty() {
                            out.items.push(NamedHash32 { name: n, hash: h });
                        }
                        match j.peek() {
                            Some(b',') => j.pos += 1,
                            Some(b']') => {
                                j.pos += 1;
                                break;
                            }
                            _ => return Err("bad items arr".to_string()),
                        }
                    }
                } else {
                    j.pos += 1;
                }
            }
            "presets" => out.presets = j.parse_hash_map32()?,
            "recipes" => out.recipes = j.parse_hash_map32()?,
            "clothing" => out.clothing = j.parse_hash_map32()?,
            "weathers" => {
                j.expect(b'[')?;
                if j.peek() != Some(b']') {
                    loop {
                        out.weathers.push(j.parse_str()?);
                        match j.peek() {
                            Some(b',') => j.pos += 1,
                            Some(b']') => {
                                j.pos += 1;
                                break;
                            }
                            _ => return Err("bad weathers".to_string()),
                        }
                    }
                } else {
                    j.pos += 1;
                }
            }
            _ => j.skip_value()?,
        }
        match j.peek() {
            Some(b',') => j.pos += 1,
            Some(b'}') => break,
            _ => return Err("bad top-level json".to_string()),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_presets_json() {
        let json = r#"{"locations":[{"c":"TestCat","n":"Spot A","x":12.5,"y":-45.25,"z":3.0}],"vehicles":[{"n":"car_a","h":"0123456789abcdef"}],"peds":[{"n":"ped_a","h":"fedcba9876543210"}],"items":[{"n":"tool_a","h":"12345678"}],"presets":{"abcdef01":"P1"},"recipes":{"01020304":"R1"},"weathers":["clear"],"clothing":{"11223344":"hat_a"}}"#;
        let p = parse_presets_json(json).unwrap();
        assert_eq!(p.locations.len(), 1);
        assert_eq!(p.location_categories, vec!["TestCat"]);
        assert_eq!(p.vehicles[0].hash, 0x0123_4567_89ab_cdef);
        assert_eq!(p.peds[0].hash, 0xfedc_ba98_7654_3210);
        assert_eq!(p.items[0].hash, 0x1234_5678);
        assert_eq!(p.lookup_preset_name(0xabcd_ef01), Some("P1"));
        assert_eq!(p.lookup_recipe_name(0x0102_0304), Some("R1"));
        assert_eq!(p.lookup_clothing_name(0x1122_3344), Some("hat_a"));
    }
}
