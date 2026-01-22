CREATE TABLE ban_entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server_addr TEXT NOT NULL,
    channel TEXT NOT NULL,
    kind TEXT NOT NULL,
    mask TEXT NOT NULL,
    oper TEXT NOT NULL,
    begin_at TEXT NOT NULL,
    end_at TEXT,
    removed_at TEXT,
    removed_by TEXT
);

CREATE TABLE ban_comments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ban_id INTEGER NOT NULL,
    oper TEXT NOT NULL,
    comment TEXT NOT NULL,
    at TEXT NOT NULL,
    FOREIGN KEY (ban_id) REFERENCES ban_entries(id) ON DELETE CASCADE
);

CREATE TABLE ban_nicks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ban_id INTEGER NOT NULL,
    full_mask TEXT NOT NULL,
    log TEXT,
    FOREIGN KEY (ban_id) REFERENCES ban_entries(id) ON DELETE CASCADE
);

CREATE INDEX idx_ban_entries_channel ON ban_entries(server_addr, channel, removed_at);
CREATE INDEX idx_ban_entries_expiration ON ban_entries(end_at, removed_at);
CREATE INDEX idx_ban_entries_mask ON ban_entries(mask);
CREATE INDEX idx_ban_comments_ban ON ban_comments(ban_id);
CREATE INDEX idx_ban_nicks_ban ON ban_nicks(ban_id);
CREATE INDEX idx_ban_nicks_mask ON ban_nicks(full_mask);
