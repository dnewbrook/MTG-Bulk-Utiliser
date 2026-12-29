use flate2::read::GzDecoder;
use reqwest::blocking::{Client, Response};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{Manager, State};

const USER_AGENT: &str = "MTGBulkUtiliser/0.1.0";
const BULK_DATA_URL: &str = "https://api.scryfall.com/bulk-data";
const COLLECTION_URL: &str = "https://api.scryfall.com/cards/collection";
const MIGRATION_001: &str = include_str!("../migrations/001_initial.sql");
const MIGRATION_002: &str = include_str!("../migrations/002_tag_hierarchy.sql");
const MIGRATION_003: &str = include_str!("../migrations/003_decks.sql");

struct AppState {
    db: Arc<Mutex<Connection>>,
}

#[derive(Debug, Serialize)]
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

#[tauri::command]
fn get_app_status(state: State<'_, AppState>) -> Result<AppStatus, String> {
    let connection = lock_db(&state.db)?;
    app_status(&connection)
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

#[tauri::command]
fn get_decks(state: State<'_, AppState>) -> Result<Vec<DeckReview>, String> {
    let connection = lock_db(&state.db)?;
    load_decks(&connection)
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
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let database_path = data_dir.join("commander-collection.db");
            let connection = initialize_database(&database_path).map_err(std::io::Error::other)?;
            app.manage(AppState {
                db: Arc::new(Mutex::new(connection)),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_status,
            get_collection,
            get_decks,
            sync_scryfall,
            resolve_collection_cards,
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
                    serde_json::to_string(color_identity).expect("serialize identity"),
                    json!({ "commander": legality }).to_string()
                ],
            )
            .expect("cache test printing");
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
