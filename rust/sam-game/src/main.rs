#![cfg_attr(not(test), windows_subsystem = "windows")]
//! SAM.Game – manages the achievements and statistics of one Steam app.
//!
//! Rust port of the C# WinForms manager. The Steam client stays on the UI
//! thread; only icon downloads run on worker threads.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, FontId, Rect, Sense, TextureHandle, TextureOptions,
    Vec2,
};
use sam_core::keyvalue::KeyValue;
use sam_core::schema::{self, AchievementDef, ParsedSchema, StatDef};
use sam_core::stats::{FloatStat, IntStat, Stat};
use sam_core::steam::{CallbackEvent, Client, ClientInitializeFailure};
use sam_core::{errors, time, update, win};

const CONFIRMATION_TIMEOUT: Duration = Duration::from_secs(15);
const MINIMUM_SEARCH_LENGTH: usize = 3;
const ICON_ROW_HEIGHT: f32 = 70.0;
const ICON_SIZE: f32 = 64.0;
const STAT_ROW_HEIGHT: f32 = 26.0;
const MAX_ICON_DOWNLOADS: usize = 4;
const NAME_COLUMN_WIDTH: f32 = 240.0;
const DESCRIPTION_COLUMN_WIDTH: f32 = 290.0;
const UNLOCK_COLUMN_WIDTH: f32 = 150.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Achievements,
    Statistics,
}

struct AchievementRow {
    id: String,
    display_name: String,
    description: String,
    /// State reported by Steam at the last refresh.
    achieved: bool,
    /// Pending state when the user ticked the row, otherwise `achieved`.
    checked: bool,
    unlock_time: Option<u32>,
    permission: i32,
    /// Icon asset name for the current (not pending) state.
    asset: String,
}

struct StatRow {
    stat: Stat,
    edit: String,
    error: Option<String>,
}

struct ManagerApp {
    client: Client,
    ctx: egui::Context,
    game_id: u64,

    achievement_defs: Vec<AchievementDef>,
    stat_defs: Vec<StatDef>,
    rows: Vec<AchievementRow>,
    stat_rows: Vec<StatRow>,
    pending: HashMap<String, bool>,
    skipped_achievements: usize,
    skipped_stats: usize,

    display_language: Option<String>,
    default_language: String,
    languages: Vec<String>,
    schema_failure_reason: Option<String>,

    status: String,
    retrieve_pending: Option<Instant>,
    store_pending: Option<Instant>,
    store_summary: Option<String>,
    input_enabled: bool,

    search: String,
    show_locked_only: bool,
    show_unlocked_only: bool,
    enable_stats_editing: bool,
    sort_column: usize,
    sort_ascending: bool,
    /// Horizontal offset of the Name column, measured on the last painted row so
    /// the header stays lined up with the checkbox and icon block.
    name_column_offset: f32,
    tab: Tab,

    icons: HashMap<String, Option<TextureHandle>>,
    icon_pending: HashSet<String>,
    icon_in_flight: usize,
    icon_tx: Sender<(String, Option<Vec<u8>>)>,
    icon_rx: Receiver<(String, Option<Vec<u8>>)>,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        let result = win::exe_dir()
            .ok_or_else(|| "Could not locate SAM.Picker.exe.".to_string())
            .and_then(|dir| {
                Command::new(dir.join("SAM.Picker.exe"))
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            });
        if let Err(error) = result {
            win::error(
                "Error",
                &format!("Could not start SAM.Picker.exe:\n{error}"),
            );
        }
        return;
    }

    let Ok(app_id) = args[0].parse::<i64>() else {
        win::error(
            "Error",
            "Could not parse application ID from command line argument.",
        );
        return;
    };

    if let (Some(install), Some(startup)) = (win::steam_install_path(), win::exe_dir()) {
        if win::same_directory(Path::new(&install), &startup) {
            win::error(
                "Error",
                "This tool declines to being run from the Steam directory.",
            );
            return;
        }
    }

    let mut client = Client::default();
    if let Err(error) = client.initialize(app_id as u64) {
        let message = if error.failure == ClientInitializeFailure::ConnectToGlobalUser {
            format!(
                "Steam is not running. Please start Steam then run this tool again.\n\nIf you have the game through Family Share, the game may be locked due to\nthe Family Share account actively playing a game.\n\n({})",
                error.message
            )
        } else if !error.message.is_empty() {
            format!(
                "Steam is not running. Please start Steam then run this tool again.\n\n({})",
                error.message
            )
        } else {
            "Steam is not running. Please start Steam then run this tool again.".to_string()
        };
        win::error("Error", &message);
        return;
    }

    let game_id = app_id as u64;
    let game_name = client
        .get_app_data(game_id as u32, "name")
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| game_id.to_string());
    let title = format!(
        "Steam Achievement Manager {} | {game_name}",
        update::current_version().display3()
    );
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 640.0])
            .with_min_inner_size([760.0, 480.0])
            .with_title(title),
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "Steam Achievement Manager",
        options,
        Box::new(move |cc| Ok(Box::new(ManagerApp::new(cc, client, game_id)))),
    ) {
        win::error(
            "Steam Achievement Manager",
            &format!("An unexpected error occurred:\n\n{error}"),
        );
    }
}

fn decode_texture(ctx: &egui::Context, key: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let color_image = ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    Some(ctx.load_texture(key.to_string(), color_image, TextureOptions::LINEAR))
}

fn draw_cell(ui: &mut egui::Ui, text: &str, width: f32, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::hover());
    ui.painter().with_clip_rect(rect).text(
        rect.left_center() + Vec2::new(2.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(14.0),
        color,
    );
    response.on_hover_text(text)
}

fn sort_achievement_rows(rows: &mut [AchievementRow], column: usize, ascending: bool) {
    rows.sort_by(|left, right| {
        let mut result = if column == 2 {
            // Unlock time: chronological, never-unlocked entries first.
            match (left.unlock_time, right.unlock_time) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
                (Some(a), Some(b)) => a.cmp(&b),
            }
        } else {
            let left_text = if column == 1 {
                &left.description
            } else {
                &left.display_name
            };
            let right_text = if column == 1 {
                &right.description
            } else {
                &right.display_name
            };
            left_text.to_lowercase().cmp(&right_text.to_lowercase())
        };

        if result == Ordering::Equal {
            result = left
                .display_name
                .to_lowercase()
                .cmp(&right.display_name.to_lowercase());
        }
        if ascending {
            result
        } else {
            result.reverse()
        }
    });
}

fn pending_changes(pending: &HashMap<String, bool>) -> Vec<(String, bool)> {
    pending
        .iter()
        .filter(|(id, _)| !id.is_empty())
        .map(|(id, value)| (id.clone(), *value))
        .collect()
}

/// Parses the text of a stat row and keeps the previous value when the text is
/// refused. An unchanged text leaves the last error alone: egui reports
/// `lost_focus` on two frames in a row, so the second pass must not wipe it.
fn commit_stat_row(row: &mut StatRow) {
    if row.edit == row.stat.value_text() {
        return;
    }
    let result = match &mut row.stat {
        Stat::Int(stat) => stat.set_text(&row.edit),
        Stat::Float(stat) => stat.set_text(&row.edit),
    };
    row.error = result.err().map(|error| error.to_string());
    row.edit = row.stat.value_text();
}

/// Status line shown once the stats were retrieved: counts come from Steam's
/// schema, not from the rows the current filter happens to display.
fn build_retrieved_status(
    achievement_count: usize,
    skipped_achievements: usize,
    skipped_stats: usize,
    statistics: usize,
    language: &str,
) -> String {
    let unavailable = skipped_achievements + skipped_stats;
    let achievements = achievement_count.saturating_sub(skipped_achievements);
    let suffix = if unavailable > 0 {
        format!(" ({skipped_achievements} achievements and {skipped_stats} statistics unavailable)")
    } else {
        String::new()
    };
    format!("Retrieved {achievements} achievements and {statistics} statistics{suffix}, language: {language}.")
}

impl ManagerApp {
    fn new(cc: &eframe::CreationContext<'_>, client: Client, game_id: u64) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let (icon_tx, icon_rx) = mpsc::channel();

        let mut app = Self {
            client,
            ctx: cc.egui_ctx.clone(),
            game_id,
            achievement_defs: Vec::new(),
            stat_defs: Vec::new(),
            rows: Vec::new(),
            stat_rows: Vec::new(),
            pending: HashMap::new(),
            skipped_achievements: 0,
            skipped_stats: 0,
            display_language: None,
            default_language: "english".to_string(),
            languages: Vec::new(),
            schema_failure_reason: None,
            status: String::new(),
            retrieve_pending: None,
            store_pending: None,
            store_summary: None,
            input_enabled: true,
            search: String::new(),
            show_locked_only: false,
            show_unlocked_only: false,
            enable_stats_editing: false,
            sort_column: 0,
            sort_ascending: true,
            name_column_offset: 108.0,
            tab: Tab::Achievements,
            icons: HashMap::new(),
            icon_pending: HashSet::new(),
            icon_in_flight: 0,
            icon_tx,
            icon_rx,
        };
        app.refresh_stats();
        app
    }

    // ---------------------------------------------------------------------
    // Steam interaction
    // ---------------------------------------------------------------------

    fn disable_input(&mut self) {
        self.input_enabled = false;
    }

    fn enable_input(&mut self) {
        self.input_enabled = true;
    }

    fn refresh_stats(&mut self) {
        let steam_id = self.client.steam_id();
        let call_handle = self.client.request_user_stats(steam_id);
        if call_handle == 0 {
            win::error(
                "Error",
                "Steam refused the request for the stats of this game.",
            );
            self.enable_input();
            return;
        }

        self.rows.clear();
        self.stat_rows.clear();
        self.pending.clear();

        self.status = "Retrieving stat information...".to_string();
        self.disable_input();
        self.retrieve_pending = Some(Instant::now());
    }

    fn poll_events(&mut self) {
        for event in self.client.pump_callbacks() {
            match event {
                CallbackEvent::UserStatsReceived {
                    game_id, result, ..
                } if game_id == self.game_id => self.on_user_stats_received(result),
                CallbackEvent::UserStatsStored { game_id, result } if game_id == self.game_id => {
                    self.on_user_stats_stored(result)
                }
                _ => {}
            }
        }
    }

    fn tick_timeouts(&mut self) {
        if let Some(started) = self.retrieve_pending {
            if started.elapsed() >= CONFIRMATION_TIMEOUT {
                win::warning(
                    "Warning",
                    "Steam did not answer the request for the stats of this game within 15 seconds.\nReload once Steam is responsive.",
                );
                if self.retrieve_pending.is_some() {
                    self.retrieve_pending = None;
                    self.status = "Steam did not answer the stats request.".to_string();
                    self.enable_input();
                }
            }
        }

        if let Some(started) = self.store_pending {
            if started.elapsed() >= CONFIRMATION_TIMEOUT {
                self.store_pending = None;
                self.store_summary = None;
                win::warning(
                    "Warning",
                    "Steam did not confirm the changes within 15 seconds.\nThey may still be applied; the list will be refreshed.",
                );
                self.refresh_stats();
            }
        }
    }

    fn on_user_stats_received(&mut self, result: i32) {
        self.retrieve_pending = None;

        if result != 1 {
            self.status = format!(
                "Error while retrieving stats: {}",
                errors::translate_error(result)
            );
            self.enable_input();
            return;
        }

        if !self.load_schema() {
            self.status = self.describe_schema_failure();
            self.enable_input();
            return;
        }

        self.get_achievements();
        self.get_statistics();
        self.status = self.build_retrieved_status();
        self.enable_input();
    }

    fn on_user_stats_stored(&mut self, result: i32) {
        if self.store_pending.take().is_none() {
            return;
        }

        let summary = self.store_summary.take().unwrap_or_default();
        if result == 1 {
            self.status = summary.clone();
            win::info("Information", &summary);
        } else {
            let message = format!(
                "Steam rejected the changes: {}",
                errors::translate_error(result)
            );
            self.status = message.clone();
            win::error(
                "Error",
                &format!(
                    "{message}\n\nThe list will be refreshed with the values accepted by Steam."
                ),
            );
        }

        self.refresh_stats();
    }

    // ---------------------------------------------------------------------
    // Schema and data retrieval
    // ---------------------------------------------------------------------

    fn load_schema(&mut self) -> bool {
        self.schema_failure_reason = None;

        let file_name = format!("UserGameStatsSchema_{}.bin", self.game_id);
        let Some(install) = win::steam_install_path() else {
            return false;
        };
        let path = Path::new(&install)
            .join("appcache")
            .join("stats")
            .join(&file_name);
        if !path.exists() {
            // Steam only fetches this file once the game has been run.
            self.schema_failure_reason = Some(format!(
                "{file_name} is not in Steam's appcache (appcache\\stats). Launch the game once from Steam, then reopen this window."
            ));
            return false;
        }

        let Some(kv) = KeyValue::load(&path) else {
            self.schema_failure_reason = Some(format!(
                "{file_name} could not be read (it may be incomplete or corrupt). Deleting it and running the game again makes Steam rebuild it."
            ));
            return false;
        };

        let current_language = self
            .client
            .current_game_language()
            .filter(|language| !language.is_empty())
            .unwrap_or_else(|| "english".to_string());
        self.default_language = current_language.clone();

        // Steam's per-game language wins unless the user picked one in the toolbar;
        // a schema without that language falls back to English.
        let display_language = self.display_language.clone().unwrap_or(current_language);

        match schema::parse_schema(&kv, self.game_id, &file_name, &display_language) {
            Err(error) => {
                self.schema_failure_reason = Some(error.to_string());
                false
            }
            Ok(ParsedSchema {
                achievements,
                stats,
                languages,
            }) => {
                self.achievement_defs = achievements;
                self.stat_defs = stats;
                self.languages = languages;
                if let Some(language) = &self.display_language {
                    if !self.languages.contains(language) {
                        // The override is no longer offered by this schema.
                        self.display_language = None;
                    }
                }
                true
            }
        }
    }

    fn describe_schema_failure(&self) -> String {
        match &self.schema_failure_reason {
            Some(reason) => format!("Failed to load schema: {reason}"),
            None => "Failed to load schema.".to_string(),
        }
    }

    fn build_retrieved_status(&self) -> String {
        let language = self
            .display_language
            .as_deref()
            .unwrap_or(self.default_language.as_str());
        build_retrieved_status(
            self.achievement_defs.len(),
            self.skipped_achievements,
            self.skipped_stats,
            self.stat_rows.len(),
            language,
        )
    }

    fn get_achievements(&mut self) {
        let text_search = if self.search.chars().count() >= MINIMUM_SEARCH_LENGTH {
            Some(self.search.to_lowercase())
        } else {
            None
        };

        self.skipped_achievements = 0;
        let mut rows: Vec<AchievementRow> = Vec::new();
        let want_locked = self.show_locked_only;
        let want_unlocked = self.show_unlocked_only;

        for def in &self.achievement_defs {
            if def.id.is_empty() {
                continue;
            }

            let Some((is_achieved, unlock_time)) =
                self.client.get_achievement_and_unlock_time(&def.id)
            else {
                self.skipped_achievements += 1;
                continue;
            };

            let wanted = (!want_locked && !want_unlocked)
                || if is_achieved {
                    want_unlocked
                } else {
                    want_locked
                };
            if !wanted {
                continue;
            }

            if let Some(search) = &text_search {
                if !def.name.to_lowercase().contains(search.as_str())
                    && !def.description.to_lowercase().contains(search.as_str())
                {
                    continue;
                }
            }

            // State ticked by the user but not stored yet wins over the cached state,
            // so filtering does not discard pending changes.
            let checked = self.pending.get(&def.id).copied().unwrap_or(is_achieved);
            let icon_locked = if def.icon_locked.is_empty() {
                def.icon_normal.clone()
            } else {
                def.icon_locked.clone()
            };
            let asset = if is_achieved {
                def.icon_normal.clone()
            } else {
                icon_locked
            };
            let (display_name, description) = if def.name.starts_with('#') {
                (def.id.clone(), String::new())
            } else {
                (def.name.clone(), def.description.clone())
            };

            rows.push(AchievementRow {
                id: def.id.clone(),
                display_name,
                description,
                achieved: is_achieved,
                checked,
                unlock_time: if is_achieved {
                    Some(if unlock_time > 0 { unlock_time } else { 0 })
                } else {
                    None
                },
                permission: def.permission,
                asset,
            });
        }

        sort_achievement_rows(&mut rows, self.sort_column, self.sort_ascending);
        self.rows = rows;
    }

    fn get_statistics(&mut self) {
        self.skipped_stats = 0;
        let mut stat_rows: Vec<StatRow> = Vec::new();

        for def in &self.stat_defs {
            match def {
                StatDef::Int(def) => {
                    if def.id.is_empty() {
                        continue;
                    }
                    let Some(value) = self.client.get_stat_int(&def.id) else {
                        self.skipped_stats += 1;
                        continue;
                    };
                    let stat = IntStat {
                        id: def.id.clone(),
                        display_name: def.display_name.clone(),
                        original: value,
                        value,
                        min: def.min,
                        max: def.max,
                        max_change: def.max_change,
                        increment_only: def.increment_only,
                        average_rate: false,
                        permission: def.permission,
                    };
                    let edit = stat.value_text();
                    stat_rows.push(StatRow {
                        stat: Stat::Int(stat),
                        edit,
                        error: None,
                    });
                }
                StatDef::Float(def) => {
                    if def.id.is_empty() {
                        continue;
                    }
                    let Some(value) = self.client.get_stat_float(&def.id) else {
                        self.skipped_stats += 1;
                        continue;
                    };
                    let stat = FloatStat {
                        id: def.id.clone(),
                        display_name: def.display_name.clone(),
                        original: value,
                        value,
                        min: def.min,
                        max: def.max,
                        max_change: def.max_change,
                        increment_only: def.increment_only,
                        average_rate: def.average_rate,
                        permission: def.permission,
                    };
                    let edit = stat.value_text();
                    stat_rows.push(StatRow {
                        stat: Stat::Float(stat),
                        edit,
                        error: None,
                    });
                }
            }
        }

        self.stat_rows = stat_rows;
    }

    // ---------------------------------------------------------------------
    // Language and filters
    // ---------------------------------------------------------------------

    fn set_language(&mut self, selected: Option<String>) {
        if selected == self.display_language {
            return;
        }
        self.display_language = selected;

        if !self.load_schema() {
            self.status = self.describe_schema_failure();
            return;
        }

        self.get_achievements();
        self.get_statistics();
        self.status = self.build_retrieved_status();
    }

    fn on_achievement_column_click(&mut self, column: usize) {
        if column == self.sort_column {
            self.sort_ascending = !self.sort_ascending;
        } else {
            self.sort_column = column;
            self.sort_ascending = true;
        }
        sort_achievement_rows(&mut self.rows, self.sort_column, self.sort_ascending);
    }

    fn set_checked(&mut self, index: usize, new_value: bool) {
        let row = &mut self.rows[index];
        row.checked = new_value;
        let id = row.id.clone();
        if new_value != row.achieved {
            self.pending.insert(id, new_value);
        } else {
            self.pending.remove(&id);
        }
    }

    fn bulk_achievements(&mut self, action: u8) {
        for index in 0..self.rows.len() {
            if (self.rows[index].permission & 3) != 0 {
                continue;
            }
            let new_value = match action {
                0 => false,
                1 => true,
                _ => !self.rows[index].checked,
            };
            if self.rows[index].checked != new_value {
                self.set_checked(index, new_value);
            }
        }
    }

    // ---------------------------------------------------------------------
    // Storing
    // ---------------------------------------------------------------------

    fn commit_stat_edits(&mut self) {
        for row in &mut self.stat_rows {
            commit_stat_row(row);
        }
    }

    fn store_achievements(&mut self) -> i32 {
        let pending = pending_changes(&self.pending);
        if pending.is_empty() {
            return 0;
        }

        let total = pending.len() as i32;
        for (index, (id, value)) in pending.iter().enumerate() {
            if !self.client.set_achievement(id, *value) {
                win::error(
                    "Error",
                    &format!(
                        "An error occurred while setting the state for {id}, aborting store.\n{} change(s) have not been applied.",
                        total - index as i32
                    ),
                );
                return -1;
            }
            // Only drop the entry once Steam accepted it.
            self.pending.remove(id);
        }
        total
    }

    fn store_statistics(&mut self) -> i32 {
        let modified: Vec<usize> = self
            .stat_rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.stat.is_modified())
            .map(|(index, _)| index)
            .collect();
        if modified.is_empty() {
            return 0;
        }

        for index in &modified {
            let row = &self.stat_rows[*index];
            let id = row.stat.id().to_string();
            let suffix = row.stat.describe_constraints_suffix();
            let ok = match &row.stat {
                Stat::Int(stat) => self.client.set_stat_int(&stat.id, stat.value),
                Stat::Float(stat) => self.client.set_stat_float(&stat.id, stat.value),
            };
            if !ok {
                let mut message = format!(
                    "An error occurred while setting the value for {id}{suffix}, aborting store.\nThe other pending changes are kept, you can fix the value and retry."
                );
                if let Stat::Float(stat) = &row.stat {
                    if stat.average_rate {
                        message.push_str(
                            "\n\nNote: this is an average rate statistic; Steam updates those from session data (UpdateAvgRateStat) and often rejects SetStat.",
                        );
                    }
                }
                win::error("Error", &message);
                return -1;
            }
        }
        modified.len() as i32
    }

    fn on_store(&mut self) {
        // Flush an in-progress edit so its change is visible to store_statistics().
        self.commit_stat_edits();

        let achievements = self.store_achievements();
        if achievements < 0 {
            return;
        }

        let stats = self.store_statistics();
        if stats < 0 {
            return;
        }

        if achievements == 0 && stats == 0 {
            self.status = "Nothing to store.".to_string();
            return;
        }

        if !self.client.store_stats() {
            win::error("Error", "An error occurred while storing, aborting.");
            self.refresh_stats();
            return;
        }

        self.pending.clear();
        self.store_summary = Some(format!(
            "Stored {achievements} achievements and {stats} statistics."
        ));
        self.disable_input();
        self.status = "Sending changes to Steam...".to_string();
        self.store_pending = Some(Instant::now());
    }

    fn on_reset_all(&mut self) {
        if !win::confirm(
            "Warning",
            "Are you absolutely sure you want to reset stats?",
            win::ConfirmIcon::Warning,
        ) {
            return;
        }

        let achievements_too = win::confirm(
            "Question",
            "Do you want to reset achievements too?",
            win::ConfirmIcon::Question,
        );

        if !win::confirm("Warning", "Really really sure?", win::ConfirmIcon::Error) {
            return;
        }

        if !self.client.reset_all_stats(achievements_too) {
            win::error("Error", "Failed.");
            return;
        }

        self.refresh_stats();
    }

    // ---------------------------------------------------------------------
    // Icons
    // ---------------------------------------------------------------------

    fn request_icon(&mut self, asset: String) {
        if asset.is_empty() || self.icon_pending.contains(&asset) || self.icons.contains_key(&asset)
        {
            return;
        }
        self.icon_pending.insert(asset.clone());
        self.icon_in_flight += 1;
        let url = format!(
            "https://cdn.steamstatic.com/steamcommunity/public/images/apps/{}/{asset}",
            self.game_id
        );
        let tx = self.icon_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let data = sam_core::http::get(&url, &[], None).ok();
            let _ = tx.send((asset, data));
            ctx.request_repaint();
        });
    }

    fn poll_icons(&mut self) {
        while let Ok((asset, data)) = self.icon_rx.try_recv() {
            self.icon_in_flight = self.icon_in_flight.saturating_sub(1);
            self.icon_pending.remove(&asset);
            let texture = data
                .as_deref()
                .and_then(|bytes| decode_texture(&self.ctx, &asset, bytes));
            self.icons.insert(asset, texture);
        }
    }

    // ---------------------------------------------------------------------
    // UI
    // ---------------------------------------------------------------------

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Language:");
            let automatic = format!("Automatic ({})", self.default_language);
            let selected_text = self
                .display_language
                .clone()
                .unwrap_or_else(|| automatic.clone());
            let mut choice: Option<Option<String>> = None;
            egui::ComboBox::from_id_salt("language_combo")
                .selected_text(selected_text)
                .width(150.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.display_language.is_none(), &automatic)
                        .clicked()
                    {
                        choice = Some(None);
                    }
                    for language in &self.languages {
                        let selected = self.display_language.as_deref() == Some(language.as_str());
                        if ui.selectable_label(selected, language).clicked() {
                            choice = Some(Some(language.clone()));
                        }
                    }
                });
            if let Some(choice) = choice {
                self.set_language(choice);
            }

            ui.separator();

            let reload = ui
                .add_enabled(self.input_enabled, egui::Button::new("Refresh"))
                .on_hover_text("Refresh achievements and statistics for active game.");
            if reload.clicked() {
                self.refresh_stats();
            }

            let store = ui
                .add_enabled(self.input_enabled, egui::Button::new("Commit Changes"))
                .on_hover_text("Store achievements and statistics for active game.");
            if store.clicked() {
                self.on_store();
            }

            ui.separator();

            let reset = ui
                .button("Reset")
                .on_hover_text("Reset achievements and/or statistics for active game.");
            if reset.clicked() {
                self.on_reset_all();
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(&self.status);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if self.icon_in_flight > 0 {
                    ui.label(format!("Downloading {} icons...", self.icon_in_flight));
                }
            });
        });
    }

    fn achievements_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button("Lock All")
                .on_hover_text("Lock all achievements.")
                .clicked()
            {
                self.bulk_achievements(0);
            }
            if ui
                .button("Invert All")
                .on_hover_text("Invert all achievements.")
                .clicked()
            {
                self.bulk_achievements(2);
            }
            if ui
                .button("Unlock All")
                .on_hover_text("Unlock all achievements.")
                .clicked()
            {
                self.bulk_achievements(1);
            }

            ui.separator();

            ui.label("Show only");
            let locked = ui.toggle_value(&mut self.show_locked_only, "locked");
            if locked.changed() && self.show_locked_only {
                self.show_unlocked_only = false;
            }
            let unlocked = ui.toggle_value(&mut self.show_unlocked_only, "unlocked");
            if unlocked.changed() && self.show_unlocked_only {
                self.show_locked_only = false;
            }
            if locked.changed() || unlocked.changed() {
                self.get_achievements();
            }

            ui.separator();

            ui.label("Filter");
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .desired_width(160.0)
                    .hint_text("At least 3 characters"),
            );
            let search = search.on_hover_text(
                "Type at least 3 characters that must appear in the name or description",
            );
            if search.changed() {
                self.get_achievements();
            }
        });

        ui.separator();

        // Column headers (click to sort), offset to line up with the row cells.
        ui.horizontal(|ui| {
            let mut clicked: Option<usize> = None;
            ui.add_space(self.name_column_offset);
            let headers: [(&str, f32); 3] = [
                ("Name", NAME_COLUMN_WIDTH),
                ("Description", DESCRIPTION_COLUMN_WIDTH),
                ("Unlock Time", UNLOCK_COLUMN_WIDTH),
            ];
            for (column, (title, width)) in headers.into_iter().enumerate() {
                let text = if column == self.sort_column {
                    format!("{title} {}", if self.sort_ascending { "▲" } else { "▼" })
                } else {
                    title.to_string()
                };
                let response = ui.add_sized(
                    [width, 22.0],
                    egui::Label::new(egui::RichText::new(text).strong()).sense(Sense::click()),
                );
                if response.clicked() {
                    clicked = Some(column);
                }
            }
            if let Some(column) = clicked {
                self.on_achievement_column_click(column);
            }
        });

        let total = self.rows.len();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, ICON_ROW_HEIGHT, total, |ui, range| {
                for index in range {
                    self.achievement_row(ui, index);
                }
            });
    }

    fn achievement_row(&mut self, ui: &mut egui::Ui, index: usize) {
        let display_name = self.rows[index].display_name.clone();
        let description = self.rows[index].description.clone();
        let permission = self.rows[index].permission;
        let asset = self.rows[index].asset.clone();
        let mut checked = self.rows[index].checked;
        let unlock_text = self.rows[index]
            .unlock_time
            .map(|seconds| time::format_unix_local(seconds as u64))
            .unwrap_or_else(|| "-".to_string());

        if !asset.is_empty()
            && !self.icons.contains_key(&asset)
            && !self.icon_pending.contains(&asset)
            && self.icon_in_flight < MAX_ICON_DOWNLOADS
        {
            self.request_icon(asset.clone());
        }

        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), ICON_ROW_HEIGHT),
            Sense::hover(),
        );
        let background = if (permission & 3) == 0 {
            Color32::BLACK
        } else {
            Color32::from_rgb(64, 0, 0)
        };
        ui.painter().rect_filled(rect, 0.0, background);

        let inner = rect.shrink2(Vec2::new(4.0, 3.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::left_to_right(Align::Center)),
        );

        let checkbox = child.checkbox(&mut checked, "");
        if checkbox.changed() {
            if (permission & 3) != 0 {
                win::error(
                    "Error",
                    "Sorry, but this is a protected achievement and cannot be managed with Steam Achievement Manager.",
                );
            } else {
                self.set_checked(index, checked);
            }
        }

        let (icon_rect, _) = child.allocate_exact_size(Vec2::splat(ICON_SIZE), Sense::hover());
        let texture = self.icons.get(&asset).and_then(|entry| entry.as_ref());
        match texture {
            Some(texture) => {
                child.painter().image(
                    texture.id(),
                    icon_rect,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => {
                child
                    .painter()
                    .rect_filled(icon_rect, 0.0, Color32::from_rgb(24, 24, 24));
            }
        }
        child.add_space(6.0);
        self.name_column_offset = (child.cursor().min.x - rect.min.x).max(0.0);

        draw_cell(
            &mut child,
            &display_name,
            NAME_COLUMN_WIDTH,
            Color32::from_gray(235),
        );
        draw_cell(
            &mut child,
            &description,
            DESCRIPTION_COLUMN_WIDTH,
            Color32::from_gray(200),
        );
        draw_cell(
            &mut child,
            &unlock_text,
            UNLOCK_COLUMN_WIDTH,
            Color32::from_gray(200),
        );
    }

    fn statistics_tab(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("stats_agreement")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let changed = ui
                    .checkbox(
                        &mut self.enable_stats_editing,
                        "I understand by modifying the values of stats, I may screw things up and can't blame anyone but myself.",
                    )
                    .changed();
                if changed && !self.enable_stats_editing {
                    self.commit_stat_edits();
                }
            });

        ui.horizontal(|ui| {
            for (title, width) in [("Name", 200.0), ("Value", 90.0), ("Extra", 240.0)] {
                ui.add_sized(
                    [width, 20.0],
                    egui::Label::new(egui::RichText::new(title).strong()),
                );
            }
        });
        ui.separator();

        let total = self.stat_rows.len();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, STAT_ROW_HEIGHT, total, |ui, range| {
                for index in range {
                    self.stat_row(ui, index);
                }
            });
    }

    fn stat_row(&mut self, ui: &mut egui::Ui, index: usize) {
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), STAT_ROW_HEIGHT),
            Sense::hover(),
        );
        let inner = rect.shrink2(Vec2::new(2.0, 1.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::left_to_right(Align::Center)),
        );

        let name = self.stat_rows[index].stat.display_name().to_string();
        draw_cell(&mut child, &name, 200.0, Color32::from_gray(230));

        if self.enable_stats_editing {
            let edit = &mut self.stat_rows[index].edit;
            let response = child.add_sized([90.0, 20.0], egui::TextEdit::singleline(edit));
            if response.changed() {
                self.stat_rows[index].error = None;
            }
            if response.lost_focus() {
                commit_stat_row(&mut self.stat_rows[index]);
            }
        } else {
            let value = self.stat_rows[index].stat.value_text();
            draw_cell(&mut child, &value, 90.0, Color32::from_gray(230));
        }

        let (extra, error) = {
            let row = &self.stat_rows[index];
            (row.stat.extra(), row.error.clone())
        };
        match error {
            Some(message) => {
                draw_cell(
                    &mut child,
                    &message,
                    360.0,
                    Color32::from_rgb(255, 120, 120),
                );
            }
            None => {
                draw_cell(&mut child, &extra, 240.0, Color32::from_gray(200));
            }
        }
    }
}

impl eframe::App for ManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_icons();
        self.poll_events();
        self.tick_timeouts();

        egui::Panel::top("game_toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::top("game_tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Achievements, "Achievements");
                ui.selectable_value(&mut self.tab, Tab::Statistics, "Statistics");
            });
        });
        egui::Panel::bottom("game_status").show(ui, |ui| self.status_bar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::from_rgb(16, 16, 16)))
            .show(ui, |ui| match self.tab {
                Tab::Achievements => self.achievements_tab(ui),
                Tab::Statistics => self.statistics_tab(ui),
            });

        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, name: &str, description: &str, unlock_time: Option<u32>) -> AchievementRow {
        AchievementRow {
            id: id.to_string(),
            display_name: name.to_string(),
            description: description.to_string(),
            achieved: unlock_time.is_some(),
            checked: unlock_time.is_some(),
            unlock_time,
            permission: 0,
            asset: String::new(),
        }
    }

    #[test]
    fn sorts_by_name_case_insensitively_both_ways() {
        let mut rows = vec![
            row("B", "beta", "", None),
            row("A", "Alpha", "", None),
            row("C", "gamma", "", None),
        ];
        sort_achievement_rows(&mut rows, 0, true);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["A", "B", "C"]);
        sort_achievement_rows(&mut rows, 0, false);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["C", "B", "A"]);
    }

    #[test]
    fn sorts_by_description_and_breaks_ties_on_name() {
        let mut rows = vec![
            row("1", "Same", "zebra", None),
            row("2", "Same", "apple", None),
        ];
        sort_achievement_rows(&mut rows, 1, true);
        assert_eq!(rows[0].id, "2");
        sort_achievement_rows(&mut rows, 1, false);
        assert_eq!(rows[0].id, "1");
    }

    #[test]
    fn sorts_by_unlock_time_with_never_unlocked_first() {
        let mut rows = vec![
            row("3", "c", "", Some(300)),
            row("0", "a", "", None),
            row("1", "b", "", Some(100)),
        ];
        sort_achievement_rows(&mut rows, 2, true);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["0", "1", "3"]);
        sort_achievement_rows(&mut rows, 2, false);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["3", "1", "0"]);
    }

    fn stat_row(edit: &str) -> StatRow {
        StatRow {
            stat: Stat::Int(IntStat {
                id: "games_played".to_string(),
                display_name: "StatTest".to_string(),
                original: 42,
                value: 42,
                min: 0,
                max: 10_000,
                max_change: None,
                increment_only: false,
                average_rate: false,
                permission: 0,
            }),
            edit: edit.to_string(),
            error: None,
        }
    }

    #[test]
    fn invalid_stat_text_keeps_its_error_across_two_commit_passes() {
        let mut row = stat_row("42x");
        commit_stat_row(&mut row);
        assert_eq!(row.edit, "42");
        assert_eq!(row.error.as_deref(), Some("Invalid value"));
        // egui reports lost_focus on two frames in a row: the second pass must
        // leave the error visible.
        commit_stat_row(&mut row);
        assert_eq!(row.error.as_deref(), Some("Invalid value"));
    }

    #[test]
    fn valid_stat_text_updates_the_value_and_clears_the_error() {
        let mut row = stat_row("7");
        row.error = Some("Invalid value".to_string());
        commit_stat_row(&mut row);
        assert_eq!(row.stat.value_text(), "7");
        assert!(row.stat.is_modified());
        assert_eq!(row.error, None);
    }

    #[test]
    fn pending_changes_skip_empty_ids() {
        let mut pending = HashMap::new();
        pending.insert(String::new(), true);
        pending.insert("ACH_ONE".to_string(), false);
        assert_eq!(
            pending_changes(&pending),
            vec![("ACH_ONE".to_string(), false)]
        );
    }

    #[test]
    fn retrieved_status_reports_counts_and_unavailable_entries() {
        assert_eq!(
            build_retrieved_status(10, 0, 0, 4, "english"),
            "Retrieved 10 achievements and 4 statistics, language: english."
        );
        assert_eq!(
            build_retrieved_status(10, 2, 1, 4, "french"),
            "Retrieved 8 achievements and 4 statistics (2 achievements and 1 statistics unavailable), language: french."
        );
        assert_eq!(
            build_retrieved_status(0, 3, 0, 0, "english"),
            "Retrieved 0 achievements and 0 statistics (3 achievements and 0 statistics unavailable), language: english."
        );
    }
}
