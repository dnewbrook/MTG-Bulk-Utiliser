CREATE TABLE oracle_cards (
    oracle_id TEXT PRIMARY KEY NOT NULL,
    scryfall_id TEXT NOT NULL,
    name TEXT NOT NULL,
    color_identity TEXT NOT NULL,
    mana_value REAL,
    type_line TEXT,
    oracle_text TEXT,
    legalities TEXT NOT NULL
);

CREATE TABLE oracle_tags (
    tag_id TEXT PRIMARY KEY NOT NULL,
    tag_type TEXT NOT NULL,
    label TEXT NOT NULL,
    slug TEXT NOT NULL,
    description TEXT
);

CREATE TABLE card_tags (
    oracle_id TEXT NOT NULL,
    tag_id TEXT NOT NULL,
    weight TEXT NOT NULL,
    PRIMARY KEY (oracle_id, tag_id),
    FOREIGN KEY (oracle_id) REFERENCES oracle_cards(oracle_id),
    FOREIGN KEY (tag_id) REFERENCES oracle_tags(tag_id)
);

CREATE TABLE resolved_printings (
    scryfall_id TEXT PRIMARY KEY NOT NULL,
    oracle_id TEXT NOT NULL,
    name TEXT NOT NULL,
    set_code TEXT NOT NULL,
    collector_number TEXT NOT NULL,
    color_identity TEXT NOT NULL,
    mana_value REAL,
    type_line TEXT,
    legalities TEXT NOT NULL
);

CREATE TABLE collection_entries (
    entry_id INTEGER PRIMARY KEY,
    scryfall_id TEXT NOT NULL,
    oracle_id TEXT NOT NULL,
    name TEXT NOT NULL,
    set_code TEXT NOT NULL DEFAULT '',
    collector_number TEXT NOT NULL DEFAULT '',
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    foil INTEGER NOT NULL DEFAULT 0,
    condition TEXT NOT NULL DEFAULT 'Near Mint',
    language TEXT NOT NULL DEFAULT 'English',
    proxy INTEGER NOT NULL DEFAULT 0,
    altered INTEGER NOT NULL DEFAULT 0,
    signed INTEGER NOT NULL DEFAULT 0,
    misprint INTEGER NOT NULL DEFAULT 0,
    purchase_price TEXT,
    purchase_price_currency TEXT,
    added TEXT,
    UNIQUE (scryfall_id, foil, condition, language, proxy, altered, signed, misprint)
);

CREATE TABLE app_metadata (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

CREATE INDEX collection_entries_oracle_id_idx
    ON collection_entries(oracle_id);

CREATE INDEX card_tags_tag_id_idx
    ON card_tags(tag_id);
