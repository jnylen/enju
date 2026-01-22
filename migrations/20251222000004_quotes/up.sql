CREATE TABLE quotes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server_addr TEXT NOT NULL,
    channel TEXT NOT NULL,
    nick TEXT NOT NULL,
    quote TEXT NOT NULL
);
