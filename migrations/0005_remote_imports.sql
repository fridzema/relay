CREATE TABLE remote_imports (
    folder TEXT NOT NULL,
    name TEXT NOT NULL,
    signature TEXT NOT NULL,
    checksum TEXT NOT NULL,
    created INTEGER NOT NULL DEFAULT(unixepoch()),
    PRIMARY KEY (folder,name)
);
CREATE TABLE remote_checks (
    folder TEXT PRIMARY KEY NOT NULL,
    healthy INTEGER NOT NULL,
    updated INTEGER NOT NULL DEFAULT(unixepoch())
);
