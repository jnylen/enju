CREATE TABLE seen_users (
    server_addr TEXT NOT NULL,
    channel TEXT NOT NULL,
    nick TEXT NOT NULL,
    message TEXT NOT NULL,
    time TEXT NOT NULL,
    PRIMARY KEY (server_addr, channel, nick)
);
