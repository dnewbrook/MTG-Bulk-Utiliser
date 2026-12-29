CREATE TABLE decks (
    deck_id INTEGER PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE deck_entries (
    deck_id INTEGER NOT NULL REFERENCES decks(deck_id) ON DELETE CASCADE,
    entry_order INTEGER NOT NULL,
    scryfall_id TEXT NOT NULL,
    oracle_id TEXT NOT NULL,
    name TEXT NOT NULL,
    section TEXT NOT NULL CHECK (section IN ('commander', 'mainboard', 'sideboard')),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    PRIMARY KEY (deck_id, entry_order)
);

CREATE INDEX deck_entries_oracle_id_idx
    ON deck_entries(oracle_id);
