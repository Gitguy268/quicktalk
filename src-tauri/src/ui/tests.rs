//! Drives the real interface without a window, on data in a folder of its own.
use super::*;
use crate::{audio::Recording, store};
use cpui::Key;
use cpui_test::{Harness, Setup};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

struct Folder(std::path::PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn entry(id: &str, kind: &str, title: &str, text: &str) -> Entry {
    Entry {
        id: id.into(),
        kind: kind.into(),
        title: title.into(),
        text: text.into(),
        notes: String::new(),
        summary: String::new(),
        created: chrono::Utc::now().to_rfc3339(),
        duration: 12.,
        status: "done".into(),
        audio: String::new(),
        segments: r#"[{"start":0,"end":2,"speaker":"Microphone","text":"Hello there"}]"#.into(),
    }
}
/// The app with two dictations and a meeting, as an earlier version left them.
fn app() -> (Harness<Main>, Folder) {
    let root = std::env::temp_dir().join(format!("quicktalk-ui-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    store::open(&root).unwrap();
    for e in [
        entry("11111111-a", "dictation", "Groceries", "Buy milk and bread"),
        entry("22222222-b", "dictation", "Letter", "Dear reader"),
        entry(
            "33333333-c",
            "meeting",
            "Planning",
            "We agreed to start on Monday",
        ),
    ] {
        store::save(&root, &e).unwrap();
    }
    let (handle, inbox) = Handle::open(root.clone()).unwrap();
    let mut main = Main::new(handle, inbox, None);
    main.refresh();
    let mut ui = Harness::with(Setup::new().size(1040, 740), main);
    until(&mut ui, |m| m.entries.len() == 3);
    (ui, Folder(root))
}
/// Draws until the threads behind the interface have made `ready` true.
fn until(ui: &mut Harness<Main>, ready: impl Fn(&Main) -> bool) {
    for _ in 0..500 {
        // Not `settle`: a spinner can be turning while the threads are at work.
        ui.frame();
        if ready(&ui.app) {
            ui.settle();
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("nothing happened; the error shown is {:?}", ui.app.error);
}
fn shows(ui: &Harness<Main>, text: &str) -> bool {
    ui.all(Role::Label).iter().any(|e| e.name() == Some(text))
}

#[test]
fn every_page_opens() {
    let (mut ui, _folder) = app();
    assert!(ui.find(Role::Button, "Groceries").is_some());
    assert!(ui.find(Role::Button, "Planning").is_none());
    assert!(shows(&ui, "6 words you didn’t have to type"));
    ui.click(Role::Button, "Meetings");
    ui.settle();
    assert!(ui.find(Role::Button, "Planning").is_some());
    assert!(ui.find(Role::Button, "Import audio").is_some());
    ui.click(Role::Button, "Settings");
    ui.settle();
    for (tab, text) in [
        ("Speech models", "Transcription"),
        (
            "Words & snippets",
            "Say a trigger on its own to insert your saved text.",
        ),
        ("AI & privacy", "Keep original audio"),
        ("Calendars", "Calendar service"),
        ("General", "Hold to talk"),
    ] {
        ui.click(Role::Tab, tab);
        ui.settle();
        assert!(shows(&ui, text), "{tab} does not show {text:?}");
    }
}

#[test]
fn the_keyboard_opens_a_recording() {
    let (mut ui, _folder) = app();
    for _ in 0..40 {
        ui.key(Key::Tab);
        if ui.focused().is_some_and(|e| e.name() == Some("Groceries")) {
            ui.key(Key::Enter);
            ui.settle();
            return assert_eq!(ui.app.selected.as_ref().unwrap().title, "Groceries");
        }
    }
    panic!("Tab never reaches the recording");
}

#[test]
fn settings_are_saved_and_read_back() {
    let (mut ui, folder) = app();
    ui.click(Role::Button, "Settings");
    ui.settle();
    ui.click(Role::Switch, "Hold to talk");
    ui.settle();
    ui.click(Role::Tab, "Words & snippets");
    ui.settle();
    ui.click(Role::TextInput, "New vocabulary word");
    ui.type_text("José");
    ui.key(Key::Enter);
    ui.settle();
    let read = crate::read_settings(&folder.0);
    assert!(read.hold_to_talk);
    assert_eq!(read.vocabulary, ["José"]);
    ui.click(Role::Button, "Remove José");
    ui.settle();
    assert!(crate::read_settings(&folder.0).vocabulary.is_empty());
}

#[test]
fn a_shortcut_that_cannot_work_is_refused() {
    let (mut ui, folder) = app();
    ui.app.config.shortcut = "Banana+Q".into();
    assert!(!ui.app.save());
    assert!(ui.app.error.starts_with("Shortcut unavailable"));
    assert_eq!(
        crate::read_settings(&folder.0).shortcut,
        Settings::default().shortcut
    );
}

#[test]
fn search_finds_words_in_the_text() {
    let (mut ui, _folder) = app();
    ui.click(Role::TextInput, "Search recordings");
    ui.type_text("MILK");
    ui.settle();
    assert!(ui.find(Role::Button, "Groceries").is_some());
    assert!(ui.find(Role::Button, "Letter").is_none());
    ui.type_text("shake");
    ui.settle();
    assert!(ui.find(Role::Heading, "No matching words yet.").is_some());
}

#[test]
fn edits_are_saved_and_survive_a_refresh() {
    let (mut ui, folder) = app();
    ui.click(Role::Button, "Groceries");
    ui.settle();
    ui.app.selected.as_mut().unwrap().text = "Buy oat milk".into();
    let asked = ui.app.asked;
    ui.app.app.emit(Event::Changed);
    until(&mut ui, |m| m.asked > asked && m.selected.is_some());
    std::thread::sleep(Duration::from_millis(100));
    ui.settle();
    assert_eq!(ui.app.selected.as_ref().unwrap().text, "Buy oat milk");
    ui.click(Role::Button, "Save edits");
    until(&mut ui, |m| {
        m.entries.iter().any(|e| e.text == "Buy oat milk")
    });
    assert_eq!(
        store::get(&folder.0, "11111111-a").unwrap().text,
        "Buy oat milk"
    );
}

#[test]
fn deleting_asks_first() {
    let (mut ui, folder) = app();
    ui.click(Role::Button, "Letter");
    ui.settle();
    ui.click(Role::Button, "Delete recording");
    ui.settle();
    ui.click(Role::Button, "Keep it");
    ui.settle();
    assert_eq!(store::list(&folder.0).unwrap().len(), 3);
    ui.app.deleting.clear();
    ui.click(Role::Button, "Delete recording");
    ui.settle();
    // The dialog is on top now, so its button is the one that answers to the name.
    ui.click(Role::Button, "Delete recording");
    until(&mut ui, |m| m.entries.len() == 2);
    assert!(store::get(&folder.0, "22222222-b").is_err());
}

#[test]
fn letting_go_of_the_shortcut_finishes_only_with_hold_to_talk() {
    let (mut ui, folder) = app();
    let handle = ui.app.app.clone();
    let path = folder.0.join("audio/hold.wav");
    let mut recording = entry("hold", "dictation", "New dictation", "");
    recording.status = "recording".into();
    recording.audio = path.to_string_lossy().into();
    store::save(&folder.0, &recording).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    // Stands in for the microphone.
    let worker = std::thread::spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(1.)
    });
    *handle.state().recording.lock().unwrap() = Some(Recording {
        stop: stop.clone(),
        handle: worker,
        id: "hold".into(),
    });

    crate::shortcut(&handle, false);
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !stop.load(Ordering::Relaxed),
        "stopped without hold to talk"
    );

    handle.state().settings.lock().unwrap().hold_to_talk = true;
    crate::shortcut(&handle, false);
    // There is no model here, so the recording is kept and marked for another try.
    until(&mut ui, |m| {
        m.entries
            .iter()
            .any(|e| e.id == "hold" && e.status == "failed")
            && m.phase == Phase::Idle
    });
    assert!(stop.load(Ordering::Relaxed));
}
