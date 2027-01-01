use flate2::read::GzDecoder;
use reqwest::blocking::{Client, Response};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Manager, State};

const USER_AGENT: &str = "MTGBulkUtiliser/0.1.0";
const BULK_DATA_URL: &str = "https://api.scryfall.com/bulk-data";
const COLLECTION_URL: &str = "https://api.scryfall.com/cards/collection";
const CARD_SEARCH_URL: &str = "https://api.scryfall.com/cards/search";
const DATABASE_FILE_NAME: &str = "commander-collection.db";
const DECKS_DIRECTORY_NAME: &str = "decks";
const MAX_DECK_FILE_BYTES: u64 = 2_000_000;
const MIGRATION_001: &str = include_str!("../migrations/001_initial.sql");
const MIGRATION_002: &str = include_str!("../migrations/002_tag_hierarchy.sql");
const MIGRATION_003: &str = include_str!("../migrations/003_decks.sql");

struct AppState {
    db: Arc<Mutex<Connection>>,
    settings: Arc<Mutex<StoredAppSettings>>,
    settings_path: PathBuf,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StoredAppSettings {
    data_folder: String,
    #[serde(default)]
    last_active_deck_id: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSettingsView {
    data_folder: String,
    database_path: String,
    decks_folder: String,
    last_active_deck_id: Option<i64>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    oracle_card_count: i64,
    oracle_tag_count: i64,
    collection_entry_count: i64,
    collection_copy_count: i64,
    last_card_data_update: Option<String>,
    last_tag_data_update: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CollectionItem {
    scryfall_id: String,
    oracle_id: String,
    name: String,
    set_code: String,
    collector_number: String,
    quantity: i64,
    foil: bool,
    condition: String,
    language: String,
    proxy: bool,
    altered: bool,
    signed: bool,
    misprint: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SyncSummary {
    oracle_cards: usize,
    oracle_tags: usize,
    card_taggings: usize,
    updated_at: String,
    already_current: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResolveInput {
    row_id: String,
    scryfall_id: Option<String>,
    name: String,
    set_code: Option<String>,
    collector_number: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResolvedCard {
    row_id: String,
    scryfall_id: String,
    oracle_id: String,
    name: String,
    set_code: String,
    collector_number: String,
    color_identity: Vec<String>,
    mana_value: Option<f64>,
    type_line: Option<String>,
    commander_legality: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CollectionSearchResult {
    scryfall_id: String,
    oracle_id: String,
    name: String,
    set_code: String,
    collector_number: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeckReviewEntry {
    entry_order: i64,
    scryfall_id: String,
    oracle_id: String,
    name: String,
    section: String,
    quantity: i64,
    set_code: String,
    collector_number: String,
    color_identity: Vec<String>,
    mana_value: Option<f64>,
    type_line: Option<String>,
    commander_legality: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeckReview {
    deck_id: i64,
    name: String,
    entries: Vec<DeckReviewEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeckSaveEntry {
    scryfall_id: String,
    section: String,
    quantity: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveDeckInput {
    name: String,
    entries: Vec<DeckSaveEntry>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResolveSummary {
    matches: Vec<ResolvedCard>,
    not_found_row_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionImportRow {
    scryfall_id: String,
    oracle_id: String,
    name: String,
    set_code: Option<String>,
    collector_number: Option<String>,
    quantity: i64,
    foil: bool,
    condition: Option<String>,
    language: Option<String>,
    proxy: bool,
    altered: bool,
    signed: bool,
    misprint: bool,
    purchase_price: Option<String>,
    purchase_price_currency: Option<String>,
    added: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportSummary {
    imported_entries: usize,
    imported_copies: i64,
    mode: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FunctionalTag {
    tag_id: String,
    label: String,
    slug: String,
    card_count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeckTagCoverage {
    tag_id: String,
    label: String,
    tagged_copies: i64,
    tagged_entries: i64,
    total_deck_copies: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RecommendationTag {
    tag_id: String,
    label: String,
    weight: String,
    is_priority: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SwapRecommendation {
    cut_entry_order: i64,
    cut_scryfall_id: String,
    cut_name: String,
    cut_mana_value: Option<f64>,
    add_oracle_id: String,
    add_scryfall_id: String,
    add_name: String,
    add_mana_value: Option<f64>,
    available_copies: i64,
    basic_land: bool,
    shared_tags: Vec<RecommendationTag>,
    priority_tags: Vec<RecommendationTag>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RecommendationData {
    deck_id: i64,
    total_deck_copies: i64,
    functional_tags: Vec<FunctionalTag>,
    tag_coverage: Vec<DeckTagCoverage>,
    recommendations: Vec<SwapRecommendation>,
}

#[derive(Debug, Clone)]
struct CandidateCard {
    oracle_id: String,
    scryfall_id: String,
    name: String,
    mana_value: Option<f64>,
    available_copies: i64,
    best_printing_copies: i64,
    basic_land: bool,
}

#[derive(Debug, Clone)]
struct CardTag {
    label: String,
    weight: String,
}

struct RankedRecommendation {
    recommendation: SwapRecommendation,
    priority_count: usize,
    shared_count: usize,
    mana_value_difference: f64,
}

#[derive(Debug, Deserialize)]
struct BulkCatalog {
    data: Vec<BulkFile>,
}

#[derive(Debug, Deserialize)]
struct BulkFile {
    #[serde(rename = "type")]
    file_type: String,
    updated_at: String,
    jsonl_download_uri: String,
}

#[derive(Debug, Deserialize)]
struct OracleCard {
    id: String,
    oracle_id: Option<String>,
    name: String,
    #[serde(default)]
    color_identity: Vec<String>,
    cmc: Option<f64>,
    type_line: Option<String>,
    oracle_text: Option<String>,
    legalities: Value,
}

#[derive(Debug, Deserialize)]
struct OracleTag {
    id: String,
    #[serde(rename = "type")]
    tag_type: String,
    label: String,
    slug: String,
    description: Option<String>,
    parent_ids: Option<Vec<String>>,
    child_ids: Option<Vec<String>>,
    aliases: Option<Vec<String>>,
    #[serde(default)]
    taggings: Vec<Tagging>,
}

#[derive(Debug, Deserialize)]
struct Tagging {
    oracle_id: Option<String>,
    weight: String,
}

#[derive(Debug, Deserialize)]
struct CollectionApiResponse {
    #[serde(default)]
    data: Vec<ApiCard>,
    #[serde(default)]
    not_found: Vec<Value>,
}

#[derive(Debug, Deserialize)]
struct CardSearchResponse {
    #[serde(default)]
    data: Vec<ApiCard>,
}

#[derive(Debug, Deserialize)]
struct ApiCard {
    id: String,
    oracle_id: Option<String>,
    name: String,
    set: String,
    collector_number: String,
    #[serde(default)]
    color_identity: Vec<String>,
    cmc: Option<f64>,
    type_line: Option<String>,
    legalities: Value,
}

fn db_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn load_app_settings(
    settings_path: &Path,
    default_data_folder: &Path,
) -> Result<StoredAppSettings, String> {
    let settings = if settings_path.exists() {
        let contents = fs::read(settings_path).map_err(db_error)?;
        serde_json::from_slice::<StoredAppSettings>(&contents)
            .map_err(|error| format!("Could not read app settings: {error}"))?
    } else {
        StoredAppSettings {
            data_folder: default_data_folder.to_string_lossy().into_owned(),
            last_active_deck_id: None,
        }
    };
    if settings.data_folder.trim().is_empty() || !Path::new(&settings.data_folder).is_absolute() {
        return Err("The configured app data folder must be an absolute path.".to_string());
    }
    if settings
        .last_active_deck_id
        .is_some_and(|deck_id| deck_id <= 0)
    {
        return Err("The configured active deck ID is invalid.".to_string());
    }
    Ok(settings)
}

fn save_app_settings(settings_path: &Path, settings: &StoredAppSettings) -> Result<(), String> {
    if let Some(parent) = settings_path.parent() {
        fs::create_dir_all(parent).map_err(db_error)?;
    }
    let contents = serde_json::to_vec_pretty(settings).map_err(db_error)?;
    fs::write(settings_path, contents).map_err(db_error)
}

fn app_settings_view(settings: &StoredAppSettings) -> AppSettingsView {
    let data_folder = PathBuf::from(&settings.data_folder);
    AppSettingsView {
        database_path: data_folder
            .join(DATABASE_FILE_NAME)
            .to_string_lossy()
            .into_owned(),
        decks_folder: data_folder
            .join(DECKS_DIRECTORY_NAME)
            .to_string_lossy()
            .into_owned(),
        data_folder: settings.data_folder.clone(),
        last_active_deck_id: settings.last_active_deck_id,
    }
}

fn remove_database_files(path: &Path) -> Result<(), String> {
    let mut files = vec![path.to_path_buf()];
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        files.push(PathBuf::from(sidecar));
    }
    for file in files {
        match fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!("Could not remove partial database file: {error}"));
            }
        }
    }
    Ok(())
}

fn cleanup_database_error(error: String, path: &Path) -> String {
    match remove_database_files(path) {
        Ok(()) => error,
        Err(cleanup_error) => format!("{error}. {cleanup_error}"),
    }
}

fn initialize_database(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(db_error)?;
    }

    let mut connection = Connection::open(path).map_err(db_error)?;
    connection
        .execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
        .map_err(db_error)?;

    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(db_error)?;
    let mut version = version;
    if version < 1 {
        let transaction = connection.transaction().map_err(db_error)?;
        transaction.execute_batch(MIGRATION_001).map_err(db_error)?;
        transaction
            .pragma_update(None, "user_version", 1)
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)?;
        version = 1;
    }
    if version < 2 {
        let transaction = connection.transaction().map_err(db_error)?;
        transaction.execute_batch(MIGRATION_002).map_err(db_error)?;
        transaction
            .pragma_update(None, "user_version", 2)
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)?;
        version = 2;
    }
    if version < 3 {
        let transaction = connection.transaction().map_err(db_error)?;
        transaction.execute_batch(MIGRATION_003).map_err(db_error)?;
        transaction
            .pragma_update(None, "user_version", 3)
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)?;
    }

    Ok(connection)
}

fn lock_db(db: &Arc<Mutex<Connection>>) -> Result<std::sync::MutexGuard<'_, Connection>, String> {
    db.lock()
        .map_err(|_| "The local database lock was poisoned.".to_string())
}

fn metadata_value(connection: &Connection, key: &str) -> Result<Option<String>, String> {
    connection
        .query_row(
            "SELECT value FROM app_metadata WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_error)
}

fn app_status(connection: &Connection) -> Result<AppStatus, String> {
    let oracle_card_count = connection
        .query_row("SELECT COUNT(*) FROM oracle_cards", [], |row| row.get(0))
        .map_err(db_error)?;
    let oracle_tag_count = connection
        .query_row("SELECT COUNT(*) FROM oracle_tags", [], |row| row.get(0))
        .map_err(db_error)?;
    let collection_entry_count = connection
        .query_row("SELECT COUNT(*) FROM collection_entries", [], |row| {
            row.get(0)
        })
        .map_err(db_error)?;
    let collection_copy_count = connection
        .query_row(
            "SELECT COALESCE(SUM(quantity), 0) FROM collection_entries",
            [],
            |row| row.get(0),
        )
        .map_err(db_error)?;

    Ok(AppStatus {
        oracle_card_count,
        oracle_tag_count,
        collection_entry_count,
        collection_copy_count,
        last_card_data_update: metadata_value(connection, "oracle_cards_updated_at")?,
        last_tag_data_update: metadata_value(connection, "oracle_tags_updated_at")?,
    })
}

fn database_deck_count(connection: &Connection) -> Result<i64, String> {
    connection
        .query_row("SELECT COUNT(*) FROM decks", [], |row| row.get(0))
        .map_err(db_error)
}

fn verify_database_copy(source: &Connection, copy: &Connection) -> Result<(), String> {
    let integrity: String = copy
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(db_error)?;
    if integrity != "ok" {
        return Err(format!(
            "The copied database failed its integrity check: {integrity}"
        ));
    }
    if app_status(source)? != app_status(copy)?
        || database_deck_count(source)? != database_deck_count(copy)?
    {
        return Err("The copied database did not match the current database.".to_string());
    }
    Ok(())
}

#[tauri::command]
fn get_app_status(state: State<'_, AppState>) -> Result<AppStatus, String> {
    let connection = lock_db(&state.db)?;
    app_status(&connection)
}

#[tauri::command]
fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettingsView, String> {
    let settings = state
        .settings
        .lock()
        .map_err(|_| "The app settings lock was poisoned.".to_string())?;
    Ok(app_settings_view(&settings))
}

fn change_data_folder_data(
    db: &Arc<Mutex<Connection>>,
    settings: &Arc<Mutex<StoredAppSettings>>,
    settings_path: &Path,
    selected_folder: &str,
) -> Result<AppSettingsView, String> {
    let selected_folder = PathBuf::from(selected_folder.trim());
    if !selected_folder.is_absolute() || !selected_folder.is_dir() {
        return Err("Choose an existing absolute folder for app data.".to_string());
    }

    let mut current_connection = lock_db(db)?;
    let mut current_settings = settings
        .lock()
        .map_err(|_| "The app settings lock was poisoned.".to_string())?;
    let current_folder = fs::canonicalize(&current_settings.data_folder).map_err(db_error)?;
    let selected_folder = fs::canonicalize(selected_folder).map_err(db_error)?;
    if current_folder == selected_folder {
        return Ok(app_settings_view(&current_settings));
    }

    let destination_path = selected_folder.join(DATABASE_FILE_NAME);
    if destination_path.exists() {
        return Err(
            "The selected folder already contains a database. Choose another folder to copy the current data there."
                .to_string(),
        );
    }
    let temporary_path =
        selected_folder.join(format!(".commander-collection-{}.tmp", std::process::id()));
    if temporary_path.exists() {
        return Err(
            "A temporary database copy already exists in the selected folder. Remove it and try again."
                .to_string(),
        );
    }

    let mut temporary_connection = match Connection::open(&temporary_path) {
        Ok(connection) => connection,
        Err(error) => {
            return Err(cleanup_database_error(
                format!("Could not create a database copy: {error}"),
                &temporary_path,
            ));
        }
    };
    if let Err(error) = backup_database_contents(&current_connection, &mut temporary_connection) {
        drop(temporary_connection);
        return Err(cleanup_database_error(
            format!("Could not copy the current database: {error}"),
            &temporary_path,
        ));
    }
    if let Err(error) = verify_database_copy(&current_connection, &temporary_connection) {
        drop(temporary_connection);
        return Err(cleanup_database_error(error, &temporary_path));
    }
    drop(temporary_connection);

    if let Err(error) = fs::rename(&temporary_path, &destination_path) {
        return Err(cleanup_database_error(
            format!("Could not place the database copy: {error}"),
            &temporary_path,
        ));
    }

    let decks_folder = selected_folder.join(DECKS_DIRECTORY_NAME);
    if let Err(error) = fs::create_dir_all(&decks_folder) {
        return Err(cleanup_database_error(
            format!("Could not create the decks folder: {error}"),
            &destination_path,
        ));
    }
    let new_connection = match initialize_database(&destination_path) {
        Ok(connection) => connection,
        Err(error) => {
            return Err(cleanup_database_error(
                format!("Could not open the copied database: {error}"),
                &destination_path,
            ));
        }
    };
    if let Err(error) = verify_database_copy(&current_connection, &new_connection) {
        drop(new_connection);
        return Err(cleanup_database_error(error, &destination_path));
    }

    let next_settings = StoredAppSettings {
        data_folder: selected_folder.to_string_lossy().into_owned(),
        last_active_deck_id: current_settings.last_active_deck_id,
    };
    if let Err(error) = save_app_settings(settings_path, &next_settings) {
        drop(new_connection);
        return Err(cleanup_database_error(
            format!("Could not save the new data folder setting: {error}"),
            &destination_path,
        ));
    }

    *current_connection = new_connection;
    *current_settings = next_settings.clone();
    Ok(app_settings_view(&next_settings))
}

#[tauri::command]
async fn change_data_folder(
    state: State<'_, AppState>,
    data_folder: String,
) -> Result<AppSettingsView, String> {
    let db = Arc::clone(&state.db);
    let settings = Arc::clone(&state.settings);
    let settings_path = state.settings_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        change_data_folder_data(&db, &settings, &settings_path, &data_folder)
    })
    .await
    .map_err(|error| format!("Changing the app data folder failed: {error}"))?
}

#[tauri::command]
fn set_active_deck(state: State<'_, AppState>, deck_id: Option<i64>) -> Result<(), String> {
    let connection = lock_db(&state.db)?;
    if let Some(deck_id) = deck_id {
        let exists = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM decks WHERE deck_id = ?1)",
                [deck_id],
                |row| row.get::<_, bool>(0),
            )
            .map_err(db_error)?;
        if !exists {
            return Err(format!("Saved deck {deck_id} does not exist."));
        }
    }
    let mut settings = state
        .settings
        .lock()
        .map_err(|_| "The app settings lock was poisoned.".to_string())?;
    let mut next = settings.clone();
    next.last_active_deck_id = deck_id;
    save_app_settings(&state.settings_path, &next)?;
    *settings = next;
    Ok(())
}

#[tauri::command]
fn get_collection(state: State<'_, AppState>) -> Result<Vec<CollectionItem>, String> {
    let connection = lock_db(&state.db)?;
    let mut statement = connection
        .prepare(
            "SELECT scryfall_id, oracle_id, name, set_code, collector_number,
                    quantity, foil, condition, language, proxy, altered, signed, misprint
             FROM collection_entries
             ORDER BY name COLLATE NOCASE, set_code, collector_number",
        )
        .map_err(db_error)?;
    let items = statement
        .query_map([], |row| {
            Ok(CollectionItem {
                scryfall_id: row.get(0)?,
                oracle_id: row.get(1)?,
                name: row.get(2)?,
                set_code: row.get(3)?,
                collector_number: row.get(4)?,
                quantity: row.get(5)?,
                foil: row.get::<_, i64>(6)? != 0,
                condition: row.get(7)?,
                language: row.get(8)?,
                proxy: row.get::<_, i64>(9)? != 0,
                altered: row.get::<_, i64>(10)? != 0,
                signed: row.get::<_, i64>(11)? != 0,
                misprint: row.get::<_, i64>(12)? != 0,
            })
        })
        .map_err(db_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)?;
    Ok(items)
}

fn backup_database_contents(
    source: &Connection,
    destination: &mut Connection,
) -> Result<(), String> {
    let backup = rusqlite::backup::Backup::new(source, destination).map_err(db_error)?;
    backup
        .run_to_completion(100, Duration::from_millis(25), None)
        .map_err(db_error)
}

fn write_database_backup(db: &Arc<Mutex<Connection>>, destination: &Path) -> Result<(), String> {
    if destination.as_os_str().is_empty() {
        return Err("Choose a destination for the database backup.".to_string());
    }

    let connection = lock_db(db)?;
    let source_path: String = connection
        .query_row("PRAGMA database_list", [], |row| row.get(2))
        .map_err(db_error)?;
    if !source_path.is_empty() && destination.exists() {
        let source_path = fs::canonicalize(source_path).map_err(db_error)?;
        let destination_path = fs::canonicalize(destination).map_err(db_error)?;
        if source_path == destination_path {
            return Err("The backup destination cannot be the active database.".to_string());
        }
    }

    let mut backup_connection = Connection::open(destination)
        .map_err(|error| format!("Could not open backup destination: {error}"))?;
    backup_database_contents(&connection, &mut backup_connection)
        .map_err(|error| format!("Could not create database backup: {error}"))
}

fn database_file_path(connection: &Connection) -> Result<PathBuf, String> {
    let path: String = connection
        .query_row("PRAGMA database_list", [], |row| row.get(2))
        .map_err(db_error)?;
    if path.is_empty() {
        return Err("The active database does not have a file path.".to_string());
    }
    Ok(PathBuf::from(path))
}

fn verify_restorable_database(connection: &Connection) -> Result<(), String> {
    let integrity: String = connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(db_error)?;
    if integrity != "ok" {
        return Err(format!(
            "The selected backup failed its integrity check: {integrity}"
        ));
    }
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(db_error)?;
    if version != 3 {
        return Err(format!(
            "This backup uses database schema version {version}; this app supports version 3."
        ));
    }
    app_status(connection)?;
    database_deck_count(connection)?;
    Ok(())
}

fn unique_restore_backup_path(directory: &Path) -> Result<PathBuf, String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(db_error)?
        .as_nanos();
    for suffix in 0..100 {
        let candidate = directory.join(format!(
            "commander-collection-pre-restore-{}-{timestamp}-{suffix}.sqlite3",
            std::process::id()
        ));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err("Could not choose a unique path for the pre-restore safety backup.".to_string())
}

fn write_database_backup_file(source: &Connection, destination: &Path) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| format!("Could not create the safety backup file: {error}"))?;

    let result = (|| {
        let mut backup_connection = Connection::open(destination).map_err(db_error)?;
        backup_database_contents(source, &mut backup_connection)?;
        verify_restorable_database(&backup_connection)
    })();
    if let Err(error) = result {
        return Err(cleanup_database_error(
            format!("Could not create the pre-restore safety backup: {error}"),
            destination,
        ));
    }
    Ok(())
}

fn restore_database_backup_data(
    db: &Arc<Mutex<Connection>>,
    backup_path: &Path,
) -> Result<PathBuf, String> {
    if !backup_path.is_absolute() || !backup_path.is_file() {
        return Err("Choose an existing database backup file.".to_string());
    }
    let backup_path = fs::canonicalize(backup_path).map_err(db_error)?;
    let mut current_connection = lock_db(db)?;
    let current_path =
        fs::canonicalize(database_file_path(&current_connection)?).map_err(db_error)?;
    if current_path == backup_path {
        return Err("The active database cannot be restored as its own backup.".to_string());
    }

    let backup_connection =
        Connection::open_with_flags(&backup_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| format!("Could not open the selected backup: {error}"))?;
    verify_restorable_database(&backup_connection)?;

    let safety_backup_path = unique_restore_backup_path(
        current_path
            .parent()
            .ok_or_else(|| "The active database folder could not be determined.".to_string())?,
    )?;
    write_database_backup_file(&current_connection, &safety_backup_path)?;
    let safety_connection =
        Connection::open_with_flags(&safety_backup_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| {
                format!(
                    "The safety backup was written to {}, but could not be reopened: {error}",
                    safety_backup_path.display()
                )
            })?;

    let restore_result = backup_database_contents(&backup_connection, &mut current_connection)
        .and_then(|()| verify_restorable_database(&current_connection))
        .and_then(|()| verify_database_copy(&backup_connection, &current_connection));
    if let Err(restore_error) = restore_result {
        let recovery_result = backup_database_contents(&safety_connection, &mut current_connection)
            .and_then(|()| verify_restorable_database(&current_connection))
            .and_then(|()| verify_database_copy(&safety_connection, &current_connection));
        return match recovery_result {
            Ok(()) => Err(format!(
                "Restore failed and the original database was recovered from {}: {restore_error}",
                safety_backup_path.display()
            )),
            Err(recovery_error) => Err(format!(
                "Restore failed: {restore_error}. Recovery from {} also failed: {recovery_error}",
                safety_backup_path.display()
            )),
        };
    }

    Ok(safety_backup_path)
}

#[tauri::command]
async fn export_database_backup(
    state: State<'_, AppState>,
    destination_path: String,
) -> Result<(), String> {
    let db = Arc::clone(&state.db);
    let destination = PathBuf::from(destination_path);
    tauri::async_runtime::spawn_blocking(move || write_database_backup(&db, &destination))
        .await
        .map_err(|error| format!("Database backup task failed: {error}"))?
}

#[tauri::command]
async fn restore_database_backup(
    state: State<'_, AppState>,
    backup_path: String,
) -> Result<String, String> {
    let db = Arc::clone(&state.db);
    let backup_path = PathBuf::from(backup_path);
    tauri::async_runtime::spawn_blocking(move || {
        restore_database_backup_data(&db, &backup_path)
            .map(|safety_path| safety_path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|error| format!("Database restore task failed: {error}"))?
}

fn make_client() -> Result<Client, String> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(db_error)
}

fn request_error(response: Response, endpoint: &str) -> String {
    let status = response.status();
    if status.as_u16() == 429 {
        format!("Scryfall rate-limited {endpoint}. Wait at least 30 seconds, then retry.")
    } else {
        format!("Scryfall returned HTTP {status} for {endpoint}.")
    }
}

fn find_bulk_file<'a>(catalog: &'a BulkCatalog, file_type: &str) -> Result<&'a BulkFile, String> {
    catalog
        .data
        .iter()
        .find(|file| file.file_type == file_type)
        .ok_or_else(|| format!("Scryfall bulk catalog did not include {file_type}."))
}

fn download_jsonl(client: &Client, url: &str) -> Result<Response, String> {
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "*/*")
        .send()
        .map_err(|error| format!("Could not download Scryfall bulk data: {error}"))?;
    if !response.status().is_success() {
        return Err(request_error(response, "bulk data download"));
    }
    Ok(response)
}

fn load_oracle_cards(
    transaction: &rusqlite::Transaction<'_>,
    response: Response,
) -> Result<usize, String> {
    let mut statement = transaction
        .prepare_cached(
            "INSERT INTO oracle_cards
                (oracle_id, scryfall_id, name, color_identity, mana_value, type_line, oracle_text, legalities)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .map_err(db_error)?;
    let decoder = GzDecoder::new(response);
    let reader = BufReader::new(decoder);
    let mut count = 0;

    for (index, line) in reader.lines().enumerate() {
        let line = line
            .map_err(|error| format!("Could not read Oracle Cards line {}: {error}", index + 1))?;
        if line.trim().is_empty() {
            continue;
        }
        let card: OracleCard = serde_json::from_str(&line).map_err(|error| {
            format!("Invalid Oracle Cards record on line {}: {error}", index + 1)
        })?;
        let oracle_id = card.oracle_id.ok_or_else(|| {
            format!(
                "Oracle Cards record on line {} has no oracle_id.",
                index + 1
            )
        })?;
        statement
            .execute(params![
                oracle_id,
                card.id,
                card.name,
                serde_json::to_string(&card.color_identity).map_err(db_error)?,
                card.cmc,
                card.type_line,
                card.oracle_text,
                serde_json::to_string(&card.legalities).map_err(db_error)?,
            ])
            .map_err(db_error)?;
        count += 1;
    }
    Ok(count)
}

fn load_oracle_tags(
    transaction: &rusqlite::Transaction<'_>,
    response: Response,
) -> Result<(usize, usize), String> {
    let mut tag_statement = transaction
        .prepare_cached(
            "INSERT INTO oracle_tags
                (tag_id, tag_type, label, slug, description, parent_ids, child_ids, aliases)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .map_err(db_error)?;
    let mut tagging_statement = transaction
        .prepare_cached(
            "INSERT INTO card_tags (oracle_id, tag_id, weight)
             VALUES (?1, ?2, ?3)",
        )
        .map_err(db_error)?;
    let decoder = GzDecoder::new(response);
    let reader = BufReader::new(decoder);
    let mut tag_count = 0;
    let mut tagging_count = 0;

    for (index, line) in reader.lines().enumerate() {
        let line = line
            .map_err(|error| format!("Could not read Oracle Tags line {}: {error}", index + 1))?;
        if line.trim().is_empty() {
            continue;
        }
        let tag: OracleTag = serde_json::from_str(&line).map_err(|error| {
            format!("Invalid Oracle Tags record on line {}: {error}", index + 1)
        })?;
        if tag.tag_type != "oracle" {
            continue;
        }
        tag_statement
            .execute(params![
                tag.id,
                tag.tag_type,
                tag.label,
                tag.slug,
                tag.description,
                serde_json::to_string(tag.parent_ids.as_deref().unwrap_or(&[]))
                    .map_err(db_error)?,
                serde_json::to_string(tag.child_ids.as_deref().unwrap_or(&[])).map_err(db_error)?,
                serde_json::to_string(tag.aliases.as_deref().unwrap_or(&[])).map_err(db_error)?,
            ])
            .map_err(db_error)?;
        tag_count += 1;
        for tagging in tag.taggings {
            if let Some(oracle_id) = tagging.oracle_id {
                tagging_statement
                    .execute(params![oracle_id, tag.id, tagging.weight])
                    .map_err(|error| {
                        format!(
                            "Could not link Oracle Tag '{}' to a card: {error}",
                            tag.label
                        )
                    })?;
                tagging_count += 1;
            }
        }
    }
    Ok((tag_count, tagging_count))
}

fn sync_scryfall_data(db: &Arc<Mutex<Connection>>) -> Result<SyncSummary, String> {
    let client = make_client()?;
    let catalog_response = client
        .get(BULK_DATA_URL)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .map_err(|error| format!("Could not reach Scryfall's bulk catalog: {error}"))?;
    if !catalog_response.status().is_success() {
        return Err(request_error(catalog_response, "bulk catalog"));
    }
    let catalog: BulkCatalog = catalog_response
        .json()
        .map_err(|error| format!("Scryfall returned an invalid bulk catalog: {error}"))?;
    let cards_file = find_bulk_file(&catalog, "oracle_cards")?;
    let tags_file = find_bulk_file(&catalog, "oracle_tags")?;
    let updated_at = format!(
        "cards: {}; tags: {}",
        cards_file.updated_at, tags_file.updated_at
    );

    {
        let connection = lock_db(db)?;
        let existing_cards = metadata_value(&connection, "oracle_cards_updated_at")?;
        let existing_tags = metadata_value(&connection, "oracle_tags_updated_at")?;
        let status = app_status(&connection)?;
        if existing_cards.as_deref() == Some(&cards_file.updated_at)
            && existing_tags.as_deref() == Some(&tags_file.updated_at)
            && status.oracle_card_count > 0
            && status.oracle_tag_count > 0
        {
            return Ok(SyncSummary {
                oracle_cards: status.oracle_card_count as usize,
                oracle_tags: status.oracle_tag_count as usize,
                card_taggings: count_taggings(&connection)?,
                updated_at,
                already_current: true,
            });
        }
    }

    let cards_response = download_jsonl(&client, &cards_file.jsonl_download_uri)?;
    let tags_response = download_jsonl(&client, &tags_file.jsonl_download_uri)?;

    let mut connection = lock_db(db)?;
    let transaction = connection.transaction().map_err(db_error)?;
    transaction
        .execute_batch("DELETE FROM card_tags; DELETE FROM oracle_tags; DELETE FROM oracle_cards;")
        .map_err(db_error)?;

    let card_count = load_oracle_cards(&transaction, cards_response)?;
    let (tag_count, tagging_count) = load_oracle_tags(&transaction, tags_response)?;
    if card_count == 0 || tag_count == 0 {
        return Err("Scryfall bulk data contained no Oracle Cards or Oracle Tags.".to_string());
    }

    transaction
        .execute(
            "INSERT INTO app_metadata(key, value) VALUES ('oracle_cards_updated_at', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [&cards_file.updated_at],
        )
        .map_err(db_error)?;
    transaction
        .execute(
            "INSERT INTO app_metadata(key, value) VALUES ('oracle_tags_updated_at', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [&tags_file.updated_at],
        )
        .map_err(db_error)?;
    transaction.commit().map_err(db_error)?;

    Ok(SyncSummary {
        oracle_cards: card_count,
        oracle_tags: tag_count,
        card_taggings: tagging_count,
        updated_at,
        already_current: false,
    })
}

fn count_taggings(connection: &Connection) -> Result<usize, String> {
    connection
        .query_row("SELECT COUNT(*) FROM card_tags", [], |row| row.get(0))
        .map_err(db_error)
}

#[tauri::command]
async fn sync_scryfall(state: State<'_, AppState>) -> Result<SyncSummary, String> {
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || sync_scryfall_data(&db))
        .await
        .map_err(|error| format!("Scryfall sync task failed: {error}"))?
}

fn normalized(value: &str) -> String {
    value.trim().to_lowercase()
}

fn identifier_key(input: &ResolveInput) -> String {
    if let Some(id) = input
        .scryfall_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        return format!("id:{}", normalized(id));
    }
    if let (Some(set_code), Some(collector_number)) = (
        input
            .set_code
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
        input
            .collector_number
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
    ) {
        return format!(
            "print:{}:{}",
            normalized(set_code),
            normalized(collector_number)
        );
    }
    if let Some(set_code) = input
        .set_code
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        return format!(
            "name-set:{}:{}",
            normalized(&input.name),
            normalized(set_code)
        );
    }
    format!("name:{}", normalized(&input.name))
}

fn request_identifier(input: &ResolveInput) -> Value {
    if let Some(id) = input
        .scryfall_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        json!({ "id": normalized(id) })
    } else if let (Some(set_code), Some(collector_number)) = (
        input
            .set_code
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
        input
            .collector_number
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
    ) {
        json!({
            "set": normalized(set_code),
            "collector_number": collector_number
        })
    } else if let Some(set_code) = input
        .set_code
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        json!({ "name": input.name, "set": normalized(set_code) })
    } else {
        json!({ "name": input.name })
    }
}

fn matches_input(input: &ResolveInput, card: &ApiCard) -> bool {
    if let Some(id) = input
        .scryfall_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        return normalized(id) == normalized(&card.id);
    }
    if let (Some(set_code), Some(collector_number)) = (
        input
            .set_code
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
        input
            .collector_number
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
    ) {
        return normalized(set_code) == normalized(&card.set)
            && normalized(collector_number) == normalized(&card.collector_number);
    }
    if let Some(set_code) = input
        .set_code
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        return normalized(&input.name) == normalized(&card.name)
            && normalized(set_code) == normalized(&card.set);
    }
    normalized(&input.name) == normalized(&card.name)
}

fn persist_printing(connection: &Connection, card: &ApiCard) -> Result<(), String> {
    let Some(oracle_id) = card.oracle_id.as_deref() else {
        return Err(format!(
            "Scryfall returned '{}' without an Oracle ID.",
            card.name
        ));
    };
    connection
        .execute(
            "INSERT INTO resolved_printings
                (scryfall_id, oracle_id, name, set_code, collector_number,
                 color_identity, mana_value, type_line, legalities)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(scryfall_id) DO UPDATE SET
                oracle_id = excluded.oracle_id,
                name = excluded.name,
                set_code = excluded.set_code,
                collector_number = excluded.collector_number,
                color_identity = excluded.color_identity,
                mana_value = excluded.mana_value,
                type_line = excluded.type_line,
                legalities = excluded.legalities",
            params![
                card.id,
                oracle_id,
                card.name,
                card.set,
                card.collector_number,
                serde_json::to_string(&card.color_identity).map_err(db_error)?,
                card.cmc,
                card.type_line,
                serde_json::to_string(&card.legalities).map_err(db_error)?,
            ],
        )
        .map_err(db_error)?;
    Ok(())
}

fn resolve_cards(
    db: &Arc<Mutex<Connection>>,
    rows: Vec<ResolveInput>,
) -> Result<ResolveSummary, String> {
    if rows.is_empty() {
        return Ok(ResolveSummary {
            matches: Vec::new(),
            not_found_row_ids: Vec::new(),
        });
    }
    let mut rows_by_key: HashMap<String, Vec<String>> = HashMap::new();
    let mut identifiers_by_key: HashMap<String, Value> = HashMap::new();
    for row in &rows {
        if row.row_id.trim().is_empty() || row.name.trim().is_empty() {
            return Err("Each row needs a row ID and card name before resolution.".to_string());
        }
        let key = identifier_key(row);
        rows_by_key
            .entry(key.clone())
            .or_default()
            .push(row.row_id.clone());
        identifiers_by_key
            .entry(key)
            .or_insert_with(|| request_identifier(row));
    }

    let mut found_by_row = HashMap::<String, ResolvedCard>::new();
    let mut not_found = HashSet::<String>::new();
    {
        let connection = lock_db(db)?;
        for row in &rows {
            if let Some(id) = row.scryfall_id.as_deref() {
                let cached = connection
                    .query_row(
                        "SELECT scryfall_id, oracle_id, name, set_code, collector_number,
                                color_identity, mana_value, type_line, legalities
                         FROM resolved_printings WHERE scryfall_id = ?1",
                        [id],
                        |record| {
                            Ok((
                                record.get::<_, String>(0)?,
                                record.get::<_, String>(1)?,
                                record.get::<_, String>(2)?,
                                record.get::<_, String>(3)?,
                                record.get::<_, String>(4)?,
                                record.get::<_, String>(5)?,
                                record.get::<_, Option<f64>>(6)?,
                                record.get::<_, Option<String>>(7)?,
                                record.get::<_, String>(8)?,
                            ))
                        },
                    )
                    .optional()
                    .map_err(db_error)?;
                if let Some((
                    scryfall_id,
                    oracle_id,
                    name,
                    set_code,
                    collector_number,
                    color_identity_json,
                    mana_value,
                    type_line,
                    legalities_json,
                )) = cached
                {
                    let color_identity =
                        serde_json::from_str(&color_identity_json).map_err(db_error)?;
                    let legalities: Value =
                        serde_json::from_str(&legalities_json).map_err(db_error)?;
                    found_by_row.insert(
                        row.row_id.clone(),
                        ResolvedCard {
                            row_id: row.row_id.clone(),
                            scryfall_id,
                            oracle_id,
                            name,
                            set_code,
                            collector_number,
                            color_identity,
                            mana_value,
                            type_line,
                            commander_legality: legalities
                                .get("commander")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        },
                    );
                    not_found.remove(&row.row_id);
                }
            }
        }
    }

    let pending_keys: Vec<String> = identifiers_by_key
        .keys()
        .filter(|key| {
            rows_by_key.get(*key).is_some_and(|row_ids| {
                row_ids
                    .iter()
                    .any(|row_id| !found_by_row.contains_key(row_id))
            })
        })
        .cloned()
        .collect();
    let client = make_client()?;
    for (chunk_index, keys) in pending_keys.chunks(75).enumerate() {
        if chunk_index > 0 {
            thread::sleep(Duration::from_millis(510));
        }
        let batch_keys: HashSet<String> = keys.iter().cloned().collect();
        let identifiers: Vec<Value> = keys
            .iter()
            .filter_map(|key| identifiers_by_key.get(key).cloned())
            .collect();
        let response = client
            .post(COLLECTION_URL)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&json!({ "identifiers": identifiers }))
            .send()
            .map_err(|error| format!("Could not resolve cards with Scryfall: {error}"))?;
        if !response.status().is_success() {
            return Err(request_error(response, "card collection lookup"));
        }
        let result: CollectionApiResponse = response.json().map_err(|error| {
            format!("Scryfall returned an invalid card lookup response: {error}")
        })?;

        for card in result.data {
            let connection = lock_db(db)?;
            persist_printing(&connection, &card)?;
            drop(connection);
            for row in rows.iter().filter(|row| {
                batch_keys.contains(&identifier_key(row)) && matches_input(row, &card)
            }) {
                if let Some(oracle_id) = card.oracle_id.as_deref() {
                    found_by_row.insert(
                        row.row_id.clone(),
                        ResolvedCard {
                            row_id: row.row_id.clone(),
                            scryfall_id: card.id.clone(),
                            oracle_id: oracle_id.to_string(),
                            name: card.name.clone(),
                            set_code: card.set.clone(),
                            collector_number: card.collector_number.clone(),
                            color_identity: card.color_identity.clone(),
                            mana_value: card.cmc,
                            type_line: card.type_line.clone(),
                            commander_legality: card
                                .legalities
                                .get("commander")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        },
                    );
                    not_found.remove(&row.row_id);
                }
            }
        }
        for missing in result.not_found {
            let missing_key = if let Some(id) = missing.get("id").and_then(Value::as_str) {
                format!("id:{}", normalized(id))
            } else if let (Some(set), Some(number)) = (
                missing.get("set").and_then(Value::as_str),
                missing.get("collector_number").and_then(Value::as_str),
            ) {
                format!("print:{}:{}", normalized(set), normalized(number))
            } else if let (Some(name), Some(set)) = (
                missing.get("name").and_then(Value::as_str),
                missing.get("set").and_then(Value::as_str),
            ) {
                format!("name-set:{}:{}", normalized(name), normalized(set))
            } else if let Some(name) = missing.get("name").and_then(Value::as_str) {
                format!("name:{}", normalized(name))
            } else {
                continue;
            };
            if let Some(row_ids) = rows_by_key.get(&missing_key) {
                for row_id in row_ids {
                    if !found_by_row.contains_key(row_id) {
                        not_found.insert(row_id.clone());
                    }
                }
            }
        }
    }

    for row in &rows {
        if !found_by_row.contains_key(&row.row_id) {
            not_found.insert(row.row_id.clone());
        }
    }
    let mut matches: Vec<ResolvedCard> = found_by_row.into_values().collect();
    matches.sort_by(|left, right| left.row_id.cmp(&right.row_id));
    let mut not_found_row_ids: Vec<String> = not_found.into_iter().collect();
    not_found_row_ids.sort();
    Ok(ResolveSummary {
        matches,
        not_found_row_ids,
    })
}

fn name_search_query(search_term: &str) -> Result<String, String> {
    let search_term = search_term.trim();
    let character_count = search_term.chars().count();
    if character_count < 2 {
        return Err("Enter at least two characters to search for a card.".to_string());
    }
    if character_count > 100 {
        return Err("Card search terms must be 100 characters or fewer.".to_string());
    }
    if search_term.chars().any(char::is_control) {
        return Err("Card search terms cannot contain control characters.".to_string());
    }
    let escaped = search_term.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("name:\"{escaped}\""))
}

fn search_cards(
    db: &Arc<Mutex<Connection>>,
    search_term: &str,
) -> Result<Vec<CollectionSearchResult>, String> {
    let query = name_search_query(search_term)?;
    let client = make_client()?;
    let response = client
        .get(CARD_SEARCH_URL)
        .header(reqwest::header::ACCEPT, "application/json")
        .query(&[
            ("q", query.as_str()),
            ("unique", "prints"),
            ("order", "released"),
            ("dir", "desc"),
            ("page", "1"),
        ])
        .send()
        .map_err(|error| format!("Could not search Scryfall cards: {error}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    if !response.status().is_success() {
        return Err(request_error(response, "card search"));
    }
    let result: CardSearchResponse = response
        .json()
        .map_err(|error| format!("Scryfall returned an invalid card search response: {error}"))?;
    let cards: Vec<ApiCard> = result
        .data
        .into_iter()
        .filter(|card| card.oracle_id.is_some())
        .take(20)
        .collect();

    let mut connection = lock_db(db)?;
    let transaction = connection.transaction().map_err(db_error)?;
    let search_results = cards
        .iter()
        .map(|card| {
            persist_printing(&transaction, card)?;
            Ok(CollectionSearchResult {
                scryfall_id: card.id.clone(),
                oracle_id: card.oracle_id.clone().ok_or_else(|| {
                    format!("Scryfall returned '{}' without an Oracle ID.", card.name)
                })?,
                name: card.name.clone(),
                set_code: card.set.clone(),
                collector_number: card.collector_number.clone(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    transaction.commit().map_err(db_error)?;
    Ok(search_results)
}

#[tauri::command]
async fn resolve_collection_cards(
    state: State<'_, AppState>,
    rows: Vec<ResolveInput>,
) -> Result<ResolveSummary, String> {
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || resolve_cards(&db, rows))
        .await
        .map_err(|error| format!("Card resolution task failed: {error}"))?
}

#[tauri::command]
async fn search_collection_cards(
    state: State<'_, AppState>,
    search_term: String,
) -> Result<Vec<CollectionSearchResult>, String> {
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || search_cards(&db, &search_term))
        .await
        .map_err(|error| format!("Card search task failed: {error}"))?
}

fn save_deck_data(db: &Arc<Mutex<Connection>>, input: SaveDeckInput) -> Result<i64, String> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err("A deck name is required.".to_string());
    }
    if input.entries.is_empty() {
        return Err("A deck must contain at least one resolved card.".to_string());
    }
    let commander_entries: Vec<&DeckSaveEntry> = input
        .entries
        .iter()
        .filter(|entry| entry.section == "commander")
        .collect();
    if commander_entries.is_empty() || commander_entries.len() > 2 {
        return Err("Select one or two commander cards before saving.".to_string());
    }
    if commander_entries.iter().any(|entry| entry.quantity != 1) {
        return Err("Each commander entry must have a quantity of one.".to_string());
    }
    let mut commander_ids = HashSet::new();
    if commander_entries
        .iter()
        .any(|entry| !commander_ids.insert(entry.scryfall_id.as_str()))
    {
        return Err("A commander card can only be selected once.".to_string());
    }
    for entry in &input.entries {
        if entry.scryfall_id.trim().is_empty() || entry.quantity <= 0 {
            return Err(
                "Every deck entry needs a resolved card and positive quantity.".to_string(),
            );
        }
        if !matches!(
            entry.section.as_str(),
            "commander" | "mainboard" | "sideboard"
        ) {
            return Err("A deck entry has an invalid section.".to_string());
        }
    }

    let mut connection = lock_db(db)?;
    let transaction = connection.transaction().map_err(db_error)?;
    transaction
        .execute("INSERT INTO decks(name) VALUES (?1)", [name])
        .map_err(db_error)?;
    let deck_id = transaction.last_insert_rowid();
    let mut statement = transaction
        .prepare_cached(
            "INSERT INTO deck_entries
                (deck_id, entry_order, scryfall_id, oracle_id, name, section, quantity)
             SELECT ?1, ?2, scryfall_id, oracle_id, name, ?3, ?4
             FROM resolved_printings WHERE scryfall_id = ?5",
        )
        .map_err(db_error)?;
    for (entry_order, entry) in input.entries.iter().enumerate() {
        let inserted = statement
            .execute(params![
                deck_id,
                entry_order as i64,
                entry.section,
                entry.quantity,
                entry.scryfall_id
            ])
            .map_err(db_error)?;
        if inserted != 1 {
            return Err(format!(
                "Card printing '{}' is not cached; resolve the deck again before saving.",
                entry.scryfall_id
            ));
        }
    }
    drop(statement);
    transaction.commit().map_err(db_error)?;
    Ok(deck_id)
}

fn load_decks(connection: &Connection) -> Result<Vec<DeckReview>, String> {
    let mut statement = connection
        .prepare(
            "SELECT d.deck_id, d.name, e.entry_order, e.scryfall_id, e.oracle_id, e.name,
                    e.section, e.quantity, p.set_code, p.collector_number, p.color_identity,
                    p.mana_value, p.type_line, p.legalities
             FROM decks d
             JOIN deck_entries e ON e.deck_id = d.deck_id
             JOIN resolved_printings p ON p.scryfall_id = e.scryfall_id
             ORDER BY d.deck_id DESC, e.entry_order ASC",
        )
        .map_err(db_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, Option<f64>>(11)?,
                row.get::<_, Option<String>>(12)?,
                row.get::<_, String>(13)?,
            ))
        })
        .map_err(db_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)?;

    let mut decks = Vec::<DeckReview>::new();
    for (
        deck_id,
        name,
        entry_order,
        scryfall_id,
        oracle_id,
        card_name,
        section,
        quantity,
        set_code,
        collector_number,
        color_identity_json,
        mana_value,
        type_line,
        legalities_json,
    ) in rows
    {
        if decks.last().is_none_or(|deck| deck.deck_id != deck_id) {
            decks.push(DeckReview {
                deck_id,
                name,
                entries: Vec::new(),
            });
        }
        let color_identity = serde_json::from_str(&color_identity_json).map_err(db_error)?;
        let legalities: Value = serde_json::from_str(&legalities_json).map_err(db_error)?;
        decks
            .last_mut()
            .expect("deck was just added or matched")
            .entries
            .push(DeckReviewEntry {
                entry_order,
                scryfall_id,
                oracle_id,
                name: card_name,
                section,
                quantity,
                set_code,
                collector_number,
                color_identity,
                mana_value,
                type_line,
                commander_legality: legalities
                    .get("commander")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
    }
    Ok(decks)
}

fn load_functional_tags(connection: &Connection) -> Result<Vec<FunctionalTag>, String> {
    let mut statement = connection
        .prepare(
            "SELECT ot.tag_id, ot.label, ot.slug, COUNT(DISTINCT ct.oracle_id)
             FROM oracle_tags ot
             JOIN card_tags ct ON ct.tag_id = ot.tag_id
             WHERE ot.tag_type = 'oracle'
             GROUP BY ot.tag_id, ot.label, ot.slug
             ORDER BY lower(ot.label), ot.tag_id",
        )
        .map_err(db_error)?;
    statement
        .query_map([], |row| {
            Ok(FunctionalTag {
                tag_id: row.get(0)?,
                label: row.get(1)?,
                slug: row.get(2)?,
                card_count: row.get(3)?,
            })
        })
        .map_err(db_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)
}

fn load_deck_tag_coverage(
    connection: &Connection,
    deck_id: i64,
    total_deck_copies: i64,
) -> Result<Vec<DeckTagCoverage>, String> {
    let mut statement = connection
        .prepare(
            "SELECT ot.tag_id, ot.label, SUM(e.quantity), COUNT(DISTINCT e.entry_order)
             FROM deck_entries e
             JOIN card_tags ct ON ct.oracle_id = e.oracle_id
             JOIN oracle_tags ot ON ot.tag_id = ct.tag_id
             WHERE e.deck_id = ?1
               AND e.section IN ('commander', 'mainboard')
               AND ot.tag_type = 'oracle'
             GROUP BY ot.tag_id, ot.label
             ORDER BY SUM(e.quantity) DESC, lower(ot.label), ot.tag_id",
        )
        .map_err(db_error)?;
    statement
        .query_map([deck_id], |row| {
            Ok(DeckTagCoverage {
                tag_id: row.get(0)?,
                label: row.get(1)?,
                tagged_copies: row.get(2)?,
                tagged_entries: row.get(3)?,
                total_deck_copies,
            })
        })
        .map_err(db_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)
}

fn load_candidate_cards(
    connection: &Connection,
    deck_id: i64,
    commander_identity: &HashSet<String>,
    deck_oracle_ids: &HashSet<String>,
) -> Result<Vec<CandidateCard>, String> {
    let mut statement = connection
        .prepare(
            "SELECT ce.scryfall_id, ce.oracle_id, ce.name, SUM(ce.quantity),
                    p.color_identity, p.mana_value, p.type_line, p.legalities,
                    COALESCE((
                        SELECT SUM(e.quantity)
                        FROM deck_entries e
                        WHERE e.deck_id = ?1 AND e.scryfall_id = ce.scryfall_id
                    ), 0)
             FROM collection_entries ce
             JOIN resolved_printings p ON p.scryfall_id = ce.scryfall_id
             GROUP BY ce.scryfall_id, ce.oracle_id, ce.name, p.color_identity,
                      p.mana_value, p.type_line, p.legalities
             ORDER BY lower(ce.name), ce.scryfall_id",
        )
        .map_err(db_error)?;
    let rows = statement
        .query_map([deck_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<f64>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, i64>(8)?,
            ))
        })
        .map_err(db_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)?;

    let mut candidates = HashMap::<String, CandidateCard>::new();
    for (
        scryfall_id,
        oracle_id,
        name,
        owned_copies,
        color_identity_json,
        mana_value,
        type_line,
        legalities_json,
        copies_in_deck,
    ) in rows
    {
        let available_copies = owned_copies - copies_in_deck;
        if available_copies <= 0 {
            continue;
        }
        let color_identity: Vec<String> =
            serde_json::from_str(&color_identity_json).map_err(db_error)?;
        if color_identity
            .iter()
            .any(|color| !commander_identity.contains(color))
        {
            continue;
        }
        let legalities: Value = serde_json::from_str(&legalities_json).map_err(db_error)?;
        if legalities.get("commander").and_then(Value::as_str) != Some("legal") {
            continue;
        }
        let basic_land = type_line
            .as_deref()
            .is_some_and(|type_line| type_line.to_lowercase().contains("basic land"));
        if deck_oracle_ids.contains(&oracle_id) && !basic_land {
            continue;
        }

        let candidate = candidates
            .entry(oracle_id.clone())
            .or_insert_with(|| CandidateCard {
                oracle_id: oracle_id.clone(),
                scryfall_id: scryfall_id.clone(),
                name: name.clone(),
                mana_value,
                available_copies: 0,
                best_printing_copies: 0,
                basic_land,
            });
        candidate.available_copies = candidate
            .available_copies
            .checked_add(available_copies)
            .ok_or_else(|| format!("Owned quantity overflow for '{}'.", name))?;
        if available_copies > candidate.best_printing_copies
            || (available_copies == candidate.best_printing_copies
                && scryfall_id < candidate.scryfall_id)
        {
            candidate.scryfall_id = scryfall_id;
            candidate.name = name;
            candidate.mana_value = mana_value;
            candidate.best_printing_copies = available_copies;
        }
    }

    let mut candidates: Vec<CandidateCard> = candidates.into_values().collect();
    candidates.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.oracle_id.cmp(&right.oracle_id))
    });
    Ok(candidates)
}

fn load_card_tags(
    connection: &Connection,
    deck_id: i64,
) -> Result<HashMap<String, HashMap<String, CardTag>>, String> {
    let mut statement = connection
        .prepare(
            "SELECT ct.oracle_id, ct.tag_id, ot.label, ct.weight
             FROM card_tags ct
             JOIN oracle_tags ot ON ot.tag_id = ct.tag_id
             WHERE ot.tag_type = 'oracle'
               AND (
                   ct.oracle_id IN (
                       SELECT oracle_id FROM deck_entries WHERE deck_id = ?1
                   )
                   OR ct.oracle_id IN (
                       SELECT oracle_id FROM collection_entries
                   )
               )
             ORDER BY lower(ot.label), ot.tag_id",
        )
        .map_err(db_error)?;
    let rows = statement
        .query_map([deck_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(db_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)?;
    let mut tags_by_oracle = HashMap::<String, HashMap<String, CardTag>>::new();
    for (oracle_id, tag_id, label, weight) in rows {
        tags_by_oracle
            .entry(oracle_id)
            .or_default()
            .insert(tag_id, CardTag { label, weight });
    }
    Ok(tags_by_oracle)
}

fn recommendation_data(
    connection: &Connection,
    deck_id: i64,
    priority_tag_ids: Vec<String>,
) -> Result<RecommendationData, String> {
    let deck = load_decks(connection)?
        .into_iter()
        .find(|deck| deck.deck_id == deck_id)
        .ok_or_else(|| format!("Saved deck {deck_id} was not found."))?;
    let commanders: Vec<&DeckReviewEntry> = deck
        .entries
        .iter()
        .filter(|entry| entry.section == "commander")
        .collect();
    if commanders.is_empty() {
        return Err("The saved deck has no commander selected.".to_string());
    }

    let total_deck_copies = deck
        .entries
        .iter()
        .filter(|entry| entry.section != "sideboard")
        .try_fold(0_i64, |total, entry| total.checked_add(entry.quantity))
        .ok_or_else(|| "Deck size exceeded the supported quantity range.".to_string())?;
    let commander_identity: HashSet<String> = commanders
        .iter()
        .flat_map(|entry| entry.color_identity.iter().cloned())
        .collect();
    let deck_oracle_ids: HashSet<String> = deck
        .entries
        .iter()
        .map(|entry| entry.oracle_id.clone())
        .collect();

    let functional_tags = load_functional_tags(connection)?;
    let known_tag_ids: HashSet<String> = functional_tags
        .iter()
        .map(|tag| tag.tag_id.clone())
        .collect();
    let priority_tag_ids: HashSet<String> = priority_tag_ids.into_iter().collect();
    if priority_tag_ids
        .iter()
        .any(|tag_id| !known_tag_ids.contains(tag_id))
    {
        return Err("One or more selected priority tags are no longer available.".to_string());
    }
    let tag_coverage = load_deck_tag_coverage(connection, deck_id, total_deck_copies)?;
    let tags_by_oracle = load_card_tags(connection, deck_id)?;
    let candidates =
        load_candidate_cards(connection, deck_id, &commander_identity, &deck_oracle_ids)?;

    let mut recommendations = Vec::new();
    for cut in deck
        .entries
        .iter()
        .filter(|entry| entry.section == "mainboard")
    {
        let cut_tags = tags_by_oracle.get(&cut.oracle_id);
        let mut ranked = Vec::<RankedRecommendation>::new();
        for candidate in &candidates {
            if candidate.oracle_id == cut.oracle_id {
                continue;
            }
            let Some(candidate_tags) = tags_by_oracle.get(&candidate.oracle_id) else {
                continue;
            };
            let mut shared_tags = Vec::new();
            let mut priority_tags = Vec::new();
            for (tag_id, evidence) in candidate_tags {
                let is_priority = priority_tag_ids.contains(tag_id);
                if cut_tags.is_some_and(|tags| tags.contains_key(tag_id)) {
                    shared_tags.push(RecommendationTag {
                        tag_id: tag_id.clone(),
                        label: evidence.label.clone(),
                        weight: evidence.weight.clone(),
                        is_priority,
                    });
                }
                if is_priority {
                    priority_tags.push(RecommendationTag {
                        tag_id: tag_id.clone(),
                        label: evidence.label.clone(),
                        weight: evidence.weight.clone(),
                        is_priority: true,
                    });
                }
            }
            if shared_tags.is_empty() && priority_tags.is_empty() {
                continue;
            }
            shared_tags.sort_by(|left, right| left.label.cmp(&right.label));
            priority_tags.sort_by(|left, right| left.label.cmp(&right.label));
            let priority_count = priority_tags.len();
            let shared_count = shared_tags.len();
            let mana_value_difference = match (cut.mana_value, candidate.mana_value) {
                (Some(cut_value), Some(add_value)) => (cut_value - add_value).abs(),
                _ => f64::INFINITY,
            };
            ranked.push(RankedRecommendation {
                recommendation: SwapRecommendation {
                    cut_entry_order: cut.entry_order,
                    cut_scryfall_id: cut.scryfall_id.clone(),
                    cut_name: cut.name.clone(),
                    cut_mana_value: cut.mana_value,
                    add_oracle_id: candidate.oracle_id.clone(),
                    add_scryfall_id: candidate.scryfall_id.clone(),
                    add_name: candidate.name.clone(),
                    add_mana_value: candidate.mana_value,
                    available_copies: candidate.available_copies,
                    basic_land: candidate.basic_land,
                    shared_tags,
                    priority_tags,
                },
                priority_count,
                shared_count,
                mana_value_difference,
            });
        }
        ranked.sort_by(|left, right| {
            right
                .priority_count
                .cmp(&left.priority_count)
                .then_with(|| right.shared_count.cmp(&left.shared_count))
                .then_with(|| {
                    left.mana_value_difference
                        .total_cmp(&right.mana_value_difference)
                })
                .then_with(|| {
                    right
                        .recommendation
                        .available_copies
                        .cmp(&left.recommendation.available_copies)
                })
                .then_with(|| {
                    left.recommendation
                        .add_name
                        .cmp(&right.recommendation.add_name)
                })
                .then_with(|| {
                    left.recommendation
                        .add_oracle_id
                        .cmp(&right.recommendation.add_oracle_id)
                })
        });
        recommendations.extend(
            ranked
                .into_iter()
                .take(3)
                .map(|ranked| ranked.recommendation),
        );
    }

    Ok(RecommendationData {
        deck_id,
        total_deck_copies,
        functional_tags,
        tag_coverage,
        recommendations,
    })
}

#[tauri::command]
async fn get_deck_recommendations(
    state: State<'_, AppState>,
    deck_id: i64,
    priority_tag_ids: Vec<String>,
) -> Result<RecommendationData, String> {
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || {
        let connection = lock_db(&db)?;
        recommendation_data(&connection, deck_id, priority_tag_ids)
    })
    .await
    .map_err(|error| format!("Recommendation analysis task failed: {error}"))?
}

#[tauri::command]
fn get_decks(state: State<'_, AppState>) -> Result<Vec<DeckReview>, String> {
    let connection = lock_db(&state.db)?;
    load_decks(&connection)
}

fn validate_deck_file_path(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Deck file paths must be absolute.".to_string());
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    if !matches!(extension.as_deref(), Some("txt" | "json")) {
        return Err("Deck files must use the .txt or .json extension.".to_string());
    }
    Ok(())
}

fn read_deck_file_contents(path: &Path) -> Result<String, String> {
    validate_deck_file_path(path)?;
    let metadata = fs::metadata(path).map_err(db_error)?;
    if metadata.len() > MAX_DECK_FILE_BYTES {
        return Err("Deck files must be 2 MB or smaller.".to_string());
    }
    fs::read_to_string(path).map_err(|error| format!("Could not read the deck file: {error}"))
}

fn write_deck_file_contents(path: &Path, contents: &str) -> Result<(), String> {
    validate_deck_file_path(path)?;
    if contents.len() as u64 > MAX_DECK_FILE_BYTES {
        return Err("Deck files must be 2 MB or smaller.".to_string());
    }
    if !path.parent().is_some_and(Path::is_dir) {
        return Err("The selected deck folder does not exist.".to_string());
    }
    fs::write(path, contents).map_err(|error| format!("Could not save the deck file: {error}"))
}

#[tauri::command]
async fn read_deck_file(path: String) -> Result<String, String> {
    let path = PathBuf::from(path);
    tauri::async_runtime::spawn_blocking(move || read_deck_file_contents(&path))
        .await
        .map_err(|error| format!("Deck file read task failed: {error}"))?
}

#[tauri::command]
async fn write_deck_file(path: String, contents: String) -> Result<(), String> {
    let path = PathBuf::from(path);
    tauri::async_runtime::spawn_blocking(move || write_deck_file_contents(&path, &contents))
        .await
        .map_err(|error| format!("Deck file write task failed: {error}"))?
}

#[tauri::command]
async fn save_deck(state: State<'_, AppState>, input: SaveDeckInput) -> Result<i64, String> {
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || save_deck_data(&db, input))
        .await
        .map_err(|error| format!("Deck save task failed: {error}"))?
}

fn import_collection(
    db: &Arc<Mutex<Connection>>,
    rows: Vec<CollectionImportRow>,
    mode: &str,
) -> Result<ImportSummary, String> {
    if mode != "set" && mode != "add" {
        return Err("Quantity mode must be 'set' or 'add'.".to_string());
    }
    if rows.is_empty() {
        return Err("There are no resolved rows to import.".to_string());
    }
    for row in &rows {
        if row.scryfall_id.trim().is_empty()
            || row.oracle_id.trim().is_empty()
            || row.name.trim().is_empty()
            || row.quantity <= 0
        {
            return Err(
                "Every imported row needs a resolved card and a positive quantity.".to_string(),
            );
        }
    }
    let mut aggregated = HashMap::<
        (String, bool, String, String, bool, bool, bool, bool),
        CollectionImportRow,
    >::new();
    for row in rows {
        let key = (
            row.scryfall_id.clone(),
            row.foil,
            row.condition
                .clone()
                .unwrap_or_else(|| "Near Mint".to_string()),
            row.language
                .clone()
                .unwrap_or_else(|| "English".to_string()),
            row.proxy,
            row.altered,
            row.signed,
            row.misprint,
        );
        if let Some(existing) = aggregated.get_mut(&key) {
            existing.quantity = existing
                .quantity
                .checked_add(row.quantity)
                .ok_or_else(|| format!("Quantity overflow for '{}'.", row.name))?;
        } else {
            aggregated.insert(key, row);
        }
    }
    let rows: Vec<CollectionImportRow> = aggregated.into_values().collect();

    let mut connection = lock_db(db)?;
    let transaction = connection.transaction().map_err(db_error)?;
    let mut statement = transaction
        .prepare_cached(
            "INSERT INTO collection_entries
                (scryfall_id, oracle_id, name, set_code, collector_number, quantity, foil,
                 condition, language, proxy, altered, signed, misprint, purchase_price,
                 purchase_price_currency, added)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(scryfall_id, foil, condition, language, proxy, altered, signed, misprint)
             DO UPDATE SET
                oracle_id = excluded.oracle_id,
                name = excluded.name,
                set_code = excluded.set_code,
                collector_number = excluded.collector_number,
                quantity = CASE WHEN ?17 = 'add'
                                THEN collection_entries.quantity + excluded.quantity
                                ELSE excluded.quantity END,
                purchase_price = excluded.purchase_price,
                purchase_price_currency = excluded.purchase_price_currency,
                added = excluded.added",
        )
        .map_err(db_error)?;
    let mut imported_copies = 0;
    for row in &rows {
        statement
            .execute(params![
                row.scryfall_id,
                row.oracle_id,
                row.name,
                row.set_code.as_deref().unwrap_or(""),
                row.collector_number.as_deref().unwrap_or(""),
                row.quantity,
                row.foil as i64,
                row.condition.as_deref().unwrap_or("Near Mint"),
                row.language.as_deref().unwrap_or("English"),
                row.proxy as i64,
                row.altered as i64,
                row.signed as i64,
                row.misprint as i64,
                row.purchase_price,
                row.purchase_price_currency,
                row.added,
                mode,
            ])
            .map_err(db_error)?;
        imported_copies += row.quantity;
    }
    drop(statement);
    transaction.commit().map_err(db_error)?;

    Ok(ImportSummary {
        imported_entries: rows.len(),
        imported_copies,
        mode: mode.to_string(),
    })
}

#[tauri::command]
async fn import_collection_rows(
    state: State<'_, AppState>,
    rows: Vec<CollectionImportRow>,
    mode: String,
) -> Result<ImportSummary, String> {
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || import_collection(&db, rows, &mode))
        .await
        .map_err(|error| format!("Collection import task failed: {error}"))?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let default_data_folder = app.path().app_data_dir()?;
            let settings_path = app.path().app_config_dir()?.join("settings.json");
            let settings = load_app_settings(&settings_path, &default_data_folder)
                .map_err(std::io::Error::other)?;
            let data_folder = PathBuf::from(&settings.data_folder);
            fs::create_dir_all(&data_folder)?;
            fs::create_dir_all(data_folder.join(DECKS_DIRECTORY_NAME))?;
            if !settings_path.exists() {
                save_app_settings(&settings_path, &settings).map_err(std::io::Error::other)?;
            }
            let database_path = data_folder.join(DATABASE_FILE_NAME);
            let connection = initialize_database(&database_path).map_err(std::io::Error::other)?;
            app.manage(AppState {
                db: Arc::new(Mutex::new(connection)),
                settings: Arc::new(Mutex::new(settings)),
                settings_path,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_status,
            get_app_settings,
            change_data_folder,
            set_active_deck,
            get_collection,
            export_database_backup,
            restore_database_backup,
            get_decks,
            read_deck_file,
            write_deck_file,
            get_deck_recommendations,
            sync_scryfall,
            resolve_collection_cards,
            search_collection_cards,
            import_collection_rows,
            save_deck
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_database() -> Arc<Mutex<Connection>> {
        let connection = Connection::open_in_memory().expect("open in-memory database");
        connection
            .execute_batch(MIGRATION_001)
            .expect("apply initial migration");
        connection
            .execute_batch(MIGRATION_002)
            .expect("apply tag hierarchy migration");
        connection
            .execute_batch(MIGRATION_003)
            .expect("apply deck migration");
        Arc::new(Mutex::new(connection))
    }

    fn temporary_test_directory(label: &str) -> PathBuf {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "commander-collection-{label}-{}-{unique_id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary test directory");
        path
    }

    fn import_row(quantity: i64) -> CollectionImportRow {
        CollectionImportRow {
            scryfall_id: "printing-id".to_string(),
            oracle_id: "oracle-id".to_string(),
            name: "Sol Ring".to_string(),
            set_code: Some("c21".to_string()),
            collector_number: Some("263".to_string()),
            quantity,
            foil: false,
            condition: Some("Near Mint".to_string()),
            language: Some("English".to_string()),
            proxy: false,
            altered: false,
            signed: false,
            misprint: false,
            purchase_price: None,
            purchase_price_currency: None,
            added: None,
        }
    }

    fn cache_printing(
        connection: &Connection,
        scryfall_id: &str,
        oracle_id: &str,
        name: &str,
        color_identity: &[&str],
        legality: &str,
    ) {
        let color_identity_json =
            serde_json::to_string(color_identity).expect("serialize identity");
        let legalities_json = json!({ "commander": legality }).to_string();
        connection
            .execute(
                "INSERT OR IGNORE INTO oracle_cards
                    (oracle_id, scryfall_id, name, color_identity, mana_value, type_line,
                     oracle_text, legalities)
                 VALUES (?1, ?2, ?3, ?4, 2, 'Creature', NULL, ?5)",
                params![
                    oracle_id,
                    scryfall_id,
                    name,
                    color_identity_json,
                    legalities_json
                ],
            )
            .expect("cache test Oracle card");
        connection
            .execute(
                "INSERT INTO resolved_printings
                    (scryfall_id, oracle_id, name, set_code, collector_number,
                     color_identity, mana_value, type_line, legalities)
                 VALUES (?1, ?2, ?3, 'tst', '1', ?4, 2, 'Creature', ?5)",
                params![
                    scryfall_id,
                    oracle_id,
                    name,
                    color_identity_json,
                    legalities_json
                ],
            )
            .expect("cache test printing");
    }

    fn add_owned_printing(
        connection: &Connection,
        scryfall_id: &str,
        oracle_id: &str,
        name: &str,
        quantity: i64,
    ) {
        connection
            .execute(
                "INSERT INTO collection_entries(scryfall_id, oracle_id, name, quantity)
                 VALUES (?1, ?2, ?3, ?4)",
                params![scryfall_id, oracle_id, name, quantity],
            )
            .expect("add owned test printing");
    }

    fn add_test_tag(connection: &Connection, tag_id: &str, label: &str) {
        connection
            .execute(
                "INSERT INTO oracle_tags(tag_id, tag_type, label, slug)
                 VALUES (?1, 'oracle', ?2, ?3)",
                params![tag_id, label, tag_id],
            )
            .expect("add test tag");
    }

    fn add_card_tag(connection: &Connection, oracle_id: &str, tag_id: &str, weight: &str) {
        connection
            .execute(
                "INSERT INTO card_tags(oracle_id, tag_id, weight)
                 VALUES (?1, ?2, ?3)",
                params![oracle_id, tag_id, weight],
            )
            .expect("add test card tag");
    }

    fn resolve_input(
        scryfall_id: Option<&str>,
        name: &str,
        set_code: Option<&str>,
        collector_number: Option<&str>,
    ) -> ResolveInput {
        ResolveInput {
            row_id: "2".to_string(),
            scryfall_id: scryfall_id.map(str::to_string),
            name: name.to_string(),
            set_code: set_code.map(str::to_string),
            collector_number: collector_number.map(str::to_string),
        }
    }

    #[test]
    fn database_initialization_upgrades_existing_schema() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "commander-collection-migration-{}-{unique_id}.sqlite",
            std::process::id()
        ));
        let initial = Connection::open(&path).expect("open temporary database");
        initial
            .execute_batch(MIGRATION_001)
            .expect("apply initial migration");
        initial
            .pragma_update(None, "user_version", 1)
            .expect("set initial schema version");
        drop(initial);

        let upgraded = initialize_database(&path).expect("upgrade existing database");
        let version: i64 = upgraded
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("read schema version");
        let hierarchy_columns: i64 = upgraded
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('oracle_tags') WHERE name IN ('parent_ids', 'child_ids', 'aliases')",
                [],
                |row| row.get(0),
            )
            .expect("read migrated tag columns");
        let deck_table: i64 = upgraded
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name = 'decks'",
                [],
                |row| row.get(0),
            )
            .expect("read deck table");

        drop(upgraded);
        fs::remove_file(&path).expect("remove temporary database");

        assert_eq!(version, 3);
        assert_eq!(hierarchy_columns, 3);
        assert_eq!(deck_table, 1);
    }

    #[test]
    fn app_settings_round_trip_and_reject_relative_data_folder() {
        let directory = temporary_test_directory("settings");
        let settings_path = directory.join("settings.json");
        let settings = StoredAppSettings {
            data_folder: directory.to_string_lossy().into_owned(),
            last_active_deck_id: Some(7),
        };

        save_app_settings(&settings_path, &settings).expect("save settings");
        let loaded = load_app_settings(&settings_path, &directory).expect("load settings");
        let invalid = StoredAppSettings {
            data_folder: "relative-folder".to_string(),
            last_active_deck_id: None,
        };
        fs::write(
            &settings_path,
            serde_json::to_vec(&invalid).expect("serialize invalid settings"),
        )
        .expect("write invalid settings");

        assert_eq!(loaded.data_folder, settings.data_folder);
        assert_eq!(loaded.last_active_deck_id, Some(7));
        assert!(load_app_settings(&settings_path, &directory).is_err());
        fs::remove_dir_all(directory).expect("remove temporary test directory");
    }

    #[test]
    fn changing_data_folder_copies_database_and_keeps_original() {
        let root = temporary_test_directory("data-folder");
        let current_folder = root.join("current");
        let selected_folder = root.join("selected");
        fs::create_dir_all(&current_folder).expect("create current data folder");
        fs::create_dir_all(&selected_folder).expect("create selected data folder");
        let current_database_path = current_folder.join(DATABASE_FILE_NAME);
        let connection =
            initialize_database(&current_database_path).expect("initialize current database");
        connection
            .execute(
                "INSERT INTO collection_entries(scryfall_id, oracle_id, name, quantity)
                 VALUES ('printing', 'oracle', 'Sol Ring', 2)",
                [],
            )
            .expect("insert test collection row");
        let db = Arc::new(Mutex::new(connection));
        let settings = Arc::new(Mutex::new(StoredAppSettings {
            data_folder: current_folder.to_string_lossy().into_owned(),
            last_active_deck_id: None,
        }));
        let settings_path = root.join("config/settings.json");

        let result = change_data_folder_data(
            &db,
            &settings,
            &settings_path,
            &selected_folder.to_string_lossy(),
        )
        .expect("change data folder");
        let new_database_path = selected_folder.join(DATABASE_FILE_NAME);
        let copied = Connection::open(&new_database_path).expect("open copied database");
        let copied_status = app_status(&copied).expect("read copied database status");
        let loaded_settings =
            load_app_settings(&settings_path, &current_folder).expect("read persisted settings");

        assert!(current_database_path.is_file());
        assert!(new_database_path.is_file());
        assert!(selected_folder.join(DECKS_DIRECTORY_NAME).is_dir());
        assert_eq!(copied_status.collection_copy_count, 2);
        assert_eq!(result.data_folder, selected_folder.to_string_lossy());
        assert_eq!(loaded_settings.data_folder, result.data_folder);
        drop(copied);
        drop(db);
        fs::remove_dir_all(root).expect("remove temporary test directory");
    }

    #[test]
    fn cached_card_resolution_includes_deck_review_metadata() {
        let db = test_database();
        {
            let connection = db.lock().expect("database lock");
            cache_printing(
                &connection,
                "commander-id",
                "commander-oracle",
                "Tatyova, Benthic Druid",
                &["G", "U"],
                "legal",
            );
        }

        let result = resolve_cards(
            &db,
            vec![resolve_input(
                Some("commander-id"),
                "Tatyova, Benthic Druid",
                None,
                None,
            )],
        )
        .expect("resolve cached commander");
        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].color_identity, vec!["G", "U"]);
        assert_eq!(
            result.matches[0].commander_legality.as_deref(),
            Some("legal")
        );
    }

    #[test]
    fn deck_save_is_transactional_and_review_loads_card_details() {
        let db = test_database();
        {
            let connection = db.lock().expect("database lock");
            cache_printing(
                &connection,
                "commander-id",
                "commander-oracle",
                "Tatyova, Benthic Druid",
                &["G", "U"],
                "legal",
            );
            cache_printing(
                &connection,
                "forest-id",
                "forest-oracle",
                "Forest",
                &["G"],
                "legal",
            );
        }

        let deck_id = save_deck_data(
            &db,
            SaveDeckInput {
                name: " Tatyova Lands ".to_string(),
                entries: vec![
                    DeckSaveEntry {
                        scryfall_id: "commander-id".to_string(),
                        section: "commander".to_string(),
                        quantity: 1,
                    },
                    DeckSaveEntry {
                        scryfall_id: "forest-id".to_string(),
                        section: "mainboard".to_string(),
                        quantity: 20,
                    },
                ],
            },
        )
        .expect("save deck");
        let connection = db.lock().expect("database lock");
        let decks = load_decks(&connection).expect("load saved deck");
        assert_eq!(decks.len(), 1);
        assert_eq!(decks[0].deck_id, deck_id);
        assert_eq!(decks[0].name, "Tatyova Lands");
        assert_eq!(decks[0].entries.len(), 2);
        assert_eq!(decks[0].entries[0].section, "commander");
        assert_eq!(decks[0].entries[0].color_identity, vec!["G", "U"]);
        assert_eq!(
            decks[0].entries[0].commander_legality.as_deref(),
            Some("legal")
        );
        assert_eq!(decks[0].entries[1].quantity, 20);
    }

    #[test]
    fn deck_save_rejects_missing_printings_without_leaving_a_partial_deck() {
        let db = test_database();
        let error = save_deck_data(
            &db,
            SaveDeckInput {
                name: "Unresolved".to_string(),
                entries: vec![DeckSaveEntry {
                    scryfall_id: "missing-id".to_string(),
                    section: "commander".to_string(),
                    quantity: 1,
                }],
            },
        )
        .expect_err("missing card printing must be rejected");
        assert!(error.contains("not cached"));
        let connection = db.lock().expect("database lock");
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM decks", [], |row| row.get(0))
            .expect("count saved decks");
        assert_eq!(count, 0);
    }

    #[test]
    fn recommendation_analysis_prioritizes_roles_and_filters_invalid_candidates() {
        let db = test_database();
        let deck_id;
        {
            let connection = db.lock().expect("database lock");
            cache_printing(
                &connection,
                "commander-id",
                "commander-oracle",
                "Green Commander",
                &["G"],
                "legal",
            );
            cache_printing(
                &connection,
                "cut-id",
                "cut-oracle",
                "Cut Card",
                &["G"],
                "legal",
            );
            cache_printing(
                &connection,
                "already-id",
                "already-oracle",
                "Already in Deck",
                &["G"],
                "legal",
            );
            cache_printing(
                &connection,
                "owned-id",
                "owned-oracle",
                "Owned Match",
                &["G"],
                "legal",
            );
            cache_printing(
                &connection,
                "priority-id",
                "priority-oracle",
                "Priority Only",
                &["G"],
                "legal",
            );
            cache_printing(
                &connection,
                "off-color-id",
                "off-color-oracle",
                "Off Color",
                &["U"],
                "legal",
            );
            cache_printing(
                &connection,
                "banned-id",
                "banned-oracle",
                "Banned Card",
                &["G"],
                "banned",
            );
            add_owned_printing(
                &connection,
                "already-id",
                "already-oracle",
                "Already in Deck",
                2,
            );
            add_owned_printing(&connection, "owned-id", "owned-oracle", "Owned Match", 2);
            add_owned_printing(
                &connection,
                "priority-id",
                "priority-oracle",
                "Priority Only",
                1,
            );
            add_owned_printing(
                &connection,
                "off-color-id",
                "off-color-oracle",
                "Off Color",
                1,
            );
            add_owned_printing(&connection, "banned-id", "banned-oracle", "Banned Card", 1);
            add_test_tag(&connection, "ramp-tag", "Ramp");
            add_test_tag(&connection, "draw-tag", "Card Draw");
            for oracle_id in [
                "cut-oracle",
                "already-oracle",
                "owned-oracle",
                "off-color-oracle",
                "banned-oracle",
            ] {
                add_card_tag(&connection, oracle_id, "ramp-tag", "high");
            }
            add_card_tag(&connection, "owned-oracle", "draw-tag", "medium");
            add_card_tag(&connection, "priority-oracle", "draw-tag", "high");
        }

        deck_id = save_deck_data(
            &db,
            SaveDeckInput {
                name: "Test Commander Deck".to_string(),
                entries: vec![
                    DeckSaveEntry {
                        scryfall_id: "commander-id".to_string(),
                        section: "commander".to_string(),
                        quantity: 1,
                    },
                    DeckSaveEntry {
                        scryfall_id: "cut-id".to_string(),
                        section: "mainboard".to_string(),
                        quantity: 1,
                    },
                    DeckSaveEntry {
                        scryfall_id: "already-id".to_string(),
                        section: "mainboard".to_string(),
                        quantity: 1,
                    },
                ],
            },
        )
        .expect("save test deck");

        let connection = db.lock().expect("database lock");
        let result = recommendation_data(&connection, deck_id, vec!["draw-tag".to_string()])
            .expect("analyze test deck");
        assert_eq!(result.total_deck_copies, 3);
        assert!(
            result
                .functional_tags
                .iter()
                .any(|tag| tag.tag_id == "ramp-tag")
        );
        let ramp_coverage = result
            .tag_coverage
            .iter()
            .find(|coverage| coverage.tag_id == "ramp-tag")
            .expect("ramp coverage");
        assert_eq!(ramp_coverage.tagged_copies, 2);
        assert_eq!(ramp_coverage.total_deck_copies, 3);

        let cut_recommendations: Vec<&SwapRecommendation> = result
            .recommendations
            .iter()
            .filter(|recommendation| recommendation.cut_entry_order == 1)
            .collect();
        assert!(cut_recommendations.iter().any(|recommendation| {
            recommendation.add_oracle_id == "owned-oracle"
                && recommendation.shared_tags[0].label == "Ramp"
                && recommendation.priority_tags[0].label == "Card Draw"
                && recommendation.available_copies == 2
        }));
        assert!(
            cut_recommendations
                .iter()
                .any(|recommendation| recommendation.add_oracle_id == "priority-oracle")
        );
        assert!(result.recommendations.iter().all(|recommendation| {
            !matches!(
                recommendation.add_oracle_id.as_str(),
                "already-oracle" | "off-color-oracle" | "banned-oracle"
            )
        }));
        assert!(recommendation_data(&connection, deck_id, vec!["unknown".to_string()]).is_err());
    }

    #[test]
    fn card_resolution_prefers_exact_scryfall_printing_id() {
        let input = resolve_input(Some("PRINT-ID"), "Different Name", None, None);
        let card = ApiCard {
            id: "print-id".to_string(),
            oracle_id: Some("oracle-id".to_string()),
            name: "Sol Ring".to_string(),
            set: "c21".to_string(),
            collector_number: "263".to_string(),
            color_identity: Vec::new(),
            cmc: Some(1.0),
            type_line: None,
            legalities: json!({}),
        };
        assert!(matches_input(&input, &card));
    }

    #[test]
    fn printing_resolution_uses_set_and_collector_number() {
        let input = resolve_input(None, "Sol Ring", Some("C21"), Some("263"));
        let card = ApiCard {
            id: "print-id".to_string(),
            oracle_id: Some("oracle-id".to_string()),
            name: "Sol Ring".to_string(),
            set: "c21".to_string(),
            collector_number: "263".to_string(),
            color_identity: Vec::new(),
            cmc: Some(1.0),
            type_line: None,
            legalities: json!({}),
        };
        assert!(matches_input(&input, &card));
    }

    #[test]
    fn request_identifiers_normalize_ids_and_set_codes() {
        assert_eq!(
            request_identifier(&resolve_input(Some("PRINT-ID"), "Sol Ring", None, None)),
            json!({ "id": "print-id" })
        );
        assert_eq!(
            request_identifier(&resolve_input(None, "Sol Ring", Some("C21"), Some("263"))),
            json!({ "set": "c21", "collector_number": "263" })
        );
        assert_eq!(
            request_identifier(&resolve_input(None, "Sol Ring", Some("C21"), None)),
            json!({ "name": "Sol Ring", "set": "c21" })
        );
    }

    #[test]
    fn card_name_search_quotes_terms_and_rejects_invalid_input() {
        assert_eq!(
            name_search_query("  Sol Ring  ").expect("valid card search"),
            "name:\"Sol Ring\""
        );
        assert_eq!(
            name_search_query("A \"B\"").expect("quoted card search"),
            "name:\"A \\\"B\\\"\""
        );
        assert!(name_search_query(" ").is_err());
        assert!(name_search_query("A").is_err());
        assert!(name_search_query("Bad\nName").is_err());
        assert!(name_search_query(&"a".repeat(101)).is_err());
    }

    #[test]
    fn collection_import_aggregates_duplicates_and_sets_or_adds_quantities() {
        let db = test_database();
        import_collection(&db, vec![import_row(1), import_row(2)], "set").expect("initial import");
        import_collection(&db, vec![import_row(4)], "set").expect("quantity replacement");
        import_collection(&db, vec![import_row(2)], "add").expect("quantity addition");

        let connection = db.lock().expect("database lock");
        let (entries, quantity): (i64, i64) = connection
            .query_row(
                "SELECT COUNT(*), SUM(quantity) FROM collection_entries",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read imported collection");
        assert_eq!(entries, 1);
        assert_eq!(quantity, 6);
    }

    #[test]
    fn invalid_collection_import_does_not_write_any_rows() {
        let db = test_database();
        let error = import_collection(&db, vec![import_row(0)], "set")
            .expect_err("zero quantities must be rejected");
        assert!(error.contains("positive quantity"));
        let connection = db.lock().expect("database lock");
        let entries: i64 = connection
            .query_row("SELECT COUNT(*) FROM collection_entries", [], |row| {
                row.get(0)
            })
            .expect("read collection count");
        assert_eq!(entries, 0);
    }

    #[test]
    fn database_backup_copies_schema_and_local_data() {
        let source = test_database();
        let source_connection = source.lock().expect("source database lock");
        source_connection
            .execute(
                "INSERT INTO app_metadata(key, value) VALUES ('backup_test', 'preserved')",
                [],
            )
            .expect("insert backup fixture");
        let mut destination = Connection::open_in_memory().expect("open destination database");
        destination
            .execute_batch("CREATE TABLE stale_backup_data(value TEXT);")
            .expect("initialize existing backup destination");

        backup_database_contents(&source_connection, &mut destination)
            .expect("copy database contents");

        let metadata: String = destination
            .query_row(
                "SELECT value FROM app_metadata WHERE key = 'backup_test'",
                [],
                |row| row.get(0),
            )
            .expect("read copied metadata");
        let table_count: i64 = destination
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'decks'",
                [],
                |row| row.get(0),
            )
            .expect("read copied schema");
        let stale_table_count: i64 = destination
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'stale_backup_data'",
                [],
                |row| row.get(0),
            )
            .expect("check overwritten backup schema");
        assert_eq!(metadata, "preserved");
        assert_eq!(table_count, 1);
        assert_eq!(stale_table_count, 0);
    }

    #[test]
    fn database_backup_writes_a_readable_sqlite_file() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "commander-collection-backup-{}-{unique_id}.sqlite3",
            std::process::id()
        ));
        let source = test_database();
        source
            .lock()
            .expect("source database lock")
            .execute(
                "INSERT INTO app_metadata(key, value) VALUES ('backup_test', 'saved to file')",
                [],
            )
            .expect("insert backup fixture");

        write_database_backup(&source, &path).expect("write database backup file");
        let backup = Connection::open(&path).expect("open database backup file");
        let metadata: String = backup
            .query_row(
                "SELECT value FROM app_metadata WHERE key = 'backup_test'",
                [],
                |row| row.get(0),
            )
            .expect("read database backup file");
        drop(backup);
        drop(source);
        std::fs::remove_file(&path).expect("remove temporary backup file");

        assert_eq!(metadata, "saved to file");
    }

    #[test]
    fn database_restore_replaces_data_and_keeps_a_safety_backup() {
        let root = temporary_test_directory("restore");
        let data_folder = root.join("data");
        fs::create_dir_all(&data_folder).expect("create active data folder");
        let database_path = data_folder.join(DATABASE_FILE_NAME);
        let backup_path = root.join("incoming-backup.sqlite3");

        let active_connection =
            initialize_database(&database_path).expect("initialize active database");
        active_connection
            .execute(
                "INSERT INTO collection_entries(scryfall_id, oracle_id, name, quantity)
                 VALUES ('old-printing', 'old-oracle', 'Old Card', 3)",
                [],
            )
            .expect("insert existing collection row");
        let db = Arc::new(Mutex::new(active_connection));

        let backup_connection = test_database();
        let backup_database = backup_connection.lock().expect("backup database lock");
        backup_database
            .execute(
                "INSERT INTO collection_entries(scryfall_id, oracle_id, name, quantity)
                 VALUES ('new-printing', 'new-oracle', 'New Card', 1)",
                [],
            )
            .expect("insert restored collection row");
        backup_database
            .pragma_update(None, "user_version", 3)
            .expect("set backup schema version");
        write_database_backup_file(&backup_database, &backup_path).expect("write selected backup");
        drop(backup_database);

        let safety_path =
            restore_database_backup_data(&db, &backup_path).expect("restore selected backup");
        let active = db.lock().expect("active database lock");
        let active_name: String = active
            .query_row("SELECT name FROM collection_entries", [], |row| row.get(0))
            .expect("read restored collection");
        let safety = Connection::open(&safety_path).expect("open automatic safety backup");
        let safety_name: String = safety
            .query_row("SELECT name FROM collection_entries", [], |row| row.get(0))
            .expect("read pre-restore collection");

        assert_eq!(active_name, "New Card");
        assert_eq!(safety_name, "Old Card");
        assert!(safety_path.is_file());

        drop(safety);
        drop(active);
        drop(db);
        drop(backup_connection);
        fs::remove_dir_all(root).expect("remove temporary test directory");
    }

    #[test]
    fn database_restore_rejects_unsupported_backup_without_changing_data() {
        let root = temporary_test_directory("invalid-restore");
        let data_folder = root.join("data");
        fs::create_dir_all(&data_folder).expect("create active data folder");
        let database_path = data_folder.join(DATABASE_FILE_NAME);
        let invalid_backup_path = root.join("unsupported.sqlite3");

        let active_connection =
            initialize_database(&database_path).expect("initialize active database");
        active_connection
            .execute(
                "INSERT INTO collection_entries(scryfall_id, oracle_id, name, quantity)
                 VALUES ('old-printing', 'old-oracle', 'Old Card', 3)",
                [],
            )
            .expect("insert existing collection row");
        let db = Arc::new(Mutex::new(active_connection));
        drop(Connection::open(&invalid_backup_path).expect("create unsupported database"));

        let error = restore_database_backup_data(&db, &invalid_backup_path)
            .expect_err("unsupported schema must be rejected");
        let same_database_error = restore_database_backup_data(&db, &database_path)
            .expect_err("active database cannot be restored as a backup");
        let active = db.lock().expect("active database lock");
        let active_name: String = active
            .query_row("SELECT name FROM collection_entries", [], |row| row.get(0))
            .expect("read unchanged collection");

        assert!(error.contains("schema version 0"));
        assert!(same_database_error.contains("cannot be restored as its own backup"));
        assert_eq!(active_name, "Old Card");
        drop(active);
        drop(db);
        fs::remove_dir_all(root).expect("remove temporary test directory");
    }

    #[test]
    fn database_backup_rejects_the_active_database_path() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "commander-collection-active-db-{}-{unique_id}.sqlite3",
            std::process::id()
        ));
        let connection = Connection::open(&path).expect("open active database");
        let db = Arc::new(Mutex::new(connection));

        let result = write_database_backup(&db, &path);
        drop(db);
        std::fs::remove_file(&path).expect("remove temporary database");

        assert!(result.is_err_and(|error| error.contains("active database")));
    }

    #[test]
    #[ignore = "queries Scryfall's live card-search endpoint"]
    fn live_scryfall_name_search_returns_and_caches_printings() {
        let db = test_database();
        let results = search_cards(&db, "Sol Ring").expect("search live Scryfall");
        assert!(!results.is_empty());
        assert!(results.len() <= 20);
        assert!(
            results
                .iter()
                .any(|card| card.name.eq_ignore_ascii_case("Sol Ring"))
        );
        let connection = db.lock().expect("database lock");
        let cached: i64 = connection
            .query_row("SELECT COUNT(*) FROM resolved_printings", [], |row| {
                row.get(0)
            })
            .expect("count cached printings");
        assert!(cached >= results.len() as i64);
    }

    #[test]
    #[ignore = "downloads the current Scryfall Oracle Cards and Oracle Tags bulk files"]
    fn live_scryfall_sync_loads_and_caches_card_and_tag_data() {
        let db = test_database();
        let first = sync_scryfall_data(&db).expect("sync live Scryfall data");
        assert!(!first.already_current);
        assert!(first.oracle_cards > 10_000);
        assert!(first.oracle_tags > 0);
        assert!(first.card_taggings > 0);

        let second = sync_scryfall_data(&db).expect("check current Scryfall data");
        assert!(second.already_current);
        assert_eq!(second.oracle_cards, first.oracle_cards);
        assert_eq!(second.oracle_tags, first.oracle_tags);
    }

    #[test]
    #[ignore = "queries the live Scryfall card-collection endpoint"]
    fn live_collection_lookup_resolves_exact_id_and_name() {
        let db = test_database();
        let mut name_input = resolve_input(None, "Giant Harbinger", None, None);
        name_input.row_id = "3".to_string();
        let rows = vec![
            resolve_input(
                Some("1f72f461-98d7-45e0-9968-9afb240fbf1e"),
                "Giant Harbinger",
                None,
                None,
            ),
            name_input,
        ];
        let resolved = resolve_cards(&db, rows).expect("resolve cards");
        assert!(resolved.not_found_row_ids.is_empty());
        assert_eq!(resolved.matches.len(), 2);
        assert!(resolved.matches.iter().all(|card| {
            card.scryfall_id == "1f72f461-98d7-45e0-9968-9afb240fbf1e"
                && card.name == "Giant Harbinger"
        }));
    }
}
