//! Saved filters: names for queries ("HK dining" -> `cat:dining ccy:hkd`),
//! the same file and server setting as the GPUI app's (desktop/app/src/
//! filterbar.rs), so both apps share them.
//!
//! They live in the server's user settings (key `filters`, shared by every
//! device) when the server keeps settings, else in `filters.toml` next to
//! theme.toml, or in `$ANSER_DESKTOP_FILTERS` (dev and screenshots). The
//! demo only ever uses the file: its server answers no write.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedFilter {
    pub name: String,
    pub query: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedFilters {
    #[serde(rename = "filter")]
    pub filters: Vec<SavedFilter>,
}

/// The user_settings key.
pub const FILTERS_KEY: &str = "filters";

pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("ANSER_DESKTOP_FILTERS") {
        return PathBuf::from(p);
    }
    dirs::config_dir().unwrap_or_default().join("anser").join("filters.toml")
}

impl SavedFilters {
    pub fn load() -> Self {
        if !crate::store::demo()
            && let Some(v) = anser_core::user_settings::get(FILTERS_KEY)
        {
            return serde_json::from_value(v).unwrap_or_default();
        }
        std::fs::read_to_string(path()).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    /// True when it went to the server, which hasn't answered yet.
    pub fn save(&self) -> Result<bool, String> {
        let json = serde_json::to_value(self).map_err(|e| e.to_string())?;
        if !crate::store::demo() && anser_core::user_settings::save(FILTERS_KEY, json) {
            return Ok(true);
        }
        let p = path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, toml::to_string(self).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(false)
    }

    /// Add `name`, or replace the filter saved under it (names ignore case).
    pub fn put(&mut self, name: &str, query: &str) {
        let name = name.trim();
        match self.filters.iter_mut().find(|f| f.name.eq_ignore_ascii_case(name)) {
            Some(f) => f.query = query.to_string(),
            None => self.filters.push(SavedFilter { name: name.to_string(), query: query.to_string() }),
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.filters.retain(|f| f.name != name);
    }
}

#[cfg(test)]
mod tests {
    use super::SavedFilters;

    #[test]
    fn put_replaces_by_name_and_the_file_is_the_gpui_apps() {
        let mut s = SavedFilters::default();
        s.put("HK dining", "cat:dining ccy:hkd");
        s.put(" hk dining ", "cat:dining");
        s.put("Not rent", "-cat:rent");
        assert_eq!(s.filters.len(), 2);
        let txt = toml::to_string(&s).unwrap();
        assert!(txt.contains("[[filter]]"));
        assert_eq!(toml::from_str::<SavedFilters>(&txt).unwrap(), s);
        s.remove("Not rent");
        assert_eq!(s.filters.len(), 1);
    }
}
