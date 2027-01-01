//! The document with the samples shared with the Java and .NET versions (tests/settings-samples: see
//! its README.md), and the file

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;

use serde_json::json;

use super::*;
use crate::config::{CustomTableError, CustomTableState, custom_table_texts};
use crate::remap::{MappingStopped, RemapChoice, RemapMaps, RemapTarget, RemapTargets};
use crate::sender::MouseButton;

const LANG: UiLanguage = UiLanguage::En;

fn samples(kind: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/settings-samples").join(kind);
    let samples: Vec<_> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    assert!(samples.len() > 20);
    samples
}

fn json_of(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn parse_sample(sample: &Path) -> Result<Document, LoadError> {
    let path = sample.join(FILE_NAME);
    let text = atomic_file::decode(&fs::read(&path).unwrap())
        .map_err(|err| LoadError::NotRead { path: path.clone(), error: err.to_string() })?;
    Document::parse(&path, &text)
}

/// The same contents, in any order of the keys. A multiplier by its value (1 and 1.0).
fn assert_same(path: &str, expected: &Value, actual: &Value) {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            let keys = |o: &Map<String, Value>| o.keys().cloned().collect::<BTreeSet<_>>();
            assert_eq!(keys(e), keys(a), "{path}");
            e.iter().for_each(|(key, value)| assert_same(&format!("{path}/{key}"), value, &a[key]));
        }
        (Value::Array(e), Value::Array(a)) => {
            assert_eq!(e.len(), a.len(), "{path}: {expected} {actual}");
            e.iter().zip(a).enumerate().for_each(|(i, (e, a))| assert_same(&format!("{path}/{i}"), e, a));
        }
        (Value::Number(e), Value::Number(a)) if path.contains("ultiplier") => {
            assert_eq!(e.as_f64(), a.as_f64(), "{path}");
        }
        _ => assert_eq!(expected, actual, "{path}"),
    }
}

#[test]
fn the_files_of_an_older_version_are_migrated_as_in_the_samples() {
    for sample in samples("migrate") {
        let name = sample.display().to_string();
        let dir = tempfile::tempdir().unwrap();
        let old: Vec<_> = fs::read_dir(sample.join("old")).unwrap().map(|entry| entry.unwrap().path()).collect();
        assert!(!old.is_empty(), "{name}");
        let copy_of = |file: &Path| dir.path().join(file.file_name().unwrap());
        for file in &old {
            fs::write(copy_of(file), fs::read(file).unwrap()).unwrap();
        }
        let expected = sample.join(FILE_NAME);
        let migrated = old_settings::migrate(dir.path()).unwrap();
        assert_eq!(migrated.is_some(), expected.exists(), "{name}");
        if let Some(document) = migrated {
            assert_same(&name, &json_of(&expected), &document.root.into());
        }
        // The old ones are only read
        for file in &old {
            assert_eq!(fs::read(file).unwrap(), fs::read(copy_of(file)).unwrap(), "{name}");
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), old.len(), "{name}");
    }
}

fn entries(list: &ProgramList) -> Value {
    list.entries().collect()
}

fn check_profile(name: &str, expected: &Value, document: &Document, profile: &str) {
    let none = Map::new();
    let settings = document.settings(profile).unwrap_or(&none);
    let mut values = Config::default_for_language(LANG).to_settings();
    for (key, value) in expected["settings"].as_object().unwrap() {
        assert!(values.insert(key.clone(), value.clone()).is_some(), "{name}: {key}");
    }
    assert_same(name, &values.into(), &Config::from_settings(settings, LANG).to_settings().into());

    let listed = |key: &str, defaults: Value| expected.get(key).cloned().unwrap_or(defaults);
    let programs: Value = document
        .list(profile, ListKind::Programs)
        .programs()
        .map(|(entry, overrides)| {
            let mut program = Map::from_iter([(PROGRAM.to_owned(), entry.into())]);
            overrides.write(&mut program);
            Value::from(program)
        })
        .collect();
    assert_same(name, &listed("programs", json!([])), &programs);
    assert_same(name, &listed("exclusions", json!([])), &entries(&document.list(profile, ListKind::Exclusions)));
    let hscroll = listed("hscroll", entries(ListKind::HScroll.defaults()));
    assert_same(name, &hscroll, &entries(&document.list(profile, ListKind::HScroll)));

    let table = match CustomTableState::from_settings(settings) {
        CustomTableState::NotWritten => Value::Null,
        CustomTableState::Loaded { thresholds, multipliers } => {
            json!({ "thresholds": thresholds, "multipliers": multipliers })
        }
        CustomTableState::Invalid(error) => {
            let error = match error {
                CustomTableError::MissingPair => "oneMissing",
                CustomTableError::ParseError => "notNumbers",
                CustomTableError::LengthMismatch => "lengthsDiffer",
                CustomTableError::InvalidThresholds => "thresholdsInvalid",
                CustomTableError::InvalidMultipliers => "multipliersInvalid",
            };
            let (thresholds, multipliers) = custom_table_texts(settings);
            json!({ "error": error, "texts": [thresholds, multipliers] })
        }
    };
    assert_same(name, &listed("customTable", Value::Null), &table);
}

fn with_targets(mut object: Value, targets: RemapTargets) -> Value {
    for (key, target) in crate::remap::BUTTON_KEYS.into_iter().zip(targets) {
        if target != RemapTarget::NoChange {
            object[key] = target.name().into();
        }
    }
    object
}

#[test]
fn the_values_used_are_those_of_the_samples() {
    let default_remap = json_of(&samples("read")[0].with_file_name("defaults").join("expected.json"))["remap"].take();
    for sample in samples("read") {
        let name = sample.display().to_string();
        let expected = json_of(&sample.join("expected.json"));
        let document = match (parse_sample(&sample), expected.get("error")) {
            (Ok(document), None) => document,
            (Err(LoadError::NewerVersion), Some(error)) if error == "newerVersion" => continue,
            (Err(LoadError::NotRead { .. }), Some(error)) if error == "notRead" => continue,
            (result, _) => panic!("{name}: {result:?}"),
        };
        let profiles = expected["profiles"].as_object().unwrap();
        let names = document.profile_names();
        assert_eq!(profiles.keys().collect::<BTreeSet<_>>(), names.iter().collect(), "{name}");
        for (profile, expected) in profiles {
            check_profile(&name, expected, &document, profile);
        }
        if let Some(expected) = expected.get("names") {
            assert_eq!(*expected, json!(names), "{name}");
        }
        for (given, found) in expected.get("find").and_then(Value::as_object).into_iter().flatten() {
            assert_eq!(found.as_str(), find_profile(&names, given), "{name}: {given}");
        }

        let remap = document.remap().map_or_else(
            || json!("invalid"),
            |remap| with_targets(json!({ "enabled": remap.enabled }), remap.targets()),
        );
        assert_same(&name, expected.get("remap").unwrap_or(&default_remap), &remap);
        let devices = document.devices();
        // Of a trigger that takes no button
        let maps = RemapMaps::of(document.remap().unwrap_or_default(), &devices, crate::config::Trigger::None);
        let devices: Value = devices
            .iter()
            .map(|device| {
                let map = maps.device(&device.id);
                let (remap, targets) = match map.map(|map| (map.stopped, map.mapping)) {
                    None => ("common", RemapTargets::default()),
                    Some((Some(MappingStopped::InvalidFile), _)) => ("invalid", RemapTargets::default()),
                    Some((_, mapping)) if mapping.choice == RemapChoice::Off => ("none", RemapTargets::default()),
                    Some((_, mapping)) => ("own", mapping.targets()),
                };
                with_targets(json!({ "id": device.id, "scroll": device.is_scroll, "remap": remap }), targets)
            })
            .collect();
        assert_same(&name, expected.get("devices").unwrap_or(&json!([])), &devices);
    }
}

fn change(document: &mut Document, change: &Value) {
    let text = |name: &str| change[name].as_str().unwrap();
    let kind = || ListKind::ALL.into_iter().find(|kind| kind.key() == text("list")).unwrap();
    let change_list = |document: &mut Document, kind, change: &dyn Fn(&mut ProgramList)| {
        let mut list = document.list(text("profile"), kind);
        change(&mut list);
        document.set_list(text("profile"), kind, &list);
    };
    let targets = || -> RemapTargets {
        MouseButton::ALL.map(|button| {
            let target = change.get(crate::remap::BUTTON_KEYS[button.index()]);
            target.map_or(RemapTarget::NoChange, |target| RemapTarget::from_name(target.as_str().unwrap()).unwrap())
        })
    };
    match text("change") {
        "setting" => document.set_settings(text("profile"), [(text("name").to_owned(), change["value"].clone())]),
        "customTable" => {
            let thresholds: Vec<i32> = serde_json::from_value(change["thresholds"].clone()).unwrap();
            let multipliers: Vec<f64> = serde_json::from_value(change["multipliers"].clone()).unwrap();
            document.set_custom_table(text("profile"), &thresholds, &multipliers);
        }
        "reset" => document.reset_profile(text("profile")),
        "addProfile" => document.add_profile(text("from"), text("profile")),
        "removeProfile" => document.remove_profile(text("profile")),
        "addProgram" => change_list(document, kind(), &|list| {
            list.add(text("program"));
        }),
        "removeProgram" => change_list(document, kind(), &|list| {
            list.remove(text("program"));
        }),
        "programSetting" => {
            assert_eq!(text("name"), keys::VERTICAL_SCROLL_SPEED);
            let speed = change["value"].as_i64().map(|n| n as i32);
            change_list(document, ListKind::Programs, &|list| {
                list.update(text("program"), |overrides| overrides.vertical_scroll_speed = speed);
            });
        }
        "scroll" => document.set_scroll(text("device"), change["value"].as_bool().unwrap()),
        "removeDevice" => document.remove_device(text("device")),
        "remap" => document.set_remap(&RemapConfig::new(change["enabled"].as_bool().unwrap(), targets())),
        "deviceRemap" => {
            let choice = match text("remap") {
                "common" => RemapChoice::Common,
                "own" => RemapChoice::Own,
                "none" => RemapChoice::Off,
                choice => panic!("unknown: {choice}"),
            };
            document.set_device_remap(text("device"), &DeviceMapping::new(choice, targets()));
        }
        name => panic!("unknown change: {name}"),
    }
}

#[test]
fn only_what_is_changed_is_written_as_in_the_samples() {
    for sample in samples("store") {
        let mut document = parse_sample(&sample).unwrap();
        for one in json_of(&sample.join("changes.json")).as_array().unwrap() {
            change(&mut document, one);
        }
        let stored = Document::parse(&sample, &document.to_text()).unwrap();
        assert_same(&sample.display().to_string(), &json_of(&sample.join("expected.json")), &stored.root.into());
    }
}

// The file

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self) -> PathBuf {
        self.0.path().join(FILE_NAME)
    }

    fn backup(&self) -> PathBuf {
        self.0.path().join(format!("{FILE_NAME}.replace-backup"))
    }

    fn old(&self) -> PathBuf {
        self.0.path().join(".W10Wheel.properties")
    }

    fn file(&self) -> SettingsFile {
        SettingsFile::new(Some(self.0.path().to_owned()))
    }

    fn loaded(&self) -> SettingsFile {
        let mut file = self.file();
        file.load().unwrap();
        file
    }

    fn text(&self) -> String {
        fs::read_to_string(self.path()).unwrap()
    }

    fn set_readonly(&self, readonly: bool) {
        let mut permissions = fs::metadata(self.path()).unwrap().permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(self.path(), permissions).unwrap();
    }
}

fn set_speed(document: &mut Document, speed: i32) {
    document.set_settings(DEFAULT_PROFILE, [(keys::VERTICAL_SCROLL_SPEED.to_owned(), speed.into())]);
}

fn speed(document: &Document) -> i32 {
    document.settings(DEFAULT_PROFILE).map_or(100, |settings| Config::from_settings(settings, LANG).vertical_scroll_speed)
}

#[test]
fn nothing_is_written_before_the_first_change() {
    let dir = Dir::new();
    let mut file = dir.loaded();
    file.store();
    assert!(!dir.path().exists() && file.writes() == 0 && !file.is_unstored());
    set_speed(file.document_mut(), 50);
    assert!(file.is_unstored());
    file.store();
    assert!(!file.is_unstored() && file.writes() == 1);
    assert_eq!(speed(dir.loaded().document()), 50);
    // In UTF-8 without a BOM, the texts as they are
    file.document_mut().add_profile(DEFAULT_PROFILE, "日本語");
    file.store();
    assert!(dir.text().starts_with('{') && dir.text().contains("\"日本語\""));
}

#[test]
fn a_change_that_cannot_be_stored_is_stored_with_the_next_one() {
    let dir = Dir::new();
    let mut file = dir.loaded();
    set_speed(file.document_mut(), 50);
    file.store();
    let before = dir.text();
    dir.set_readonly(true);
    set_speed(file.document_mut(), 60);
    file.store();
    assert!(file.store_error().is_some() && file.is_unstored() && speed(file.document()) == 60);
    // All or nothing
    assert!(file.try_store(|document| document.add_profile(DEFAULT_PROFILE, "Test")).is_err());
    assert_eq!(file.document().profile_names(), [DEFAULT_PROFILE]);
    assert_eq!(dir.text(), before);
    // Undone: nothing left to store
    set_speed(file.document_mut(), 50);
    file.store();
    assert!(file.store_error().is_none() && !file.is_unstored());

    set_speed(file.document_mut(), 60);
    file.store();
    dir.set_readonly(false);
    file.try_store(|document| document.add_profile(DEFAULT_PROFILE, "Test")).unwrap();
    assert!(file.store_error().is_none() && !file.is_unstored());
    let read = dir.loaded();
    assert!(speed(read.document()) == 60 && read.document().profile_names() == [DEFAULT_PROFILE, "Test"]);
}

#[test]
fn nothing_is_stored_while_the_file_cannot_be_read() {
    let dir = Dir::new();
    for text in ["{", r#"{ "version": 2 }"#] {
        fs::write(dir.path(), text).unwrap();
        // Not migrated either
        fs::write(dir.old(), "verticalScrollSpeed=70").unwrap();
        let mut file = dir.file();
        let error = file.load().unwrap_err();
        assert_eq!(error == LoadError::NewerVersion, text.contains('2'));
        assert_eq!(file.load_error(), Some(&error));
        set_speed(file.document_mut(), 50);
        file.store();
        assert!(file.try_store(|_| ()).is_err() && !file.is_ever_loaded());
        assert_eq!(dir.text(), text);

        // Read again: the changes made meanwhile are lost
        fs::write(dir.path(), r#"{ "version": 1 }"#).unwrap();
        file.load().unwrap();
        assert!(speed(file.document()) == 100 && file.load_error().is_none());
        // Not any more: the document stays
        set_speed(file.document_mut(), 60);
        file.store();
        fs::write(dir.path(), text).unwrap();
        assert!(file.load().is_err() && file.is_ever_loaded() && !file.is_loaded());
        assert_eq!(speed(file.document()), 60);
    }
}

#[test]
fn the_files_of_an_older_version_are_migrated_once() {
    let dir = Dir::new();
    fs::write(dir.old(), "verticalScrollSpeed=70").unwrap();
    // Before the lock: nothing is written
    assert_eq!(speed(&dir.file().peek().unwrap()), 70);
    assert!(!dir.path().exists());
    let file = dir.loaded();
    assert!(dir.path().exists() && file.writes() == 1 && !file.is_unstored());
    fs::write(dir.old(), "verticalScrollSpeed=80").unwrap();
    assert_eq!(speed(dir.loaded().document()), 70);
    // Deleted: again
    fs::remove_file(dir.path()).unwrap();
    assert_eq!(speed(dir.loaded().document()), 80);

    // One that cannot be read
    fs::remove_file(dir.path()).unwrap();
    let locked = OpenOptions::new().read(true).share_mode(0).open(dir.old()).unwrap();
    assert!(matches!(dir.file().load(), Err(LoadError::NotRead { path, .. }) if path == dir.old()));
    drop(locked);
    assert!(!dir.path().exists());
}

#[test]
fn a_migration_that_cannot_be_written_is_with_the_next_change_whatever_it_is() {
    let dir = Dir::new();
    fs::write(dir.old(), "verticalScrollSpeed=70").unwrap();
    let mut file = dir.file();
    // Its backup cannot be replaced nor the file made: a folder is in its place
    fs::create_dir(dir.path()).unwrap();
    assert!(file.load().is_err());
    fs::remove_dir(dir.path()).unwrap();
    file.load().unwrap();
    fs::remove_file(dir.path()).unwrap();
    // As after a migration not written
    file.stored = None;
    set_speed(file.document_mut(), 50);
    set_speed(file.document_mut(), 70);
    file.store();
    assert_eq!(speed(dir.loaded().document()), 70);
}

#[test]
fn a_backup_left_alone_has_the_last_settings() {
    let dir = Dir::new();
    fs::write(dir.old(), "verticalScrollSpeed=70").unwrap();
    fs::write(dir.backup(), Document::with(json!({ "profiles": { "Default": { "settings": { "verticalScrollSpeed": 50 } } } })).to_text()).unwrap();
    assert_eq!(speed(&dir.file().peek().unwrap()), 50);
    assert!(!dir.path().exists());

    // It cannot be renamed: neither migrated nor stored, and the backup stays
    let open = OpenOptions::new().read(true).share_mode(1 | 2).open(dir.backup()).unwrap();
    let mut file = dir.file();
    assert!(file.load().is_err());
    file.store();
    assert!(!dir.path().exists() && dir.backup().exists());
    drop(open);
    file.load().unwrap();
    assert!(speed(file.document()) == 50 && dir.path().exists() && !dir.backup().exists());

    // Beside the file: deleted, and the file read even if it cannot be
    fs::write(dir.backup(), "old").unwrap();
    let open = OpenOptions::new().read(true).share_mode(1 | 2).open(dir.backup()).unwrap();
    assert_eq!(speed(dir.loaded().document()), 50);
    assert!(dir.backup().exists());
    drop(open);
    dir.loaded();
    assert!(!dir.backup().exists());
}

#[test]
fn without_a_folder_nothing_is_stored() {
    let mut file = SettingsFile::new(None);
    assert!(file.load().is_err() && file.peek().is_err());
    file.store();
    assert!(file.try_store(|_| ()).is_err());
}

#[test]
fn the_language_of_the_profile_is_read_before_the_settings() {
    let dir = Dir::new();
    let of = |profile| peek_language(Some(dir.0.path().to_owned()), profile, LANG);
    assert_eq!(of(None), LANG);
    let settings = json!({ "profiles": { "Test": { "settings": { "uiLanguage": "ja" } } } });
    fs::write(dir.path(), Document::with(settings).to_text()).unwrap();
    assert_eq!(of(None), LANG);
    assert_eq!(of(Some("test")), UiLanguage::Ja);
    assert_eq!(of(Some("other")), LANG);
    fs::write(dir.path(), "{").unwrap();
    assert_eq!(of(Some("test")), LANG);
}
