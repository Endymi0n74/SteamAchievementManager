#![cfg_attr(not(test), windows_subsystem = "windows")]
//! SAM.Picker – picks an owned Steam game and launches SAM.Game for it.
//!
//! Rust port of the C# WinForms picker. The Steam client stays on the UI
//! thread; only downloads (game list, logos, updates) run on worker threads and
//! report back through channels.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, FontId, Layout, Rect, Sense, TextureHandle,
    TextureOptions, Vec2, ViewportCommand,
};
use sam_core::steam::{CallbackEvent, Client, ClientInitializeError, ClientInitializeFailure};
use sam_core::{games, http, update, win};

const GAMES_URL: &str = "https://gib.me/sam/games.xml";
const ROW_HEIGHT: f32 = 73.0;
const LOGO_WIDTH: f32 = 184.0;
const LOGO_HEIGHT: f32 = 69.0;
const MAX_LOGO_DOWNLOADS: usize = 4;
const CATALOGUE_CHUNK: usize = 250;

enum UpdateMessage {
    Checked(update::UpdateCheckResult),
    Progress(String),
    Applied(Result<(), String>),
}

struct GameInfo {
    name: String,
    kind: String,
    image_url: Option<String>,
}

#[derive(Clone, Copy)]
struct FilterOptions {
    normal: bool,
    demo: bool,
    mods: bool,
    junk: bool,
}

impl Default for FilterOptions {
    fn default() -> Self {
        // Same defaults as the C# picker: only full games are shown at first.
        Self {
            normal: true,
            demo: false,
            mods: false,
            junk: false,
        }
    }
}

impl FilterOptions {
    fn wants(&self, kind: &str) -> bool {
        match kind {
            "normal" => self.normal,
            "demo" => self.demo,
            "mod" => self.mods,
            "junk" => self.junk,
            _ => true,
        }
    }
}

/// Applies the name search and type filter, sorted by display name.
fn filtered_game_ids(
    games: &HashMap<u32, GameInfo>,
    search: &str,
    filters: &FilterOptions,
) -> Vec<u32> {
    let name_search = if search.is_empty() {
        None
    } else {
        Some(search.to_lowercase())
    };

    let mut matched: Vec<(u32, &str)> = Vec::new();
    for (id, game) in games {
        if let Some(needle) = &name_search {
            if !game.name.to_lowercase().contains(needle.as_str()) {
                continue;
            }
        }
        if !filters.wants(&game.kind) {
            continue;
        }
        matched.push((*id, game.name.as_str()));
    }
    matched.sort_by_key(|(_, name)| name.to_lowercase());
    matched.into_iter().map(|(id, _)| id).collect()
}

struct PickerApp {
    client: Client,
    ctx: egui::Context,

    games: HashMap<u32, GameInfo>,
    filtered: Vec<u32>,
    selected: Option<u32>,
    search: String,
    filters: FilterOptions,
    status: String,

    add_text: String,

    catalogue: VecDeque<(u32, String)>,
    list_busy: bool,
    list_tx: Sender<Result<String, String>>,
    list_rx: Receiver<Result<String, String>>,

    logos: HashMap<String, Option<TextureHandle>>,
    logo_pending: HashSet<String>,
    logo_in_flight: usize,
    logo_tx: Sender<(String, Option<Vec<u8>>)>,
    logo_rx: Receiver<(String, Option<Vec<u8>>)>,

    update_busy: bool,
    update_manual: bool,
    update_tx: Sender<UpdateMessage>,
    update_rx: Receiver<UpdateMessage>,
}

fn main() {
    let install = win::steam_install_path();
    if let (Some(install), Some(startup)) = (install, win::exe_dir()) {
        if win::same_directory(Path::new(&install), &startup) {
            win::error(
                "Error",
                "This tool declines to being run from the Steam directory.",
            );
            return;
        }
    }

    let mut client = Client::default();
    if let Err(error) = try_initialize(&mut client) {
        win::error("Error", &describe_initialize_failure(&error));
        return;
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 620.0])
            .with_min_inner_size([720.0, 400.0])
            .with_title(title()),
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "Steam Achievement Manager",
        options,
        Box::new(move |cc| Ok(Box::new(PickerApp::new(cc, client)))),
    ) {
        win::error(
            "Steam Achievement Manager",
            &format!("An unexpected error occurred:\n\n{error}"),
        );
    }
}

fn title() -> String {
    format!(
        "Steam Achievement Manager {} | Pick a game... Any game...",
        update::current_version().display3()
    )
}

fn try_initialize(client: &mut Client) -> Result<(), ClientInitializeError> {
    match client.initialize(0) {
        Ok(()) => Ok(()),
        Err(error) if error.failure == ClientInitializeFailure::CreateSteamPipe => {
            // Steam may still be starting up; give it one chance before giving up.
            std::thread::sleep(Duration::from_millis(2000));
            client.initialize(0)
        }
        Err(error) => Err(error),
    }
}

fn describe_initialize_failure(error: &ClientInitializeError) -> String {
    const START_STEAM: &str = "Steam could not be reached. Please make sure Steam is running, then start this tool again.";
    let message = &error.message;
    match error.failure {
        ClientInitializeFailure::GetInstallPath => {
            format!("Could not find the Steam installation.\n\n({message})")
        }
        ClientInitializeFailure::Load => {
            format!("Could not load the Steam client library.\n\n({message})")
        }
        ClientInitializeFailure::CreateSteamClient => {
            format!("Could not create the Steam client interface.\n\n({message})")
        }
        ClientInitializeFailure::GetInterfaces => format!(
            "Steam did not provide the expected interfaces.\nYour Steam client may be too old or still starting up.\n\n({message})"
        ),
        ClientInitializeFailure::ConnectToGlobalUser => format!(
            "{START_STEAM}\n\nIf you have a game through Family Share, it may be locked because the\nFamily Share account is actively playing a game.\n\n({message})"
        ),
        ClientInitializeFailure::AppIdMismatch => format!(
            "The requested application does not match the running Steam client.\n\n({message})"
        ),
        _ => format!("{START_STEAM}\n\n({message})"),
    }
}

fn decode_texture(ctx: &egui::Context, key: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let color_image = ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    Some(ctx.load_texture(key.to_string(), color_image, TextureOptions::LINEAR))
}

impl PickerApp {
    fn new(cc: &eframe::CreationContext<'_>, client: Client) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let (list_tx, list_rx) = mpsc::channel();
        let (logo_tx, logo_rx) = mpsc::channel();
        let (update_tx, update_rx) = mpsc::channel();

        let mut app = Self {
            client,
            ctx: cc.egui_ctx.clone(),
            games: HashMap::new(),
            filtered: Vec::new(),
            selected: None,
            search: String::new(),
            filters: FilterOptions::default(),
            status: String::new(),
            add_text: String::new(),
            catalogue: VecDeque::new(),
            list_busy: false,
            list_tx,
            list_rx,
            logos: HashMap::new(),
            logo_pending: HashSet::new(),
            logo_in_flight: 0,
            logo_tx,
            logo_rx,
            update_busy: false,
            update_manual: false,
            update_tx,
            update_rx,
        };

        app.start_add_games();
        // Silent background check: problems are ignored unless the user asks.
        app.check_for_updates(false);
        app
    }

    // ---------------------------------------------------------------------
    // Background work
    // ---------------------------------------------------------------------

    fn start_add_games(&mut self) {
        self.games.clear();
        self.filtered.clear();
        self.selected = None;
        self.catalogue.clear();
        self.status = "Downloading game list...".to_string();
        self.list_busy = true;

        let tx = self.list_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = http::get_string(GAMES_URL, &[]);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn finish_list(&mut self) {
        self.list_busy = false;
        self.refresh_games(true);

        // Ownership is decided by SteamApps008.IsSubscribedApp; when some other
        // tool fakes licences, Steam claims ownership of the whole catalogue.
        if self.games.len() > 5000 {
            self.status = format!(
                "Steam reports {} owned games, which no account realistically has: something (a licence faking tool) is telling Steam that you own everything.",
                self.games.len()
            );
        }
    }

    fn add_game_entry(&mut self, id: u32, kind: &str) {
        let name = self.client.get_app_data(id, "name").unwrap_or_default();
        let image_url = self.game_image_url(id);
        self.games.insert(
            id,
            GameInfo {
                name,
                kind: kind.to_string(),
                image_url,
            },
        );
    }

    fn process_catalogue(&mut self) {
        if !self.list_busy || self.catalogue.is_empty() {
            return;
        }
        let mut added = false;
        for _ in 0..CATALOGUE_CHUNK {
            let Some((id, kind)) = self.catalogue.pop_front() else {
                break;
            };
            if self.games.contains_key(&id) {
                continue;
            }
            if !self.client.owns_app(id) {
                continue;
            }
            self.add_game_entry(id, &kind);
            added = true;
        }

        if self.catalogue.is_empty() {
            self.finish_list();
        } else if added {
            self.refresh_games(false);
        }
    }

    fn request_logo(&mut self, url: String) {
        if self.logo_pending.contains(&url) || self.logos.contains_key(&url) {
            return;
        }
        self.logo_pending.insert(url.clone());
        self.logo_in_flight += 1;
        let tx = self.logo_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let data = http::get(&url, &[], None).ok();
            let _ = tx.send((url, data));
            ctx.request_repaint();
        });
    }

    fn poll_channels(&mut self) {
        while let Ok(result) = self.list_rx.try_recv() {
            match result {
                Ok(xml) => {
                    let parsed = games::parse_games_xml(&xml);
                    let mut seen = HashSet::new();
                    self.catalogue = parsed
                        .into_iter()
                        .filter(|(id, _)| seen.insert(*id))
                        .collect();
                    self.status = "Checking game ownership...".to_string();
                    if self.catalogue.is_empty() {
                        self.finish_list();
                    }
                }
                Err(error) => {
                    self.list_busy = false;
                    win::error(
                        "Error",
                        &format!(
                            "Could not download the game list.\nCheck your network connection (and proxy settings, if any).\n\n({error})"
                        ),
                    );
                    // Spacewar, for testing without a library.
                    if !self.games.contains_key(&480) && self.client.owns_app(480) {
                        self.add_game_entry(480, "normal");
                    }
                    self.finish_list();
                }
            }
        }

        while let Ok((url, data)) = self.logo_rx.try_recv() {
            self.logo_in_flight = self.logo_in_flight.saturating_sub(1);
            self.logo_pending.remove(&url);
            let texture = data
                .as_deref()
                .and_then(|bytes| decode_texture(&self.ctx, &url, bytes));
            self.logos.insert(url, texture);
        }

        while let Ok(message) = self.update_rx.try_recv() {
            match message {
                UpdateMessage::Checked(result) => self.on_update_checked(result),
                UpdateMessage::Progress(text) => self.status = text,
                UpdateMessage::Applied(Ok(())) => {
                    self.status = "Update installed. Restarting...".to_string();
                    self.ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                UpdateMessage::Applied(Err(error)) => {
                    self.update_busy = false;
                    self.status = "Update failed.".to_string();
                    win::error(
                        "Update",
                        &format!("Could not install the update.\n\n({error})"),
                    );
                }
            }
        }
    }

    fn pump_steam(&mut self) {
        for event in self.client.pump_callbacks() {
            if let CallbackEvent::AppDataChanged { id, success: true } = event {
                if !self.games.contains_key(&id) {
                    continue;
                }
                let name = self.client.get_app_data(id, "name").unwrap_or_default();
                let image_url = self.game_image_url(id);
                if let Some(game) = self.games.get_mut(&id) {
                    game.name = name;
                    if game.image_url.is_none() {
                        game.image_url = image_url;
                    }
                }
                self.refresh_games(false);
            }
        }
    }

    // ---------------------------------------------------------------------
    // Update flow
    // ---------------------------------------------------------------------

    fn check_for_updates(&mut self, manual: bool) {
        if self.update_busy {
            if manual {
                self.status = "An update check is already running.".to_string();
            }
            return;
        }
        self.update_busy = true;
        self.update_manual = manual;
        if manual {
            self.status = "Checking for updates...".to_string();
        }

        let tx = self.update_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = update::check();
            let _ = tx.send(UpdateMessage::Checked(result));
            ctx.request_repaint();
        });
    }

    fn on_update_checked(&mut self, result: update::UpdateCheckResult) {
        self.update_busy = false;
        let manual = self.update_manual;

        if let Some(error) = result.error {
            if !manual {
                return;
            }
            self.status.clear();
            win::warning(
                "Update",
                &format!("Could not check for updates.\n\n({error})"),
            );
            return;
        }

        let Some(info) = result.update else {
            if !manual {
                return;
            }
            self.status.clear();
            win::info(
                "Update",
                &format!(
                    "Steam Achievement Manager is up to date (version {}).",
                    update::current_version().display3()
                ),
            );
            return;
        };

        let answer = win::confirm(
            "Update available",
            &format!(
                "A new version is available: {} (you are running {}).\n\nDownload and install it now?\n\nSAM will close, replace its own files and restart.\nNothing in Steam (achievements or statistics) is touched.",
                info.tag,
                update::current_version().display3()
            ),
            win::ConfirmIcon::Information,
        );
        if !answer {
            if manual {
                self.status.clear();
            }
            return;
        }

        self.apply_update(info);
    }

    fn apply_update(&mut self, info: update::UpdateInfo) {
        if self.update_busy {
            return;
        }
        self.update_busy = true;
        let tx = self.update_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let report = |message: &str| {
                let _ = tx.send(UpdateMessage::Progress(message.to_string()));
                ctx.request_repaint();
            };
            let result = update::download_and_apply(&info, &report);
            let _ = tx.send(UpdateMessage::Applied(result));
            ctx.request_repaint();
        });
    }

    // ---------------------------------------------------------------------
    // Game list
    // ---------------------------------------------------------------------

    fn game_image_url(&self, id: u32) -> Option<String> {
        let language = self
            .client
            .current_game_language()
            .filter(|language| !language.is_empty())
            .unwrap_or_else(|| "english".to_string());

        let key = format!("small_capsule/{language}");
        if let Some(candidate) = self.client.get_app_data(id, &key).filter(|s| !s.is_empty()) {
            return Some(format!(
                "https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps/{id}/{candidate}"
            ));
        }

        if language != "english" {
            if let Some(candidate) = self
                .client
                .get_app_data(id, "small_capsule/english")
                .filter(|s| !s.is_empty())
            {
                return Some(format!(
                    "https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps/{id}/{candidate}"
                ));
            }
        }

        if let Some(candidate) = self
            .client
            .get_app_data(id, "logo")
            .filter(|s| !s.is_empty())
        {
            return Some(format!(
                "https://cdn.steamstatic.com/steamcommunity/public/images/apps/{id}/{candidate}.jpg"
            ));
        }

        None
    }

    fn refresh_games(&mut self, select_first: bool) {
        self.filtered = filtered_game_ids(&self.games, &self.search, &self.filters);

        self.status = format!(
            "Displaying {} games. Total {} games.",
            self.filtered.len(),
            self.games.len()
        );

        if select_first && !self.filtered.is_empty() {
            self.selected = Some(self.filtered[0]);
        }
    }

    fn add_game(&mut self) {
        if self.list_busy {
            // The game map is being filled; adding now would be lost.
            return;
        }

        let Ok(id) = self.add_text.trim().parse::<u32>() else {
            win::error("Error", "Please enter a valid game ID.");
            return;
        };

        if !self.client.owns_app(id) {
            win::error("Error", "You don't own that game.");
            return;
        }

        // Only one app will be shown now, so drop the requests still queued.
        self.logo_pending.clear();

        self.add_text.clear();
        self.games.clear();
        self.selected = None;
        self.add_game_entry(id, "normal");
        self.filters.normal = true;
        self.refresh_games(true);
    }

    fn activate_game(&mut self, id: u32) {
        let Some(dir) = win::exe_dir() else {
            win::error("Error", "Failed to start SAM.Game.exe.");
            return;
        };
        let result = Command::new(dir.join("SAM.Game.exe"))
            .arg(id.to_string())
            .spawn();
        if result.is_err() {
            win::error("Error", "Failed to start SAM.Game.exe.");
        }
    }

    // ---------------------------------------------------------------------
    // UI
    // ---------------------------------------------------------------------

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.list_busy, egui::Button::new("Refresh"))
                .clicked()
            {
                self.add_text.clear();
                self.start_add_games();
            }

            ui.separator();

            ui.label("Filter:");
            let mut changed = false;
            changed |= ui.toggle_value(&mut self.filters.normal, "Games").changed();
            changed |= ui.toggle_value(&mut self.filters.demo, "Demos").changed();
            changed |= ui.toggle_value(&mut self.filters.mods, "Mods").changed();
            changed |= ui.toggle_value(&mut self.filters.junk, "Junk").changed();
            if changed {
                self.refresh_games(true);
            }

            ui.separator();

            ui.label("Search:");
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .desired_width(170.0)
                    .hint_text("Game name"),
            );
            if search.changed() {
                self.refresh_games(false);
            }

            ui.separator();

            ui.label("Add game:");
            let add = ui.add(
                egui::TextEdit::singleline(&mut self.add_text)
                    .desired_width(70.0)
                    .hint_text("ID"),
            );
            let submitted = add.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let clicked = ui
                .add_enabled(!self.list_busy, egui::Button::new("Add"))
                .clicked();
            if clicked || submitted {
                self.add_game();
            }

            ui.separator();

            if ui
                .add_enabled(!self.update_busy, egui::Button::new("Check for updates"))
                .clicked()
            {
                self.check_for_updates(true);
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(&self.status);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.logo_in_flight > 0 {
                    ui.label(format!("Downloading {} game icons...", self.logo_in_flight));
                }
            });
        });
    }

    fn game_list(&mut self, ui: &mut egui::Ui) {
        let total = self.filtered.len();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, ROW_HEIGHT, total, |ui, range| {
                for index in range {
                    let Some(&id) = self.filtered.get(index) else {
                        continue;
                    };
                    let Some(game) = self.games.get(&id) else {
                        continue;
                    };
                    let name = game.name.clone();
                    let url = game.image_url.clone();

                    if let Some(url) = &url {
                        if !self.logos.contains_key(url)
                            && !self.logo_pending.contains(url)
                            && self.logo_in_flight < MAX_LOGO_DOWNLOADS
                        {
                            self.request_logo(url.clone());
                        }
                    }

                    let (rect, response) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), ROW_HEIGHT),
                        Sense::click(),
                    );
                    let selected = self.selected == Some(id);
                    if selected {
                        ui.painter()
                            .rect_filled(rect, 0.0, Color32::from_rgb(0, 90, 158));
                    } else if response.hovered() {
                        ui.painter()
                            .rect_filled(rect, 0.0, Color32::from_rgb(36, 36, 36));
                    }

                    let logo_rect = Rect::from_min_size(
                        rect.min + Vec2::new(2.0, 2.0),
                        Vec2::new(LOGO_WIDTH, LOGO_HEIGHT),
                    );
                    let texture = url
                        .as_ref()
                        .and_then(|url| self.logos.get(url))
                        .and_then(|entry| entry.as_ref());
                    match texture {
                        Some(texture) => {
                            ui.painter().image(
                                texture.id(),
                                logo_rect,
                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        None => {
                            ui.painter()
                                .rect_filled(logo_rect, 0.0, Color32::from_rgb(80, 80, 80));
                        }
                    }

                    let text_x = logo_rect.max.x + 10.0;
                    let clip = Rect::from_min_max(
                        egui::pos2(text_x, rect.min.y),
                        egui::pos2(rect.max.x - 4.0, rect.max.y),
                    );
                    ui.painter().with_clip_rect(clip).text(
                        egui::pos2(text_x, rect.center().y),
                        Align2::LEFT_CENTER,
                        &name,
                        FontId::proportional(15.0),
                        Color32::from_gray(235),
                    );

                    if response.clicked() {
                        self.selected = Some(id);
                    }
                    if response.double_clicked() {
                        self.selected = Some(id);
                        self.activate_game(id);
                    }
                }
            });
    }
}

impl eframe::App for PickerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_channels();
        self.pump_steam();
        self.process_catalogue();

        egui::Panel::top("picker_toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("picker_status").show(ui, |ui| self.status_bar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::from_rgb(12, 12, 12)))
            .show(ui, |ui| self.game_list(ui));

        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str, kind: &str) -> GameInfo {
        GameInfo {
            name: name.to_string(),
            kind: kind.to_string(),
            image_url: None,
        }
    }

    #[test]
    fn default_filters_show_only_full_games() {
        let filters = FilterOptions::default();
        assert!(filters.wants("normal"));
        assert!(!filters.wants("demo"));
        assert!(!filters.wants("mod"));
        assert!(!filters.wants("junk"));
        assert!(filters.wants("something-else"));
    }

    #[test]
    fn filtering_hides_disabled_types_and_sorts_by_name() {
        let mut games = HashMap::new();
        games.insert(1, game("zeta", "normal"));
        games.insert(2, game("Alpha", "normal"));
        games.insert(3, game("Demo", "demo"));
        games.insert(4, game("Mod", "mod"));
        assert_eq!(
            filtered_game_ids(&games, "", &FilterOptions::default()),
            vec![2, 1]
        );
        let all = FilterOptions {
            normal: true,
            demo: true,
            mods: true,
            junk: true,
        };
        assert_eq!(filtered_game_ids(&games, "", &all), vec![2, 3, 4, 1]);
    }

    #[test]
    fn filtering_matches_names_case_insensitively() {
        let mut games = HashMap::new();
        games.insert(10, game("Half-Life 2", "normal"));
        games.insert(20, game("Portal", "normal"));
        let filters = FilterOptions::default();
        assert_eq!(filtered_game_ids(&games, "half", &filters), vec![10]);
        assert!(filtered_game_ids(&games, "nothing", &filters).is_empty());
    }
}
