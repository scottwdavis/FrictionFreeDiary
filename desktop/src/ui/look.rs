use chrono::{DateTime, Local, NaiveDate, TimeZone};
use dioxus::prelude::*;
use frictionfree_diary::store::Store;

/// The phone app's themes, by the names used in style.css.
pub const THEMES: [(&str, &str); 8] = [
    ("windows", "Match Windows"),
    ("paper", "Paper White"),
    ("sepia", "Warm Sepia"),
    ("rose", "Rose Quartz"),
    ("obsidian", "Obsidian Slate"),
    ("forest", "Forest Pine"),
    ("nordic", "Nordic Frost"),
    ("oled", "OLED Black"),
];
pub const FONTS: [(&str, &str); 3] = [("sans", "Modern Sans"), ("serif", "Classic Book (Serif)"), ("mono", "Clean Monospace")];
pub const SIZES: [(&str, &str); 4] = [("0.85", "Compact"), ("1", "Standard"), ("1.15", "Large"), ("1.3", "Extra Large")];

/// The phone app's entry colors.
pub const COLORS: [(&str, &str); 9] = [
    ("#00000000", "No color"),
    ("#2E7D32", "Emerald Green"),
    ("#1565C0", "Ocean Blue"),
    ("#E65100", "Sunset Orange"),
    ("#6A1B9A", "Lavender Purple"),
    ("#C2185B", "Cherry Rose"),
    ("#F57F17", "Amber Gold"),
    ("#00695C", "Teal Calm"),
    ("#37474F", "Slate Grey"),
];

/// A color to show, or none if the entry has no color. Checked, because it goes into a style.
pub fn visible_color(hex: &str) -> Option<String> {
    let digits = hex.strip_prefix('#')?;
    let valid = matches!(digits.len(), 6 | 8) && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    match digits.len() {
        6 if valid => Some(hex.to_string()),
        // Android puts the opacity first.
        8 if valid && !digits.starts_with("00") => Some(format!("#{}", &digits[2..])),
        _ => None,
    }
}

#[derive(Clone, PartialEq)]
pub struct Look {
    pub theme: String,
    pub font: String,
    pub size: String,
}

impl Look {
    pub fn load(store: &Store) -> Self {
        let setting = |name: &str, choices: &[(&str, &str)], default: &str| {
            let saved = store.setting(name).ok().flatten();
            saved.filter(|value| choices.iter().any(|(id, _)| id == value)).unwrap_or_else(|| default.into())
        };
        Look { theme: setting("theme", &THEMES, "windows"), font: setting("font", &FONTS, "sans"), size: setting("size", &SIZES, "1") }
    }

    pub fn save(&self, store: &Store) -> rusqlite::Result<()> {
        store.set("theme", Some(&self.theme))?;
        store.set("font", Some(&self.font))?;
        store.set("size", Some(&self.size))
    }
}

pub fn local(time: i64) -> DateTime<Local> {
    Local.timestamp_millis_opt(time).single().unwrap_or_default()
}

pub fn day_of(time: i64) -> NaiveDate {
    local(time).date_naive()
}

pub fn clock(time: i64) -> String {
    local(time).format("%-I:%M %p").to_string()
}

pub fn full_date(time: i64) -> String {
    local(time).format("%A, %B %-d, %Y at %-I:%M %p").to_string()
}

#[component]
pub fn Icon(name: &'static str) -> Element {
    let path = match name {
        "plus" => "M12 5v14M5 12h14",
        "search" => "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14ZM16 16l4.5 4.5",
        "all" => "M5 6h14M5 12h14M5 18h9",
        "heart" => "M12 20s-7.5-4.6-7.5-10.2A4.3 4.3 0 0 1 12 7a4.3 4.3 0 0 1 7.5 2.8C19.500 15.400 12 20 12 20Z",
        "archive" => "M4 5h16v4H4zM5.500 9v10h13V9M10 13h4",
        "pin" => "M9 4h6l-1 6 3 3.500H7L10 10zM12 13.500V20",
        "trash" => "M5 7h14M10 7V4.500h4V7M7 7l1 12.500h8L17 7",
        "history" => "M4.500 12a7.500 7.500 0 1 0 2.500-5.600L4.500 8.500M4.500 4.500v4h4M12 8v4.500l3 1.700",
        "edit" => "M5 19l1-4L16.500 4.500l3 3L9 18zM14 7l3 3",
        "settings" => "M5 7h8M17 7h2M5 17h2M11 17h8M15 5v4M9 15v4",
        "left" => "M14.500 6 8.500 12l6 6",
        "right" => "M9.500 6l6 6-6 6",
        "place" => "M12 21s6.500-5.700 6.500-11a6.500 6.500 0 0 0-13 0C5.500 15.300 12 21 12 21ZM12 7.800a2.200 2.200 0 1 0 0 4.400 2.200 2.200 0 0 0 0-4.400Z",
        "photo" => "M4 5h16v14H4zM4 16l4.500-4.500L13 16l3-3 4 4M15 9h.01",
        "check" => "M5 12.500l4.500 4.500L19 7.500",
        _ => "M6 6l12 12M18 6 6 18",
    };
    rsx! {
        svg { class: "icon", view_box: "0 0 24 24", "aria-hidden": "true", path { d: path } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_only_real_colors() {
        assert_eq!(visible_color("#00000000"), None);
        assert_eq!(visible_color("#2E7D32"), Some("#2E7D32".into()));
        assert_eq!(visible_color("#FF2E7D32"), Some("#2E7D32".into()));
        assert_eq!(visible_color("red;background:url(x)"), None);
    }
}
