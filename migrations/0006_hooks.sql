CREATE TABLE hooks (
  id TEXT PRIMARY KEY NOT NULL,
  workflow TEXT NOT NULL REFERENCES workflows(id),
  hash TEXT UNIQUE NOT NULL,
  created INTEGER NOT NULL DEFAULT (unixepoch()),
  expires INTEGER NOT NULL
);
CREATE INDEX hook_workflow ON hooks(workflow);
