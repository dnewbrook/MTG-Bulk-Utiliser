ALTER TABLE oracle_tags
    ADD COLUMN parent_ids TEXT NOT NULL DEFAULT '[]';

ALTER TABLE oracle_tags
    ADD COLUMN child_ids TEXT NOT NULL DEFAULT '[]';

ALTER TABLE oracle_tags
    ADD COLUMN aliases TEXT NOT NULL DEFAULT '[]';
