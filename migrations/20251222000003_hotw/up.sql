CREATE TABLE hotw_entries (
    server_addr TEXT NOT NULL,
    channel TEXT NOT NULL,
    nick TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (server_addr, channel, nick)
);

CREATE TABLE hotw_state (
    server_addr TEXT NOT NULL,
    channel TEXT NOT NULL,
    current_nick TEXT,
    current_text TEXT,
    last_rotation TEXT NOT NULL,
    PRIMARY KEY (server_addr, channel)
);
