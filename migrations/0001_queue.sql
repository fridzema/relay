CREATE TABLE workflows (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    draft TEXT NOT NULL,
    published INTEGER,
    paused INTEGER NOT NULL DEFAULT 0 CHECK(paused IN (0,1))
);
CREATE TABLE versions (
    workflow TEXT NOT NULL REFERENCES workflows(id),
    version INTEGER NOT NULL,
    definition TEXT NOT NULL,
    PRIMARY KEY (workflow,version)
);
CREATE TRIGGER immutable_versions BEFORE UPDATE ON versions BEGIN
    SELECT RAISE(ABORT,'published versions are immutable');
END;
CREATE TABLE artifacts (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    size INTEGER NOT NULL CHECK(size>=0),
    mime TEXT NOT NULL,
    checksum TEXT NOT NULL,
    source TEXT NOT NULL,
    created INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX artifact_time ON artifacts(created DESC);
CREATE TABLE jobs (
    id TEXT PRIMARY KEY NOT NULL,
    workflow TEXT NOT NULL,
    version INTEGER NOT NULL,
    artifact TEXT NOT NULL REFERENCES artifacts(id),
    status TEXT NOT NULL CHECK(status IN ('queued','running','cancelled','completed','failed','retry_scheduled','recovery_required','quarantined')),
    attempt INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    created INTEGER NOT NULL DEFAULT(unixepoch()),
    updated INTEGER NOT NULL DEFAULT(unixepoch()),
    due INTEGER NOT NULL DEFAULT(unixepoch()),
    lease INTEGER NOT NULL DEFAULT 0,
    owner TEXT,
    first_attempt INTEGER NOT NULL DEFAULT 1,
    FOREIGN KEY (workflow,version) REFERENCES versions(workflow,version)
);
CREATE INDEX jobs_time ON jobs(created DESC);
CREATE INDEX jobs_due ON jobs(status,due);
CREATE INDEX jobs_active ON jobs(workflow,status);
CREATE TABLE source_events (
    workflow TEXT NOT NULL REFERENCES workflows(id),
    key TEXT NOT NULL,
    job TEXT NOT NULL REFERENCES jobs(id),
    PRIMARY KEY(workflow,key)
);
CREATE TABLE sources (
    workflow TEXT PRIMARY KEY NOT NULL REFERENCES workflows(id),
    status TEXT NOT NULL,
    updated INTEGER NOT NULL
);
CREATE TABLE job_steps (
    job TEXT NOT NULL REFERENCES jobs(id),
    attempt INTEGER NOT NULL,
    node TEXT NOT NULL,
    status TEXT NOT NULL,
    detail TEXT NOT NULL,
    created INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX steps_job ON job_steps(job);
CREATE TABLE job_events (
    job TEXT NOT NULL REFERENCES jobs(id),
    status TEXT NOT NULL,
    created INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX events_job ON job_events(job);
CREATE TRIGGER enqueue AFTER INSERT ON jobs BEGIN
    INSERT INTO job_events(job,status) VALUES(NEW.id,NEW.status);
END;
CREATE TRIGGER transition AFTER UPDATE OF status ON jobs WHEN NEW.status<>OLD.status BEGIN
    INSERT INTO job_events(job,status) VALUES(NEW.id,NEW.status);
END;
