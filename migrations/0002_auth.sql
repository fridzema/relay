CREATE TABLE users(username TEXT PRIMARY KEY,password TEXT NOT NULL,role TEXT NOT NULL CHECK(role IN ('admin','viewer')));
CREATE TABLE sessions(hash TEXT PRIMARY KEY,username TEXT NOT NULL REFERENCES users ON DELETE CASCADE,expires INTEGER NOT NULL);
CREATE INDEX session_expiry ON sessions(expires);
CREATE TABLE audit(username TEXT NOT NULL,action TEXT NOT NULL,created INTEGER NOT NULL DEFAULT(unixepoch()));
