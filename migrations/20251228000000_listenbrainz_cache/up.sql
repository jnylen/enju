CREATE TABLE listenbrainz_cache (
    server TEXT NOT NULL,
    nick TEXT NOT NULL,
    listenbrainz_user TEXT NOT NULL,
    PRIMARY KEY (server, nick)
);