-- ChanTracker module database schema (admins only, ban tables moved to make_end_at_nullable)

-- Admin permissions table (account or hostmask based)
CREATE TABLE admins (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server_addr TEXT NOT NULL,
    channel TEXT NOT NULL,
    account TEXT,
    hostmask TEXT,
    level TEXT NOT NULL,  -- 'owner', 'op', 'protected'
    added_at TEXT NOT NULL,
    added_by TEXT NOT NULL,
    CHECK(
        (account IS NOT NULL AND hostmask IS NULL) OR
        (account IS NULL AND hostmask IS NOT NULL) OR
        (account IS NOT NULL AND hostmask IS NOT NULL)
    ),
    UNIQUE(server_addr, channel, account, hostmask)
);

CREATE INDEX idx_admins_lookup ON admins(server_addr, channel, account, hostmask);

-- Protection trigger log
CREATE TABLE protection_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server_addr TEXT NOT NULL,
    channel TEXT NOT NULL,
    nick TEXT NOT NULL,
    hostmask TEXT,
    protection_type TEXT NOT NULL,  -- 'flood', 'repeat', 'capslock', etc.
    message TEXT,
    at TEXT NOT NULL
);

CREATE INDEX idx_protection_log_channel ON protection_log(server_addr, channel, at);
CREATE INDEX idx_protection_log_nick ON protection_log(nick, at);

-- User session tracking (account and hostmask mapping)
CREATE TABLE user_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server_addr TEXT NOT NULL,
    nick TEXT NOT NULL,
    account TEXT,
    hostmask TEXT,
    realname TEXT,
    updated_at TEXT NOT NULL,
    UNIQUE(server_addr, nick)
);

CREATE INDEX idx_user_sessions_lookup ON user_sessions(server_addr, nick);
CREATE INDEX idx_user_sessions_account ON user_sessions(server_addr, account);
