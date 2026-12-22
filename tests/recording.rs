//! What Plex is recorded over and an install is not: the preferences its image's first run
//! starts from, with GDM turned off and nothing else.

use toml::{Table, Value};

/// Where Plex keeps its preferences, beneath the configuration directory it runs with.
const PREFERENCES: &str = "Library/Application Support/Plex Media Server/Preferences.xml";

/// The preferences the image's first run writes where it finds none.
const FIRST_RUN: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Preferences/>\n";

/// The one preference a recording adds to them.
const ADDED: &str = " GdmEnabled=\"0\"";

fn read(name: &str) -> String {
    std::fs::read_to_string(format!("{}/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap_or_default()
}

fn plex() -> Table {
    read("plugin.toml")
        .parse::<Table>()
        .ok()
        .and_then(|manifest| manifest.get("service").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|service| service.as_table().cloned())
        .find(|service| service.get("id").and_then(Value::as_str) == Some("plex"))
        .unwrap_or_default()
}

#[test]
fn plex_is_recorded_over_its_first_run_preferences_with_gdm_turned_off_alone() {
    let recorded = plex()
        .get("recorded_files")
        .and_then(Value::as_table)
        .cloned()
        .unwrap_or_default();
    let file = recorded.get(PREFERENCES).and_then(Value::as_str);
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(file, Some("recording/plex/Preferences.xml"));

    let written = read(file.unwrap_or_default());
    assert_eq!(
        written,
        FIRST_RUN.replace("<Preferences/>", &format!("<Preferences{ADDED}/>"))
    );
}

#[test]
fn plex_ships_no_starting_preferences_for_an_install() {
    assert!(plex().get("recorded_replacements").is_none());
    assert!(!std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("config")
        .exists());
}
