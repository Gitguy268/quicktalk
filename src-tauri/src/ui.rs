//! The interface: one window, a pill while recording, and the icon in the menu bar or tray.
use crate::{hub, store::Entry, Event, Handle, Model, Overview, Phase, Settings, Snippet};
use cpui::accesskit::Role;
use cpui::{
    Align, App, AppControl, Appearance, Bitmap, Color, Edges, FileDialog, IconName, Key, Options,
    Rect, Sizing, Style, Theme, ToastPosition, Ui, Window,
};
use cpui_desktop::{SingleInstance, Tray, TrayEvent, TrayItem, TrayMenu};
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde_json::Value;
use std::{
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

const LANGUAGES: [(&str, &str); 19] = [
    ("auto", "Detect automatically"),
    ("en", "English"),
    ("nl", "Dutch"),
    ("de", "German"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("ar", "Arabic"),
    ("hi", "Hindi"),
    ("ja", "Japanese"),
    ("zh", "Chinese"),
    ("ko", "Korean"),
    ("ru", "Russian"),
    ("uk", "Ukrainian"),
    ("tr", "Turkish"),
    ("pl", "Polish"),
    ("sv", "Swedish"),
    ("id", "Indonesian"),
];
/// Id, name, download, download of the Neural Engine file, description.
const BUILT_IN: [(&str, &str, &str, &str, &str); 4] = [
    (
        "tiny",
        "Light",
        "~31 MB",
        "15 MB",
        "Smallest footprint. Best for clear, simple speech.",
    ),
    (
        "base",
        "Everyday",
        "~60 MB",
        "38 MB",
        "A balanced starting point for multilingual dictation.",
    ),
    (
        "small",
        "Precise",
        "~190 MB",
        "163 MB",
        "Better recognition, with more memory while processing.",
    ),
    (
        "turbo",
        "Studio",
        "~570 MB",
        "1.2 GB",
        "Highest accuracy option. Requires substantially more RAM.",
    ),
];
const SAGE: Color = Color::hex(0x82926c);

#[derive(Clone, Copy, PartialEq)]
enum Page {
    History,
    Meetings,
    Settings,
}
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    General,
    Models,
    Words,
    Ai,
    Calendar,
}
#[derive(Clone, Copy, PartialEq)]
enum Detail {
    Notes,
    Transcript,
    Summary,
    Ask,
}
struct Segment {
    start: f64,
    speaker: String,
    text: String,
}
type Done = Box<dyn FnOnce(&mut Main) + Send>;

pub struct Main {
    app: Handle,
    inbox: Receiver<Event>,
    done: (Sender<Done>, Receiver<Done>),
    instance: Option<SingleInstance>,
    tray: Option<Tray>,
    shortcuts: Option<GlobalHotKeyManager>,
    started: bool,

    /// The settings as they stand in the fields, and as they were last saved.
    config: Settings,
    saved: Settings,
    entries: Vec<Entry>,
    /// The entries on this page that match the search.
    shown: Vec<usize>,
    words: usize,
    models: Vec<Model>,
    devices: Vec<String>,
    engine: bool,
    /// Counts the times the overview was asked for, so an old answer never replaces a newer one.
    asked: u64,

    phase: Phase,
    level: f32,
    since: Instant,
    progress: f64,
    error: String,
    notice: Option<String>,
    /// The job whose button shows that it is at work.
    busy: &'static str,

    page: Page,
    tab: Tab,
    query: String,
    selected: Option<Entry>,
    segments: Vec<Segment>,
    show_segments: bool,
    detail: Detail,
    undo: String,
    style: &'static str,
    question: String,
    answer: String,
    deleting: String,
    exporting: (String, &'static str),

    downloading: String,
    download: f64,
    show_hub: bool,
    hub_repo: String,
    hub_revision: String,
    hub_token: String,
    hub: Option<hub::Repository>,
    hub_file: String,

    vocabulary: String,
    trigger: String,
    expansion: String,
    speech_key: String,
    ai_key: String,
    speaker_key: String,
    provider: &'static str,
    calendar_secret: String,
    events: Vec<Value>,
}

pub fn options(app: &Handle) -> Options {
    let theme = app.state().settings.lock().unwrap().theme.clone();
    let options = Options::new("QuickTalk")
        .app_id("quicktalk")
        .size(1040, 740)
        .min_size(760, 580)
        .integrated_title_bar(true)
        .themes(theme_of(false), theme_of(true))
        .appearance(appearance(&theme));
    match Bitmap::from_png(include_bytes!("../icons/128x128.png")) {
        Ok(icon) => options.icon(icon),
        Err(_) => options,
    }
}
fn appearance(theme: &str) -> Appearance {
    match theme {
        "light" => Appearance::Light,
        "dark" => Appearance::Dark,
        _ => Appearance::System,
    }
}
fn theme_of(dark: bool) -> Theme {
    let hex = Color::hex;
    let base = if dark { Theme::dark() } else { Theme::light() };
    let base = base
        .with_accent(hex(0x2e4434))
        .with_font_size(12)
        .with_radius(7);
    let (background, surface, text, soft, line, hover) = if dark {
        (0x1b1e1b, 0x232823, 0xe2e7dd, 0x929a8e, 0x343b33, 0x2b3329)
    } else {
        (0xfaf9f6, 0xfffefa, 0x292c28, 0x8b8d84, 0xe7e6df, 0xeeeee7)
    };
    Theme {
        background: hex(background),
        foreground: hex(text),
        surface: hex(surface),
        muted: hex(hover),
        muted_foreground: hex(soft),
        border: hex(line),
        border_strong: hex(line),
        accent_hover: hex(0x3c5540),
        accent_foreground: hex(0xf4f6ee),
        secondary: hex(hover),
        secondary_foreground: hex(text),
        danger: hex(if dark { 0xd98a78 } else { 0x9e4141 }),
        ring: hex(0x7b9662),
        ..base
    }
}
fn sidebar_color(t: &Theme) -> Color {
    Color::hex(if t.is_dark() { 0x171a17 } else { 0xf1f0eb })
}
fn tint(t: &Theme) -> Color {
    Color::hex(if t.is_dark() { 0x303b29 } else { 0xe9efdb })
}

fn clock(seconds: f64) -> String {
    let s = seconds.max(0.) as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}
fn local(time: &str, format: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(time).map_or_else(
        |_| time.into(),
        |t| t.with_timezone(&chrono::Local).format(format).to_string(),
    )
}
fn bytes(n: u64) -> String {
    let mb = n as f64 / 1024f64.powi(2);
    if mb >= 1024. {
        format!("{:.2} GB", mb / 1024.)
    } else {
        format!("{mb:.1} MB")
    }
}
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Main {
    pub fn new(app: Handle, inbox: Receiver<Event>, instance: Option<SingleInstance>) -> Self {
        let config = app.state().settings.lock().unwrap().clone();
        Self {
            app,
            inbox,
            done: mpsc::channel(),
            instance,
            tray: None,
            shortcuts: None,
            started: false,
            saved: config.clone(),
            config,
            entries: vec![],
            shown: vec![],
            words: 0,
            models: vec![],
            devices: vec![],
            engine: true,
            asked: 0,
            phase: Phase::Idle,
            level: 0.,
            since: Instant::now(),
            progress: 0.,
            error: String::new(),
            notice: None,
            busy: "",
            page: Page::History,
            tab: Tab::General,
            query: String::new(),
            selected: None,
            segments: vec![],
            show_segments: false,
            detail: Detail::Transcript,
            undo: String::new(),
            style: "Natural",
            question: String::new(),
            answer: String::new(),
            deleting: String::new(),
            exporting: (String::new(), "md"),
            downloading: String::new(),
            download: 0.,
            show_hub: false,
            hub_repo: String::new(),
            hub_revision: "main".into(),
            hub_token: String::new(),
            hub: None,
            hub_file: String::new(),
            vocabulary: String::new(),
            trigger: String::new(),
            expansion: String::new(),
            speech_key: String::new(),
            ai_key: String::new(),
            speaker_key: String::new(),
            provider: "google",
            calendar_secret: String::new(),
            events: vec![],
        }
    }

    // ---- Work on other threads ----

    /// Runs `work` on a thread of its own and `done` with its result in the interface. `label`
    /// marks the button that waits for it; an error is shown at the top of the page.
    fn run<T: Send + 'static>(
        &mut self,
        label: &'static str,
        work: impl FnOnce(&Handle) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Main, T) + Send + 'static,
    ) {
        self.error.clear();
        if !label.is_empty() {
            self.busy = label;
        }
        let (app, sender) = (self.app.clone(), self.done.0.clone());
        std::thread::spawn(move || {
            let result = work(&app);
            let _ = sender.send(Box::new(move |main: &mut Main| {
                if main.busy == label {
                    main.busy = "";
                }
                match result {
                    Ok(value) => done(main, value),
                    Err(e) => main.error = e,
                }
            }));
            app.wake();
        });
    }
    fn refresh(&mut self) {
        self.asked += 1;
        let (asked, app, sender) = (self.asked, self.app.clone(), self.done.0.clone());
        std::thread::spawn(move || {
            let result = crate::overview(&app);
            let _ = sender.send(Box::new(move |main: &mut Main| match result {
                Ok(overview) if main.asked == asked => main.show(overview),
                Ok(_) => {}
                Err(e) => main.error = e,
            }));
            app.wake();
        });
    }
    fn show(&mut self, new: Overview) {
        if let Some(open) = self.selected.take() {
            let before = self.entries.iter().find(|e| e.id == open.id);
            self.selected = new.entries.iter().find(|e| e.id == open.id).map(|now| {
                let mut now = now.clone();
                // Keep what was typed and not saved yet.
                if let Some(before) = before {
                    for (field, typed, old) in [
                        (&mut now.title, open.title, &before.title),
                        (&mut now.notes, open.notes, &before.notes),
                        (&mut now.text, open.text, &before.text),
                    ] {
                        if typed != *old {
                            *field = typed;
                        }
                    }
                }
                now
            });
        }
        self.entries = new.entries;
        self.models = new.models;
        self.devices = new.devices;
        self.engine = new.engine;
        self.words = self
            .entries
            .iter()
            .filter(|e| e.kind == "dictation")
            .map(|e| e.text.split_whitespace().count())
            .sum();
        self.filter();
        self.read_segments();
    }
    fn filter(&mut self) {
        let kind = if self.page == Page::Meetings {
            "meeting"
        } else {
            "dictation"
        };
        let query = self.query.to_lowercase();
        let found = |e: &Entry| {
            e.kind == kind
                && (query.is_empty()
                    || format!("{} {} {}", e.title, e.text, e.notes)
                        .to_lowercase()
                        .contains(&query))
        };
        self.shown = (0..self.entries.len())
            .filter(|i| found(&self.entries[*i]))
            .collect();
    }
    fn read_segments(&mut self) {
        let json = self.selected.as_ref().map_or("[]", |e| &e.segments);
        let all: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
        self.segments = all
            .iter()
            .map(|s| Segment {
                start: s["start"].as_f64().unwrap_or(0.),
                speaker: s["speaker"].as_str().unwrap_or("").into(),
                text: s["text"].as_str().unwrap_or("").into(),
            })
            .collect();
    }
    /// Takes in what the other threads sent.
    fn receive(&mut self) {
        while let Ok(event) = self.inbox.try_recv() {
            match event {
                Event::Phase(phase) => {
                    if phase == Phase::Recording {
                        self.since = Instant::now();
                    }
                    if phase == Phase::Processing {
                        self.progress = 0.;
                    }
                    self.phase = phase;
                }
                Event::Level(level) => self.level = level,
                Event::Changed => self.refresh(),
                Event::Error(e) => self.error = e,
                Event::Progress(p) => self.progress = p,
                Event::Download(got, total) => self.download = got as f64 / total.max(1) as f64,
            }
        }
        while let Ok(done) = self.done.1.try_recv() {
            done(self);
        }
    }

    // ---- What the buttons do ----

    fn say(&mut self, notice: &str) {
        self.notice = Some(notice.into());
    }
    fn go(&mut self, page: Page) {
        self.page = page;
        self.selected = None;
        self.query.clear();
        self.answer.clear();
        self.filter();
    }
    fn save(&mut self) -> bool {
        self.error.clear();
        if self.config == self.saved {
            return true;
        }
        match self.try_save() {
            Ok(()) => self.say("Settings saved"),
            Err(e) => self.error = e,
        }
        self.error.is_empty()
    }
    fn try_save(&mut self) -> Result<(), String> {
        let (old, new) = (key(&self.saved.shortcut), &self.config.shortcut);
        if *new == self.saved.shortcut {
            crate::save_settings(&self.app, self.config.clone())?;
        } else {
            let unavailable = |e: String| format!("Shortcut unavailable: {e}");
            let new = key(new).map_err(unavailable)?;
            let keys = self.shortcuts.as_ref();
            let keys = keys.ok_or_else(|| unavailable("this desktop has none".into()))?;
            let same = old.as_ref() == Ok(&new);
            if !same {
                keys.register(new).map_err(|e| unavailable(e.to_string()))?;
            }
            if let Err(e) = crate::save_settings(&self.app, self.config.clone()) {
                if !same {
                    let _ = keys.unregister(new);
                }
                return Err(e);
            }
            if let (false, Ok(old)) = (same, old) {
                let _ = keys.unregister(old);
            }
        }
        self.saved = self.config.clone();
        Ok(())
    }
    fn record(&mut self) {
        if self.phase == Phase::Recording {
            return self.run("", crate::stop, |_, ()| {});
        }
        let kind = if self.page == Page::Meetings {
            "meeting"
        } else {
            "dictation"
        };
        self.run(
            "record",
            move |app| crate::start(app, kind, false),
            |_, _| {},
        );
    }
    fn open(&mut self, row: usize) {
        let entry = self.entries[row].clone();
        self.detail = if entry.kind == "meeting" {
            Detail::Notes
        } else {
            Detail::Transcript
        };
        self.undo.clear();
        self.answer.clear();
        self.show_segments = false;
        self.selected = Some(entry);
        self.read_segments();
    }
    fn save_entry(&mut self, e: &Entry) {
        let e = e.clone();
        let work = move |app: &Handle| crate::update_entry(app, e.id, e.title, e.notes, e.text);
        self.run("", work, |main, ()| {
            main.refresh();
            main.say("Changes saved");
        });
    }
    fn summarize(&mut self, e: &Entry) {
        let e = e.clone();
        let work = move |app: &Handle| {
            crate::update_entry(app, e.id.clone(), e.title, e.notes, e.text)?;
            crate::summarize(app, e.id)
        };
        self.run("summary", work, |main, _| {
            main.detail = Detail::Summary;
            main.refresh();
        });
    }
    fn ask(&mut self, id: Option<String>) {
        if self.question.trim().is_empty() || !self.busy.is_empty() {
            return;
        }
        let question = self.question.clone();
        let work = move |app: &Handle| crate::ask_meetings(app, question, id.into_iter().collect());
        self.run("ask", work, |main, answer| main.answer = answer);
    }
    /// Starts a download, which `done` follows only when it worked.
    fn fetch<T: Send + 'static>(
        &mut self,
        what: &str,
        work: impl FnOnce(&Handle) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Main, T) + Send + 'static,
    ) {
        self.downloading = what.into();
        self.download = 0.;
        self.run(
            "",
            move |app| Ok(work(app)),
            move |main, result| {
                main.downloading.clear();
                match result {
                    Ok(value) => done(main, value),
                    Err(e) => main.error = e,
                }
                main.refresh();
            },
        );
    }
    fn use_model(&mut self, id: &str) {
        self.config.model = id.into();
        self.save();
    }
    fn inspect_hub(&mut self) {
        self.hub = None;
        self.hub_file.clear();
        let (repo, revision) = (self.hub_repo.clone(), self.hub_revision.clone());
        let token = self.hub_token.clone();
        self.run(
            "hf-search",
            move |_| crate::inspect_hf_model(repo, revision, token),
            |main, found| {
                let first = found.files.iter().find(|f| f.compatible);
                main.hub_file = first.map(|f| f.name.clone()).unwrap_or_default();
                main.hub = Some(found);
            },
        );
    }
    fn import_hub(&mut self) {
        let Some(found) = &self.hub else { return };
        let (repo, revision) = (found.repo.clone(), found.revision.clone());
        let (file, token) = (self.hub_file.clone(), self.hub_token.clone());
        self.fetch(
            "huggingface",
            move |app| crate::import_hf_model(app, repo, revision, file, token),
            |main, model| {
                main.hub_token.clear();
                main.config.stt_mode = "local".into();
                main.config.model = model.id;
                if main.save() {
                    main.say("Model installed and selected");
                }
            },
        );
    }

    // ---- The parts of the window ----

    fn sidebar(&mut self, ui: &mut Ui<'_>, width: f32) {
        let t = ui.theme();
        let top = ui.title_bar_insets().height.max(20.) + 14.;
        let bar = ui
            .column()
            .w(width)
            .h_fill()
            .px(16)
            .pb(8)
            .bg(sidebar_color(&t));
        bar.pt(top).gap(5).drag_window().children(|ui| {
            let brand = ui.row().gap(9).mb(26);
            brand.children(|ui| {
                let mark = ui
                    .row()
                    .size(29, 32)
                    .center()
                    .rounded(9)
                    .bg(Color::hex(0x293e30));
                mark.children(|ui| lines(ui, 20., Color::hex(0xecf1d4)));
                ui.text("QuickTalk").text_size(18).font_semibold();
                ui.text("BETA").text_size(8).muted().self_start();
            });
            let pages = [
                (Page::History, "History", IconName::Clock),
                (Page::Meetings, "Meetings", IconName::FileText),
            ];
            for (page, name, icon) in pages {
                self.link(ui, page, name, icon);
            }
            ui.spacer();
            ui.row()
                .px(12)
                .pb(16)
                .gap(9)
                .items_start()
                .text_size(11)
                .muted()
                .children(|ui| {
                    ui.canvas(6, 18).paint(|p| {
                        p.rounded(Rect::new(0., 6., 6., 6.), 3., Color::hex(0x7a945b));
                    });
                    ui.text("On your device.\nUnder your control.")
                        .line_height(18);
                });
            self.link(ui, Page::Settings, "Settings", IconName::Settings);
            ui.separator();
            ui.text(concat!("QuickTalk ", env!("CARGO_PKG_VERSION")))
                .text_size(10)
                .muted();
        });
    }
    fn link(&mut self, ui: &mut Ui<'_>, page: Page, name: &str, icon: IconName) {
        let t = ui.theme();
        let here = self.page == page;
        let color = if here {
            t.foreground
        } else {
            t.muted_foreground
        };
        let style = Style::row().w_fill().p(11).gap(12);
        let fill = here.then(|| tint(&t));
        if row_button(ui, name, style, fill, |ui| {
            ui.icon(icon).size(17).text_color(color);
            ui.text(name).text_size(13).font_medium().text_color(color);
        }) {
            self.go(page);
        }
    }
    fn main_area(&mut self, ui: &mut Ui<'_>, side: i32) {
        ui.column().fill().px(side).children(|ui| {
            let line = match self.page {
                Page::Settings => "Your preferences",
                Page::Meetings => "A clearer record of the conversation",
                Page::History => "A little less typing.",
            };
            let cloud = self.config.stt_mode == "cloud";
            let top = ui
                .row()
                .w_fill()
                .h(56)
                .gap(6)
                .text_size(11)
                .muted()
                .drag_window();
            top.children(|ui| {
                ui.text(line);
                ui.spacer();
                ui.icon(IconName::ShieldCheck).size(13);
                ui.text(if cloud {
                    "Cloud transcription"
                } else {
                    "Local transcription"
                });
            });
            ui.separator();
            if !self.error.is_empty() {
                ui.column().w_fill().pt(14).children(|ui| {
                    if ui.alert(&self.error).danger().closable().closed() {
                        self.error.clear();
                    }
                });
            }
            if self.page == Page::Settings {
                self.settings(ui);
            } else if let Some(mut entry) = self.selected.take() {
                if self.entry(ui, &mut entry) {
                    self.selected = Some(entry);
                }
            } else {
                self.list(ui);
            }
            if self.page != Page::Settings || self.phase != Phase::Idle {
                self.dock(ui);
            }
        });
    }
    fn list(&mut self, ui: &mut Ui<'_>) {
        let meetings = self.page == Page::Meetings;
        let t = ui.theme();
        ui.row().w_fill().pt(30).pb(20).children(|ui| {
            ui.column().gap(8).children(|ui| {
                let over = "LESS NOTE-TAKING. MORE LISTENING.";
                eyebrow(
                    ui,
                    if meetings {
                        over
                    } else {
                        "YOUR VOICE, IN WRITING"
                    },
                );
                ui.row().gap(12).children(|ui| {
                    ui.title(if meetings { "Meetings" } else { "History" })
                        .text_size(30);
                    ui.badge(self.shown.len());
                });
                let stay = "Stay in the conversation. Keep what matters.";
                ui.text(if meetings {
                    stay
                } else {
                    "All your words, right where you left them."
                })
                .muted();
            });
            ui.spacer();
            if meetings
                && ui
                    .button("Import audio")
                    .icon(IconName::FileAudio)
                    .outline()
                    .clicked()
            {
                let dialog = FileDialog::open_file().filter("PCM WAV audio", &["wav"]);
                ui.show_file_dialog("import", dialog);
            }
        });
        if let Some(path) = ui
            .file_dialog_result("import")
            .and_then(|p| p.first())
            .cloned()
        {
            let work = move |app: &Handle| crate::import_audio(app, path);
            self.run("", work, |main, ()| main.refresh());
        }
        let model = &self.config.model;
        let ready = self.config.stt_mode == "cloud"
            || self.models.iter().any(|m| m.id == *model && m.installed);
        // Not before the first look at the disk, or it would flash at every start.
        if !ready && !self.models.is_empty() {
            let name = "A small download. A lot less typing.";
            let style = Style::row()
                .w_fill()
                .px(18)
                .py(14)
                .gap(14)
                .mb(18)
                .rounded(9)
                .bg(tint(&t));
            if row_button(ui, name, style, None, |ui| {
                ui.icon(IconName::Download).size(20).text_color(SAGE);
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text(name).font_medium();
                    let more =
                        "Choose your speech model to get started. Everything stays on your device.";
                    ui.text(more).text_size(11).muted();
                });
                ui.icon(IconName::ChevronRight).size(18).text_color(SAGE);
            }) {
                self.go(Page::Settings);
                self.tab = Tab::Models;
            }
        }
        if meetings {
            self.coming_up(ui);
        }
        ui.row().w_fill().pb(8).children(|ui| {
            let hint = if meetings {
                "Search your meetings"
            } else {
                "Search your words"
            };
            ui.row().w(300).children(|ui| {
                let search = ui
                    .text_input(&mut self.query)
                    .placeholder(hint)
                    .icon(IconName::Search);
                if search.clearable().aria_label("Search recordings").changed() {
                    self.filter();
                }
            });
            ui.spacer();
            eyebrow(
                ui,
                if meetings {
                    "YOUR NOTEBOOK"
                } else {
                    "RECENT DICTATIONS"
                },
            );
        });
        ui.separator();
        if self.shown.is_empty() {
            self.nothing(ui);
        } else {
            let mut open = None;
            ui.list(self.shown.len())
                .row_height(74)
                .fill()
                .show(|ui, i| {
                    let e = &self.entries[self.shown[i]];
                    if entry_row(ui, e) {
                        open = Some(self.shown[i]);
                    }
                });
            if let Some(row) = open {
                self.open(row);
            }
        }
        if meetings
            && self
                .entries
                .iter()
                .any(|e| e.kind == "meeting" && !e.text.is_empty())
        {
            ui.column().w_fill().pt(10).gap(8).children(|ui| {
                ui.row().gap(8).muted().children(|ui| {
                    ui.icon(IconName::Sparkle).size(16);
                    ui.text("Connect the dots").font_medium();
                });
                self.question(ui, None, "Ask a question across your meetings…");
            });
        }
        ui.separator();
        ui.row()
            .w_fill()
            .py(10)
            .gap(6)
            .text_size(10)
            .muted()
            .children(|ui| {
                ui.icon(IconName::ShieldCheck).size(13);
                ui.text("Private by default");
                ui.spacer();
                if self.words > 0 {
                    ui.text(format!(
                        "{} words you didn’t have to type",
                        thousands(self.words)
                    ));
                } else {
                    ui.text("A little space for your thoughts.");
                }
            });
    }
    fn coming_up(&mut self, ui: &mut Ui<'_>) {
        ui.row().w_fill().children(|ui| {
            eyebrow(ui, "COMING UP");
            ui.spacer();
            let refresh = ui.button("Refresh calendar").icon_end(IconName::RotateCcw);
            if refresh
                .ghost()
                .small()
                .disabled(!self.busy.is_empty())
                .clicked()
            {
                let provider = self.provider.to_string();
                let work = move |app: &Handle| crate::calendar_events(app, provider);
                self.run("events", work, |main, events| {
                    main.events = events.as_array().cloned().unwrap_or_default();
                });
            }
        });
        let mut started = None;
        ui.scroll().w_fill().max_h(150).children(|ui| {
            for (i, event) in self.events.iter().enumerate() {
                let title = event["title"].as_str().unwrap_or("Untitled");
                let start = event["start"].as_str().unwrap_or("");
                let t = ui.theme();
                let style = Style::row()
                    .w_fill()
                    .p(12)
                    .mb(8)
                    .rounded(7)
                    .border(1, t.border);
                let clicked = ui.key(i, |ui| {
                    row_button(ui, title, style, Some(t.surface), |ui| {
                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text(title).font_medium().truncate();
                            ui.text(local(start, "%b %-d, %H:%M")).text_size(11).muted();
                        });
                        ui.icon(IconName::Mic).size(15);
                    })
                });
                if clicked {
                    started = Some(format!("Recording: {title}"));
                }
            }
        });
        if let Some(notice) = started {
            let work = |app: &Handle| crate::start(app, "meeting", false);
            self.run("record", work, move |main, _| main.say(&notice));
        }
    }
    fn nothing(&mut self, ui: &mut Ui<'_>) {
        let meetings = self.page == Page::Meetings;
        let searching = !self.query.is_empty();
        ui.scroll().fill().justify_center().items_center().gap(8).py(12).children(|ui| {
            let icon = if meetings { IconName::FileText } else { IconName::Mic };
            art(ui, icon);
            let (title, text) = if searching {
                ("No matching words yet.", "Try a different word or clear your search.")
            } else if meetings {
                (
                    "Be present. We’ll take notes.",
                    "Record a conversation or import an audio file.\nYour notes and transcript will have a home here.",
                )
            } else {
                (
                    "Your next thought starts here.",
                    "An idea, a message, a sentence you don’t want to type.\nJust press your shortcut and say it.",
                )
            };
            ui.heading(title).text_size(19).font_medium();
            ui.text(text).muted().text_align(Align::Center).line_height(20);
            if !searching {
                ui.row().pt(12).gap(5).text_size(11).muted().children(|ui| {
                    for part in self.saved.shortcut.split('+') {
                        ui.kbd(key_name(part));
                    }
                    let hold = self.config.hold_to_talk;
                    ui.text(if hold { "to hold and talk" } else { "to start talking" });
                });
            }
        });
    }
    fn dock(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let meetings = self.page == Page::Meetings;
        let recording = self.phase == Phase::Recording;
        let dock = ui
            .row()
            .w_fill()
            .max_w(620)
            .self_center()
            .px(18)
            .py(14)
            .my(16)
            .gap(14);
        dock.rounded(14)
            .bg(t.surface)
            .bordered()
            .shadow_md()
            .children(|ui| {
                let (back, front) = if recording {
                    (Color::hex(0xf8ebe3), Color::hex(0xa45f4d))
                } else {
                    (sidebar_color(&t), SAGE)
                };
                ui.row()
                    .size(37, 37)
                    .center()
                    .rounded_full()
                    .bg(back)
                    .children(|ui| {
                        if self.phase == Phase::Processing {
                            ui.spinner();
                        } else {
                            ui.icon(IconName::Mic).size(20).text_color(front);
                        }
                    });
                let (title, note) = match self.phase {
                    Phase::Recording => {
                        let elapsed = self.since.elapsed();
                        ui.request_repaint_after(
                            Duration::from_secs(1)
                                - Duration::from_nanos(elapsed.subsec_nanos().into()),
                        );
                        (
                            "Listening…",
                            format!("{} · Microphone", clock(elapsed.as_secs_f64())),
                        )
                    }
                    Phase::Processing => (
                        "Finding your words…",
                        format!("{:.0}% · On your device", self.progress * 100.),
                    ),
                    Phase::Idle if meetings => (
                        "Make room for the conversation",
                        "Record a meeting from your microphone".into(),
                    ),
                    Phase::Idle => (
                        "Ready when you are",
                        "Your voice. Your words. Your device.".into(),
                    ),
                };
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text(title).font_medium();
                    ui.text(note).text_size(11).muted().tabular_nums(true);
                });
                if recording {
                    let level = (self.level * 200.).min(26.);
                    ui.canvas(39, 35).paint(|p| {
                        for (i, n) in [0.5, 0.9, 0.6, 1., 0.7, 0.4, 0.8].into_iter().enumerate() {
                            let h = 8. + level * n;
                            let bar = Rect::new(i as f32 * 6., (35. - h) / 2., 3., h);
                            p.rounded(bar, 1.5, Color::hex(0x819266));
                        }
                    });
                }
                let start = if meetings {
                    "Record meeting"
                } else {
                    "Start dictation"
                };
                match self.phase {
                    Phase::Processing => {
                        if ui.button("Cancel").outline().clicked() {
                            crate::cancel_job(&self.app);
                        }
                    }
                    Phase::Recording => {
                        let theme = ui.theme().with_accent(Color::hex(0x754339));
                        let stop = ui.with_theme(theme, |ui| {
                            ui.button("Finish").icon(IconName::Stop).primary().clicked()
                        });
                        if stop {
                            self.record();
                        }
                    }
                    Phase::Idle => {
                        let start = ui.button(start).icon(IconName::Mic).primary();
                        if start.disabled(self.busy == "record").clicked() {
                            self.record();
                        }
                    }
                }
            });
    }
    fn question(&mut self, ui: &mut Ui<'_>, id: Option<String>, hint: &str) {
        let asking = self.busy == "ask";
        let mut ask = false;
        ui.row().w_fill().gap(8).children(|ui| {
            let input = ui.text_input(&mut self.question).placeholder(hint);
            ask |= input.aria_label("Question").submitted();
            let send = ui
                .button("Ask")
                .icon(IconName::ArrowUp)
                .icon_only()
                .primary()
                .tooltip("Ask");
            ask |= send
                .loading(asking)
                .disabled(!self.busy.is_empty())
                .clicked();
        });
        if ask {
            self.ask(id);
        }
        if !self.answer.is_empty() {
            ui.scroll().w_fill().max_h(170).children(|ui| {
                ui.text(&self.answer)
                    .selectable()
                    .text_size(13)
                    .line_height(23);
            });
        }
    }

    /// One recording. Returns whether it stays open.
    fn entry(&mut self, ui: &mut Ui<'_>, e: &mut Entry) -> bool {
        let mut stay = true;
        let meeting = e.kind == "meeting";
        ui.row().w_fill().pt(18).gap(8).children(|ui| {
            let back = if self.page == Page::Meetings {
                "Back to meetings"
            } else {
                "Back to history"
            };
            if ui
                .button(back)
                .icon(IconName::ChevronLeft)
                .ghost()
                .small()
                .clicked()
            {
                stay = false;
            }
            ui.spacer();
            let copy = ui
                .button("Copy transcript")
                .icon(IconName::Copy)
                .icon_only()
                .ghost()
                .small();
            if copy.tooltip("Copy transcript").clicked() {
                ui.copy_text(&e.text);
                self.say("Copied");
            }
            let export = ui.button("Export…").ghost().small().response();
            ui.dropdown_menu(&export).children(|ui| {
                for (ext, name) in [
                    ("md", "Markdown / Obsidian"),
                    ("txt", "Plain text"),
                    ("srt", "Subtitles"),
                    ("json", "JSON"),
                ] {
                    if ui.menu_item(name).clicked() {
                        let file = format!("quicktalk-{}.{ext}", e.id.get(..8).unwrap_or(&e.id));
                        self.exporting = (e.id.clone(), ext);
                        let dialog = FileDialog::save_file()
                            .file_name(file)
                            .filter("Export", &[ext]);
                        ui.show_file_dialog("export", dialog);
                    }
                }
            });
            let delete = ui
                .button("Delete recording")
                .icon(IconName::Trash)
                .icon_only()
                .ghost();
            if delete.small().tooltip("Delete recording").clicked() {
                self.deleting = e.id.clone();
                ui.open_dialog("delete");
            }
        });
        if let Some(path) = ui
            .file_dialog_result("export")
            .and_then(|p| p.first())
            .cloned()
        {
            let (id, format) = self.exporting.clone();
            let work = move |app: &Handle| crate::export_entry(app, id, format, path);
            self.run("", work, |main, ()| main.say("Exported"));
        }
        ui.column().w_fill().pt(16).pb(16).gap(8).children(|ui| {
            let large = ui.theme().with_font_size(20);
            ui.with_theme(large, |ui| {
                ui.text_input(&mut e.title)
                    .unframed()
                    .aria_label("Recording title");
            });
            ui.row().gap(8).text_size(11).muted().children(|ui| {
                ui.text(local(&e.created, "%b %-d"));
                ui.text("·");
                ui.text(clock(e.duration));
                ui.text("·");
                ui.text(capital(&e.status));
            });
        });
        let tabs = [
            (Detail::Notes, "Notes"),
            (Detail::Transcript, "Transcript"),
            (Detail::Summary, "Summary"),
            (Detail::Ask, "Ask this meeting"),
        ];
        ui.tabs(&mut self.detail, if meeting { &tabs } else { &tabs[1..2] })
            .line();
        ui.scroll().fill().py(18).gap(14).children(|ui| match self.detail {
            Detail::Notes => {
                let hint = "Leave yourself a few notes. A thought, a decision, something to follow up on…";
                let notes = ui.textarea(&mut e.notes).multiline(10).max_rows(400).unframed();
                notes.placeholder(hint).aria_label("Meeting notes");
                if ui.button("Save notes").icon(IconName::Check).outline().clicked() {
                    self.save_entry(e);
                }
            }
            Detail::Transcript => self.transcript(ui, e),
            Detail::Summary => {
                if e.summary.is_empty() {
                    ui.empty("The important parts, together.").icon(IconName::Sparkle).description(
                        "Turn your transcript and notes into a useful summary with decisions and next steps.",
                    );
                } else {
                    ui.text(&e.summary).selectable().text_size(13).line_height(24);
                }
                let busy = self.busy == "summary";
                let name = match (busy, e.summary.is_empty()) {
                    (true, _) => "Summarizing…",
                    (_, true) => "Create summary",
                    _ => "Regenerate summary",
                };
                let make = ui.button(name).icon(IconName::Sparkle).primary().loading(busy);
                if make.disabled(!self.busy.is_empty() || e.text.is_empty()).clicked() {
                    self.summarize(e);
                }
                let local = self.config.ai_kind == "ollama";
                let who = if local { "your local Ollama model" } else { "your configured cloud provider" };
                fine(ui, format!("Uses {who}. Review generated notes for accuracy."));
            }
            Detail::Ask => {
                ui.heading("A question about this conversation?").font_medium();
                ui.text("Answers are drawn from your saved transcript.").muted();
                self.question(ui, Some(e.id.clone()), "What did we agree to do next?");
            }
        });
        stay
    }
    fn transcript(&mut self, ui: &mut Ui<'_>, e: &mut Entry) {
        let idle = self.busy.is_empty();
        if e.kind == "meeting" && !e.text.is_empty() {
            ui.row().gap(8).children(|ui| {
                let shown = self.show_segments;
                let name = if shown {
                    "Hide timestamps"
                } else {
                    "Show timestamps & speakers"
                };
                if ui.button(name).ghost().small().clicked() {
                    self.show_segments = !shown;
                }
                let busy = self.busy == "speakers";
                let name = if busy {
                    "Analyzing speakers…"
                } else {
                    "Analyze speakers"
                };
                if ui
                    .button(name)
                    .ghost()
                    .small()
                    .loading(busy)
                    .disabled(!idle)
                    .clicked()
                {
                    let id = e.id.clone();
                    let work = move |app: &Handle| crate::analyze_speakers(app, id);
                    self.run("speakers", work, |main, ()| {
                        main.refresh();
                        main.show_segments = true;
                    });
                }
            });
            if self.show_segments && !self.segments.is_empty() {
                let list = ui.list(self.segments.len()).estimated_row_height(48);
                list.w(Sizing::FILL)
                    .h((self.segments.len() as f32 * 48.).min(300.))
                    .show(|ui, i| {
                        let s = &self.segments[i];
                        ui.column().w_fill().py(6).gap(3).children(|ui| {
                            let head = format!("{} · {}", clock(s.start), s.speaker);
                            ui.text(head).text_size(10).muted();
                            ui.text(&s.text);
                        });
                    });
                ui.separator();
            }
        }
        if e.text.is_empty() {
            let processing = e.status == "processing";
            let lost = e.status == "failed" || e.status == "interrupted";
            let title = if processing {
                "Finding your words…"
            } else {
                "Your transcript will appear here"
            };
            ui.empty(title).icon(IconName::Mic).description(if lost {
                "Your recording is saved. Check your model and try again."
            } else {
                "Finish recording to transcribe the audio locally."
            });
        } else {
            let text = ui
                .textarea(&mut e.text)
                .multiline(8)
                .max_rows(2000)
                .unframed();
            text.aria_label("Transcript");
            ui.row().gap(8).children(|ui| {
                if ui
                    .button("Save edits")
                    .icon(IconName::Check)
                    .outline()
                    .clicked()
                {
                    self.save_entry(e);
                }
                let styles = [
                    ("Natural", "Natural"),
                    ("Formal", "Formal"),
                    ("Casual", "Casual"),
                ];
                ui.select(&mut self.style, &styles)
                    .aria_label("Cleanup style");
                let busy = self.busy == "cleanup";
                let clean = ui.button(if busy { "Cleaning…" } else { "Clean up" });
                let clean = clean.icon(IconName::Sparkle).outline().loading(busy);
                if clean.disabled(!idle).clicked() {
                    let (id, original, style) =
                        (e.id.clone(), e.text.clone(), self.style.to_string());
                    let text = original.clone();
                    let work = move |app: &Handle| crate::clean_text(app, text, style);
                    self.run("cleanup", work, move |main, cleaned| {
                        // Another recording may be open by now.
                        if let Some(e) = main.selected.as_mut().filter(|e| e.id == id) {
                            e.text = cleaned;
                            main.undo = original;
                        }
                    });
                }
                if !self.undo.is_empty() && ui.button("Undo").ghost().clicked() {
                    e.text = std::mem::take(&mut self.undo);
                }
            });
        }
        if e.status != "recording" && e.status != "processing" {
            let again = ui
                .button("Transcribe again")
                .icon(IconName::RotateCcw)
                .ghost()
                .small();
            if again.clicked() {
                let id = e.id.clone();
                self.run("", move |app| crate::retry(app, id), |_, ()| {});
            }
        }
    }

    // ---- Settings ----

    fn settings(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().pt(30).pb(18).gap(8).children(|ui| {
            eyebrow(ui, "MAKE IT YOURS");
            ui.title("Settings").text_size(30);
            ui.text("Just the essentials. Everything else stays out of your way.")
                .muted();
        });
        let tabs = [
            (Tab::General, "General"),
            (Tab::Models, "Speech models"),
            (Tab::Words, "Words & snippets"),
            (Tab::Ai, "AI & privacy"),
            (Tab::Calendar, "Calendars"),
        ];
        ui.tabs(&mut self.tab, &tabs).line();
        ui.key(self.tab as u8, |ui| {
            ui.scroll().fill().pt(20).pb(30).children(|ui| {
                ui.column()
                    .w_fill()
                    .max_w(780)
                    .gap(12)
                    .children(|ui| match self.tab {
                        Tab::General => self.general(ui),
                        Tab::Models => self.speech_models(ui),
                        Tab::Words => self.word_lists(ui),
                        Tab::Ai => self.ai(ui),
                        Tab::Calendar => self.calendars(ui),
                    });
            });
        });
    }
    fn general(&mut self, ui: &mut Ui<'_>) {
        let mut save = false;
        section(ui, "Recording");
        setting(ui, "Microphone", "Your voice starts here.", |ui| {
            let mut all = vec![(String::new(), "System default".to_string())];
            all.extend(self.devices.iter().map(|d| (d.clone(), d.clone())));
            let select = ui.select(&mut self.config.microphone, &all).w(220);
            save |= select.aria_label("Microphone").changed();
        });
        setting(
            ui,
            "Language",
            "Keep the original language of your speech.",
            |ui| {
                save |= pick(ui, "Language", &mut self.config.language, &LANGUAGES);
            },
        );
        setting(
            ui,
            "Recording shortcut",
            "Works while QuickTalk is in the background.",
            |ui| {
                let input = ui.text_input(&mut self.config.shortcut).w(235);
                save |= input.aria_label("Recording shortcut").lost_focus();
            },
        );
        setting(
            ui,
            "Hold to talk",
            "Release the shortcut to finish.",
            |ui| {
                let switch = ui.switch(&mut self.config.hold_to_talk, "");
                save |= switch.aria_label("Hold to talk").changed();
            },
        );
        section(ui, "Meetings");
        let about = "Capture remote participants on a separate track. Headphones recommended.";
        setting(ui, "Include computer audio", about, |ui| {
            let switch = ui.switch(&mut self.config.system_audio, "");
            save |= switch.aria_label("Include computer audio").changed();
        });
        section(ui, "Appearance");
        setting(
            ui,
            "Color theme",
            "A comfortable space, day or night.",
            |ui| {
                let all = [
                    ("system", "Follow system"),
                    ("light", "Light"),
                    ("dark", "Dark"),
                ];
                if pick(ui, "Color theme", &mut self.config.theme, &all) {
                    ui.set_appearance(appearance(&self.config.theme));
                    save = true;
                }
            },
        );
        note(ui, IconName::Keyboard, "On macOS, allow QuickTalk in Privacy & Security → Microphone and Accessibility to dictate into other apps. Start from the shortcut to keep your cursor in place.");
        if save {
            self.save();
        }
    }
    fn speech_models(&mut self, ui: &mut Ui<'_>) {
        let mut save = false;
        let about = "Cloud mode sends recorded audio to your chosen provider.";
        setting(ui, "Transcription", about, |ui| {
            let all = [("local", "On this device"), ("cloud", "Cloud · my API key")];
            save |= pick(ui, "Transcription", &mut self.config.stt_mode, &all);
        });
        if self.config.stt_mode == "cloud" {
            let hint = "https://your-provider.example/v1/audio/transcriptions";
            save |= line(ui, "Transcription endpoint", &mut self.config.stt_url, hint);
            save |= line(ui, "Model", &mut self.config.stt_model, "");
            secret(ui, "Speech API key", &mut self.speech_key, "");
            if ui.button("Save speech API key").outline().clicked() {
                let key = std::mem::take(&mut self.speech_key);
                let work = move |_: &Handle| crate::save_speech_key(key);
                self.run("", work, |main, ()| {
                    main.say("Speech API key saved securely")
                });
            }
        }
        if save {
            self.save();
        }
        section(ui, "Good words. Small footprint.");
        ui.text(
            "Models download once and work offline. Memory is released after every transcription.",
        )
        .muted();
        if !self.engine {
            ui.alert("Speech engine is missing from this build. Run the engine setup script before packaging.")
                .danger();
        }
        for (id, name, size, neural, about) in BUILT_IN {
            ui.key(id, |ui| self.built_in(ui, id, name, size, neural, about));
        }
        for i in 0..self.models.len() {
            if self.models[i].custom.is_some() {
                ui.key(self.models[i].id.clone(), |ui| self.imported(ui, i));
            }
        }
        ui.separator();
        self.hub_import(ui);
    }
    fn built_in(
        &mut self,
        ui: &mut Ui<'_>,
        id: &'static str,
        name: &str,
        size: &str,
        neural_size: &str,
        about: &str,
    ) {
        let chosen = self.config.model == id;
        let model = self.models.iter().find(|m| m.id == id);
        let installed = model.is_some_and(|m| m.installed);
        let neural = model.is_some_and(|m| m.neural);
        let free = self.downloading.is_empty();
        let loading = self.downloading == id;
        let idle = self.phase == Phase::Idle;
        model_card(ui, chosen, |ui| {
            ui.column().w_fill().gap(5).children(|ui| {
                ui.row().gap(10).children(|ui| {
                    ui.text(name).text_size(13).font_medium();
                    if id == "base" {
                        ui.badge("RECOMMENDED");
                    }
                });
                ui.text(about).muted();
                fine(ui, format!("{size} download · Multilingual"));
                if crate::speech::NEURAL_ENGINE && installed && !loading {
                    let label = if neural {
                        "Stop using Neural Engine".to_string()
                    } else {
                        format!("Use Neural Engine · {neural_size} download")
                    };
                    let button = ui.button(label).ghost().small().disabled(!free || !idle);
                    if button.clicked() {
                        self.set_neural(id, !neural);
                    }
                }
            });
            if loading {
                ui.spinner();
                fine(ui, percent(self.download).unwrap_or("Downloading".into()));
                if ui.button("Cancel").ghost().small().clicked() {
                    crate::cancel_model_download(&self.app);
                }
            } else if installed {
                if choose(ui, chosen) {
                    self.use_model(id);
                }
                if trash(ui, &format!("Remove {id} model"), false) {
                    let work = move |app: &Handle| crate::delete_model(app, id.into(), false);
                    self.run("", work, |main, ()| main.refresh());
                }
            } else {
                let button = ui
                    .button("Download")
                    .icon(IconName::Download)
                    .outline()
                    .small();
                if button
                    .aria_label(format_args!("Download {name}"))
                    .disabled(!free)
                    .clicked()
                {
                    self.fetch(
                        id,
                        move |app| crate::download_model(app, id.into(), false),
                        move |main, ()| {
                            main.config.model = id.into();
                            if main.save() {
                                main.say("Model ready. You can start talking.");
                            }
                        },
                    );
                }
            }
        });
    }
    fn set_neural(&mut self, id: &'static str, on: bool) {
        if on {
            let work = move |app: &Handle| crate::download_model(app, id.into(), true);
            self.fetch(id, work, |main, ()| {
                main.say("Neural Engine on. The first transcription takes longer.");
            });
        } else {
            let work = move |app: &Handle| crate::delete_model(app, id.into(), true);
            self.run("", work, |main, ()| {
                main.refresh();
                main.say("Neural Engine off");
            });
        }
    }
    fn imported(&mut self, ui: &mut Ui<'_>, i: usize) {
        let Some(m) = self.models[i].custom.clone() else {
            return;
        };
        let chosen = self.config.model == m.id;
        let locked = chosen || !self.downloading.is_empty() || self.phase != Phase::Idle;
        model_card(ui, chosen, |ui| {
            ui.column().w_fill().gap(5).children(|ui| {
                ui.row().gap(10).children(|ui| {
                    ui.text(&m.name).text_size(13).font_medium();
                    ui.badge("HUGGING FACE");
                });
                ui.text(&m.repo).muted();
                let revision = m.revision.get(..8).unwrap_or(&m.revision);
                fine(
                    ui,
                    format!("{} on disk · Revision {revision}", bytes(m.size)),
                );
            });
            if choose(ui, chosen) {
                self.config.stt_mode = "local".into();
                self.use_model(&m.id);
            }
            if trash(ui, &format!("Remove {} model", m.name), locked) {
                let id = m.id.clone();
                let work = move |app: &Handle| crate::delete_model(app, id, false);
                self.run("", work, |main, ()| {
                    main.refresh();
                    main.say("Model removed");
                });
            }
        });
    }
    fn hub_import(&mut self, ui: &mut Ui<'_>) {
        let importing = self.downloading == "huggingface";
        let free = self.downloading.is_empty();
        ui.row().w_fill().gap(10).children(|ui| {
            ui.icon(IconName::Globe).size(17);
            ui.text("From Hugging Face").text_size(13).font_medium();
            ui.spacer();
            let icon = if self.show_hub {
                IconName::Close
            } else {
                IconName::Plus
            };
            let name = if self.show_hub {
                "Close the import"
            } else {
                "Import a model"
            };
            let toggle = ui
                .button(name)
                .icon(icon)
                .icon_only()
                .ghost()
                .small()
                .tooltip(name);
            if toggle.disabled(importing).clicked() {
                self.show_hub = !self.show_hub;
            }
        });
        ui.text("Bring your own speech model. Download once, use offline.")
            .muted();
        if !self.show_hub {
            return;
        }
        let mut find = false;
        let mut changed = false;
        ui.column().w_fill().gap(12).disabled(!free).children(|ui| {
            ui.field("Model repository").children(|ui| {
                let hint = "owner/model or https://huggingface.co/owner/model";
                let input = ui.text_input(&mut self.hub_repo).placeholder(hint).response();
                changed |= input.changed();
                find |= input.submitted();
            });
            ui.collapsible("Revision & private models").children(|ui| {
                ui.column().w_fill().gap(12).children(|ui| {
                    ui.field("Branch, tag or commit").children(|ui| {
                        let input = ui.text_input(&mut self.hub_revision).placeholder("main");
                        changed |= input.changed();
                    });
                    secret(ui, "Read token · optional", &mut self.hub_token, "hf_…");
                    fine(ui, "The token stays in memory for this import. For gated models, accept access terms on Hugging Face first.");
                });
            });
            let searching = self.busy == "hf-search";
            let name = if searching { "Finding files…" } else { "Find model files" };
            let button = ui.button(name).icon(IconName::Search).outline().loading(searching);
            let empty = self.hub_repo.trim().is_empty();
            find |= button.disabled(empty || searching).clicked();
            find &= !empty && !searching;
        });
        if changed {
            self.hub = None;
            self.hub_file.clear();
        }
        if find {
            self.inspect_hub();
        }
        let mut import = false;
        if let Some(found) = &self.hub {
            let revision = found.revision.get(..8).unwrap_or(&found.revision);
            fine(
                ui,
                format!(
                    "{} · License: {} · Revision {revision}",
                    found.repo, found.license
                ),
            );
            if found.files.iter().any(|f| f.compatible) {
                let name = |f: &hub::HubFile| {
                    let end = if f.compatible {
                        ""
                    } else {
                        " · Unsupported format"
                    };
                    (
                        f.name.clone(),
                        format!("{} · {}{end}", f.name, bytes(f.size)),
                    )
                };
                let all: Vec<_> = found.files.iter().map(name).collect();
                let off = found
                    .files
                    .iter()
                    .filter(|f| !f.compatible)
                    .map(|f| f.name.clone());
                let off: Vec<_> = off.collect();
                ui.field("Model file").children(|ui| {
                    let select = ui.select(&mut self.hub_file, &all).disabled_options(&off);
                    select.w_fill().disabled(!free);
                });
                let file = found.files.iter().find(|f| f.name == self.hub_file);
                if let Some(f) = file {
                    fine(ui, format!("{}. Download size: {}. Larger models use more memory during transcription.", f.reason, bytes(f.size)));
                }
                if importing {
                    ui.row().w_fill().gap(8).children(|ui| {
                        ui.spinner();
                        let done = percent(self.download).map(|p| format!("Downloading · {p}"));
                        ui.text(done.unwrap_or("Connecting to Hugging Face…".into()))
                            .muted();
                        ui.spacer();
                        if ui.button("Cancel download").ghost().small().clicked() {
                            crate::cancel_model_download(&self.app);
                        }
                    });
                    ui.progress(self.download).aria_label("Model download");
                } else {
                    let ready = free && file.is_some_and(|f| f.compatible);
                    let button = ui
                        .button("Download & use")
                        .icon(IconName::Download)
                        .primary();
                    import = button.disabled(!ready).clicked();
                }
            } else {
                note(ui, IconName::Info, "No compatible files found. This build runs Whisper GGML .bin models made for whisper.cpp. Safetensors, PyTorch, GGUF and other architectures need a different runtime.");
            }
        }
        if import {
            self.import_hub();
        }
        fine(ui, "Works with Whisper GGML conversions from any repository. Model code is never executed.");
        let example = ui.button("Try ggerganov/whisper.cpp").ghost().small();
        if example.disabled(!free).clicked() {
            self.hub_repo = "ggerganov/whisper.cpp".into();
            self.hub_revision = "main".into();
            self.inspect_hub();
        }
    }
    fn word_lists(&mut self, ui: &mut Ui<'_>) {
        let mut save = false;
        section(ui, "Your vocabulary");
        ui.text("Names, places, and words you use often. Saved locally.")
            .muted();
        ui.row().w_fill().gap(8).children(|ui| {
            let input = ui.text_input(&mut self.vocabulary);
            let input = input.placeholder("e.g. QuickTalk, Kubernetes, José");
            let mut add = input.aria_label("New vocabulary word").submitted();
            add |= ui
                .button("Add word")
                .icon(IconName::Plus)
                .outline()
                .clicked();
            let word = self.vocabulary.trim();
            if add && !word.is_empty() {
                self.config.vocabulary.push(word.into());
                self.vocabulary.clear();
                save = true;
            }
        });
        let mut gone = None;
        ui.flow().w_fill().gap(7).children(|ui| {
            for (i, word) in self.config.vocabulary.iter().enumerate() {
                let chip = ui.button(word).icon_end(IconName::Close).small();
                if chip.aria_label(format_args!("Remove {word}")).clicked() {
                    gone = Some(i);
                }
            }
        });
        if let Some(i) = gone {
            self.config.vocabulary.remove(i);
            save = true;
        }
        section(ui, "Say a little. Write a lot.");
        ui.text("Say a trigger on its own to insert your saved text.")
            .muted();
        let hint = "Spoken trigger, e.g. my signature";
        ui.text_input(&mut self.trigger)
            .placeholder(hint)
            .aria_label("Snippet trigger");
        let input = ui.textarea(&mut self.expansion).multiline(3);
        input
            .placeholder("The text to insert…")
            .aria_label("Snippet text");
        let trigger = self.trigger.trim();
        let add = ui
            .button("Add snippet")
            .icon(IconName::Plus)
            .outline()
            .clicked();
        if add && !trigger.is_empty() && !self.expansion.is_empty() {
            let text = std::mem::take(&mut self.expansion);
            self.config.snippets.push(Snippet {
                trigger: trigger.into(),
                text,
            });
            self.trigger.clear();
            save = true;
        }
        let mut gone = None;
        for (i, s) in self.config.snippets.iter().enumerate() {
            ui.row().w_fill().py(10).children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text(&s.trigger).font_medium();
                    ui.text(&s.text).muted();
                });
                if trash(ui, &format!("Remove snippet {}", s.trigger), false) {
                    gone = Some(i);
                }
            });
            ui.separator();
        }
        if let Some(i) = gone {
            self.config.snippets.remove(i);
            save = true;
        }
        if save {
            self.save();
        }
    }
    fn ai(&mut self, ui: &mut Ui<'_>) {
        let mut save = false;
        section(ui, "Optional intelligence");
        ui.text("Summaries and meeting questions use the provider you choose. Remote providers receive the text you ask them to process.").muted();
        setting(ui, "Provider", "", |ui| {
            let all = [
                ("ollama", "Local · Ollama"),
                ("compatible", "Cloud · Compatible API"),
            ];
            save |= pick(ui, "Provider", &mut self.config.ai_kind, &all);
        });
        save |= line(
            ui,
            "Service URL",
            &mut self.config.ai_url,
            "http://localhost:11434",
        );
        save |= line(ui, "Model", &mut self.config.ai_model, "qwen3:4b");
        if self.config.ai_kind == "ollama" {
            note(ui, IconName::ShieldCheck, "Run Ollama locally and download the model you choose. QuickTalk requests that the model unload after each response.");
        } else {
            let hint = "Stored in your operating system’s credential store";
            secret(ui, "API key", &mut self.ai_key, hint);
            if ui.button("Save API key").outline().clicked() {
                let key = std::mem::take(&mut self.ai_key);
                let work = move |_: &Handle| crate::save_api_key(key);
                self.run("", work, |main, ()| main.say("API key saved securely"));
            }
        }
        section(ui, "Optional speaker analysis");
        ui.text("Run the optional setup script, accept the model’s access terms, and enter the environment’s Python path. This downloads a separate model and can use several GB of memory. Keep original audio enabled for meetings you want to analyze.").muted();
        save |= line(
            ui,
            "Speaker environment Python",
            &mut self.config.speaker_python,
            "",
        );
        secret(ui, "Hugging Face read token", &mut self.speaker_key, "");
        if ui.button("Save model token").outline().clicked() {
            let key = std::mem::take(&mut self.speaker_key);
            let work = move |_: &Handle| crate::save_speaker_key(key);
            self.run("", work, |main, ()| main.say("Token stored securely"));
        }
        section(ui, "Your data");
        let about = "Allows retranscription. Uses additional disk space.";
        setting(ui, "Keep original audio", about, |ui| {
            let switch = ui.switch(&mut self.config.retain_audio, "");
            save |= switch.aria_label("Keep original audio").changed();
        });
        let about = "Meeting notes stay until you delete them.";
        setting(ui, "Dictation history", about, |ui| {
            let all = [
                (7, "7 days"),
                (30, "30 days"),
                (90, "90 days"),
                (0, "Until I delete it"),
            ];
            let select = ui.select(&mut self.config.history_days, &all);
            save |= select.aria_label("Dictation history").changed();
        });
        if save {
            self.save();
        }
    }
    fn calendars(&mut self, ui: &mut Ui<'_>) {
        section(ui, "Your next conversation");
        ui.text(
            "Connect a calendar with read-only access. No meeting starts recording automatically.",
        )
        .muted();
        setting(ui, "Calendar service", "", |ui| {
            let all = [
                ("google", "Google Calendar"),
                ("microsoft", "Outlook / Microsoft 365"),
            ];
            ui.select(&mut self.provider, &all)
                .aria_label("Calendar service");
        });
        let google = self.provider == "google";
        let config = &mut self.config;
        let id = if google {
            &mut config.google_client_id
        } else {
            &mut config.microsoft_client_id
        };
        if ui.key(google, |ui| line(ui, "Desktop OAuth client ID", id, "")) {
            self.save();
        }
        if google {
            secret(ui, "Desktop client secret", &mut self.calendar_secret, "");
        }
        ui.row().gap(8).children(|ui| {
            let busy = self.busy == "calendar";
            let name = if busy {
                "Waiting for sign-in…"
            } else {
                "Connect calendar"
            };
            let connect = ui.button(name).primary().loading(busy);
            if connect.disabled(!self.busy.is_empty()).clicked() && self.save() {
                let (provider, secret) = (self.provider.to_string(), self.calendar_secret.clone());
                let work = move |app: &Handle| crate::connect_calendar(app, provider, secret);
                self.run("calendar", work, |main, ()| {
                    main.calendar_secret.clear();
                    main.say("Calendar connected");
                });
            }
            if ui.button("Disconnect").outline().clicked() {
                let provider = self.provider;
                self.run(
                    "",
                    move |_| crate::disconnect_calendar(provider.into()),
                    |main, ()| {
                        main.events.clear();
                        main.say("Calendar disconnected");
                    },
                );
            }
        });
        note(ui, IconName::ShieldCheck, "This open-source build uses your own registered desktop OAuth application. The setup guide explains the client ID and loopback redirect settings. Credentials are kept in your system keychain.");
    }

    fn pill(&mut self, ui: &mut Ui<'_>) {
        // In the middle, just above the bottom of the screen.
        let screens = ui.monitors();
        let screen = screens.iter().find(|m| m.primary).or(screens.first());
        if let Some(b) = screen.map(|m| m.bounds) {
            ui.set_window_position(b.x + (b.w - 260.) / 2., b.y + b.h - 110.);
        }
        let elapsed = self.since.elapsed();
        ui.request_repaint_after(
            Duration::from_secs(1) - Duration::from_nanos(elapsed.subsec_nanos().into()),
        );
        let pill = ui
            .row()
            .fill()
            .px(18)
            .gap(12)
            .rounded(16)
            .border(1, Color::hex(0x495441));
        let pill = pill
            .bg(Color::hex(0x242c24))
            .text_color(Color::hex(0xedf2df))
            .text_size(13);
        pill.children(|ui| {
            ui.canvas(7, 7)
                .paint(|p| p.rounded(Rect::new(0., 0., 7., 7.), 3.5, Color::hex(0xdb8976)));
            lines(ui, 20., Color::hex(0xb4c58f));
            let processing = self.phase == Phase::Processing;
            ui.text(if processing {
                "Transcribing…"
            } else {
                "Listening…"
            });
            ui.spacer();
            if !processing {
                let time = ui
                    .text(clock(elapsed.as_secs_f64()))
                    .text_size(11)
                    .tabular_nums(true);
                time.text_color(Color::hex(0xa2ad98));
            }
        });
    }
    /// What needs the event loop: the tray, the shortcut and the first look at the data.
    fn start(&mut self, app: &mut AppControl<'_>) {
        self.started = true;
        let _ = self.app.0.waker.set(app.waker());
        if let Some(instance) = &self.instance {
            instance.wake_with(app.waker());
        }
        let handle = self.app.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            crate::shortcut(&handle, event.state == HotKeyState::Pressed);
        }));
        match GlobalHotKeyManager::new() {
            Ok(keys) => {
                let wanted = key(&self.config.shortcut);
                if let Err(e) = wanted.and_then(|k| keys.register(k).map_err(|e| e.to_string())) {
                    eprintln!("Shortcut registration: {e}");
                }
                self.shortcuts = Some(keys);
            }
            Err(e) => eprintln!("Shortcut registration: {e}"),
        }
        let icon = Bitmap::from_png(include_bytes!("../icons/32x32.png"));
        match icon
            .map_err(|e| e.to_string())
            .and_then(|i| Tray::new(crate::ID, &i).map_err(|e| e.to_string()))
        {
            Ok(tray) => {
                tray.wake_with(app.waker());
                tray.set_tooltip("QuickTalk");
                tray.set_menu(
                    &TrayMenu::new()
                        .item(TrayItem::new("show", "Open QuickTalk"))
                        .item(TrayItem::new("record", "Start / stop dictation"))
                        .item(TrayItem::new("quit", "Quit QuickTalk")),
                );
                self.tray = Some(tray);
            }
            Err(e) => eprintln!("Tray icon: {e}"),
        }
        self.refresh();
    }
}

impl App for Main {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.receive();
        if ui.window() != Window::MAIN {
            return self.pill(ui);
        }
        let narrow = ui.window_size().0 < 900.;
        let side = if narrow { 180. } else { 206. };
        ui.set_toast_position(ToastPosition::BottomCenter);
        ui.set_toast_insets(Edges {
            left: side,
            bottom: 96.,
            ..Edges::default()
        });
        if let Some(notice) = self.notice.take() {
            ui.toast(notice)
                .icon(IconName::Check)
                .duration(Duration::from_secs(3));
        }
        ui.row().fill().items_stretch().children(|ui| {
            self.sidebar(ui, side);
            ui.vertical_separator();
            self.main_area(ui, if narrow { 28 } else { 44 });
        });
        let about = "Its transcript, notes, and retained audio will be removed from this device.";
        let dialog = ui
            .alert_dialog("delete", "Delete this recording?")
            .description(about);
        if dialog
            .cancel("Keep it")
            .confirm("Delete recording")
            .danger()
            .confirmed()
        {
            let id = std::mem::take(&mut self.deleting);
            self.run(
                "",
                move |app| crate::delete_entry(app, id),
                |main, ()| {
                    main.selected = None;
                    main.refresh();
                    main.say("Recording deleted");
                },
            );
        }
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if !self.started {
            self.start(app);
        }
        self.receive();
        let launches: Vec<_> = self.instance.iter().flat_map(|i| i.activations()).collect();
        let mut show = app.reopened();
        for launch in launches {
            if launch.args().iter().any(|a| a == "--toggle-dictation") {
                crate::toggle(&self.app);
            } else {
                show = true;
            }
        }
        let clicks: Vec<_> = self.tray.iter().flat_map(Tray::events).collect();
        for click in clicks {
            match click {
                TrayEvent::Clicked => show = true,
                TrayEvent::Menu(id) if id == "show" => show = true,
                TrayEvent::Menu(id) if id == "record" => crate::toggle(&self.app),
                TrayEvent::Menu(id) if id == "quit" => {
                    if self.phase == Phase::Idle {
                        return app.quit();
                    }
                    self.error = "Finish or cancel the recording before quitting.".into();
                    show = true;
                }
                _ => {}
            }
        }
        if show {
            // Closing the window frees it; everything it shows lives here.
            app.open_window(Window::MAIN, options(&self.app));
            app.focus_window(Window::MAIN);
        }
        // Without a tray there is no way back to a closed window.
        if self.tray.is_none() && !show && !app.windows().contains(&Window::MAIN) {
            return app.quit();
        }
        // Wayland lets no window place itself, so Linux shows the state in the main window only.
        let pill = Window::named("recording");
        let there = app.windows().contains(&pill);
        if self.phase == Phase::Idle && there {
            app.close_window(pill);
        } else if self.phase == Phase::Recording && !there && !cfg!(target_os = "linux") {
            // Clicks go through it, so it never takes the keyboard from the app dictated into.
            let options = Options::new("QuickTalk · Recording")
                .size(260, 60)
                .resizable(false);
            let options = options
                .decorations(false)
                .transparent(true)
                .always_on_top(true);
            app.open_window(
                pill,
                options
                    .focused(false)
                    .skip_taskbar(true)
                    .click_through(true),
            );
        }
    }
}

// ---- Small pieces ----

fn key(shortcut: &str) -> Result<HotKey, String> {
    shortcut
        .parse()
        .map_err(|e: global_hotkey::hotkey::HotKeyParseError| e.to_string())
}
fn key_name(part: &str) -> String {
    let mac = cfg!(target_os = "macos");
    match part.trim().to_lowercase().as_str() {
        "commandorcontrol" | "commandorctrl" | "cmdorctrl" | "cmdorcontrol" => {
            if mac { "⌘" } else { "Ctrl" }.into()
        }
        "command" | "cmd" | "super" if mac => "⌘".into(),
        "control" | "ctrl" => if mac { "⌃" } else { "Ctrl" }.into(),
        "option" | "alt" => if mac { "⌥" } else { "Alt" }.into(),
        "shift" => "⇧".into(),
        other => other.into(),
    }
}
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}
fn percent(part: f64) -> Option<String> {
    (part > 0.).then(|| format!("{:.0}%", part * 100.))
}
/// The mark of QuickTalk: Lucide's "audio-lines" (ISC licence).
fn lines(ui: &mut Ui<'_>, size: f32, color: Color) {
    ui.canvas(size, size).pointer_events_none().paint(|p| {
        let s = size / 24.;
        for (x, top, height) in [
            (2., 10., 3.),
            (6., 6., 11.),
            (10., 3., 18.),
            (14., 8., 7.),
            (18., 5., 13.),
            (22., 10., 3.),
        ] {
            let bar = Rect::new((x - 1.) * s, (top - 1.) * s, 2. * s, (height + 2.) * s);
            p.rounded(bar, s, color);
        }
    });
}
/// A sheet of paper with the mark of the page on it, for an empty list.
fn art(ui: &mut Ui<'_>, icon: IconName) {
    let side = sidebar_color(&ui.theme());
    ui.canvas(140, 108).paint(|p| {
        let (line, paper, back) = (p.theme().border, p.theme().surface, p.theme().background);
        p.rounded(Rect::new(20., 4., 100., 100.), 50., side);
        p.circle((70., 54.), 50., 1., line);
        p.rounded(Rect::new(35., 14., 66., 80.), 8., line);
        p.rounded(Rect::new(36., 15., 64., 78.), 7., paper);
        for (i, (width, color)) in [
            (22., Color::hex(0xaab99a)),
            (40., line),
            (40., line),
            (26., line),
        ]
        .into_iter()
        .enumerate()
        {
            p.rounded(Rect::new(48., 32. + i as f32 * 10., width, 3.), 1.5, color);
        }
        p.rounded(Rect::new(78., 56., 48., 48.), 14., back);
        p.rounded(Rect::new(81., 59., 42., 42.), 11., Color::hex(0xe6edda));
        p.icon(icon, Rect::new(90., 68., 24., 24.), Color::hex(0x748761));
    });
}
/// A row that is one button for the pointer, the keyboard and screen readers.
fn row_button(
    ui: &mut Ui<'_>,
    name: &str,
    style: Style,
    fill: Option<Color>,
    children: impl FnOnce(&mut Ui<'_>),
) -> bool {
    let hover = ui.theme().muted;
    let (hit, row) = ui.container(style).children_with_response(|ui| {
        let hit = ui.column().absolute().inset(0).children(|ui| {
            let area = ui
                .canvas(Sizing::FILL, Sizing::FILL)
                .keys(&[Key::Enter, Key::Space])
                .rounded(7);
            area.aria_role(Role::Button).aria_label(name).paint(|p| {
                let (w, h) = p.size();
                let fill = if p.response().hovered() {
                    fill.or(Some(hover))
                } else {
                    fill
                };
                if let Some(color) = fill {
                    p.rounded(Rect::new(0., 0., w, h), 7., color);
                }
            })
        });
        children(ui);
        hit
    });
    let pressed = [Key::Enter, Key::Space]
        .iter()
        .any(|k| ui.key_pressed_on(&hit, *k));
    hit.clicked() || row.clicked() || pressed
}
fn entry_row(ui: &mut Ui<'_>, e: &Entry) -> bool {
    let t = ui.theme();
    let title = if e.title.is_empty() {
        "Untitled recording"
    } else {
        &e.title
    };
    let text = if e.text.is_empty() {
        match e.status.as_str() {
            "recording" => "Recording in progress…",
            "processing" => "Transcribing locally…",
            "failed" => "Needs attention · tap to retry",
            "interrupted" => "Interrupted · audio saved",
            _ => "Ready to transcribe",
        }
    } else {
        // Only one line shows, so a transcript of hours need not be measured.
        let end = e
            .text
            .char_indices()
            .nth(300)
            .map_or(e.text.len(), |(i, _)| i);
        e.text[..end].lines().next().unwrap_or("")
    };
    let mut clicked = false;
    ui.column().w_fill().h(74).children(|ui| {
        clicked = row_button(
            ui,
            title,
            Style::row().w_fill().h(73).px(4).gap(13),
            None,
            |ui| {
                ui.row()
                    .size(36, 36)
                    .center()
                    .rounded(9)
                    .bg(sidebar_color(&t))
                    .children(|ui| {
                        if e.kind == "meeting" {
                            ui.icon(IconName::FileText).size(18).text_color(SAGE);
                        } else {
                            lines(ui, 18., SAGE);
                        }
                    });
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.text(title).font_medium().truncate();
                    ui.text(text).text_size(11).muted().truncate();
                });
                ui.column()
                    .items_end()
                    .gap(5)
                    .text_size(10)
                    .muted()
                    .children(|ui| {
                        ui.text(local(&e.created, "%b %-d"));
                        ui.text(clock(e.duration));
                    });
                ui.icon(IconName::ChevronRight)
                    .size(16)
                    .text_color(t.muted_foreground);
            },
        );
        ui.separator();
    });
    clicked
}
fn eyebrow(ui: &mut Ui<'_>, text: &str) {
    ui.text(text)
        .text_size(9)
        .font_semibold()
        .letter_spacing(1.4)
        .muted();
}
fn fine(ui: &mut Ui<'_>, text: impl std::fmt::Display) {
    ui.text(text).text_size(11).muted();
}
fn section(ui: &mut Ui<'_>, title: &str) {
    ui.column().pt(12).children(|ui| {
        ui.heading(title).text_size(14).font_medium();
    });
}
fn setting(ui: &mut Ui<'_>, title: &str, about: &str, control: impl FnOnce(&mut Ui<'_>)) {
    ui.row().w_fill().py(6).gap(20).children(|ui| {
        ui.column().w_fill().gap(4).children(|ui| {
            ui.text(title).font_medium();
            if !about.is_empty() {
                fine(ui, about);
            }
        });
        control(ui);
    });
    ui.separator();
}
/// A choice from a fixed list for a setting kept as text. Returns whether it changed.
fn pick(
    ui: &mut Ui<'_>,
    name: &str,
    value: &mut String,
    all: &[(&'static str, &'static str)],
) -> bool {
    // A value from a newer version stays as it is until the user picks another.
    let mut now = all
        .iter()
        .map(|(id, _)| *id)
        .find(|id| id == value)
        .unwrap_or("");
    let changed = ui.select(&mut now, all).w(220).aria_label(name).changed();
    if changed {
        *value = now.into();
    }
    changed
}
/// A labelled text setting. Returns whether the user left the field.
fn line(ui: &mut Ui<'_>, name: &str, value: &mut String, hint: &str) -> bool {
    ui.field(name)
        .children(|ui| ui.text_input(value).placeholder(hint).lost_focus())
}
fn secret(ui: &mut Ui<'_>, name: &str, value: &mut String, hint: &str) {
    ui.field(name).children(|ui| {
        ui.text_input(value).password().placeholder(hint);
    });
}
fn note(ui: &mut Ui<'_>, icon: IconName, text: &str) {
    let t = ui.theme();
    let card = ui
        .row()
        .w_fill()
        .p(15)
        .gap(12)
        .items_start()
        .rounded(8)
        .bg(sidebar_color(&t));
    card.children(|ui| {
        ui.icon(icon).size(18).text_color(t.muted_foreground);
        ui.text(text).muted().line_height(19).w_fill();
    });
}
fn model_card(ui: &mut Ui<'_>, chosen: bool, children: impl FnOnce(&mut Ui<'_>)) {
    let t = ui.theme();
    let border = if chosen {
        Color::hex(0xacbd99)
    } else {
        t.border
    };
    let card = ui
        .row()
        .w_fill()
        .px(16)
        .py(16)
        .gap(12)
        .rounded(10)
        .border(1, border);
    card.when(chosen, |c| c.bg(t.surface)).children(|ui| {
        lines(ui, 22., SAGE);
        children(ui);
    });
}
fn choose(ui: &mut Ui<'_>, chosen: bool) -> bool {
    let button = ui
        .button(if chosen { "Selected" } else { "Use model" })
        .outline()
        .small();
    button.when(chosen, |b| b.icon(IconName::Check)).clicked()
}
fn trash(ui: &mut Ui<'_>, name: &str, off: bool) -> bool {
    let button = ui
        .button(name)
        .icon(IconName::Trash)
        .icon_only()
        .ghost()
        .small();
    button.tooltip(name).disabled(off).clicked()
}

#[cfg(test)]
mod tests;
