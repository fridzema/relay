CREATE INDEX artifact_jobs ON jobs(artifact);
CREATE TABLE expired (
 artifact TEXT PRIMARY KEY NOT NULL REFERENCES artifacts(id),
 marked INTEGER NOT NULL DEFAULT(unixepoch()),
 removed INTEGER
);
CREATE INDEX pending_removals ON expired(removed) WHERE removed IS NULL;
CREATE TRIGGER expire_completed BEFORE INSERT ON expired
WHEN NOT EXISTS (SELECT 1 FROM jobs WHERE artifact=NEW.artifact)
OR EXISTS (SELECT 1 FROM jobs WHERE artifact=NEW.artifact AND status!='completed')
BEGIN SELECT RAISE(ABORT,'input still needed'); END;
CREATE TRIGGER no_expired_inputs BEFORE INSERT ON jobs
WHEN EXISTS(SELECT 1 FROM expired WHERE artifact=NEW.artifact)
BEGIN SELECT RAISE(ABORT,'input expired'); END;
CREATE TRIGGER release_capacity AFTER UPDATE OF removed ON expired
WHEN OLD.removed IS NULL AND NEW.removed IS NOT NULL
BEGIN
 UPDATE storage_totals SET bytes=bytes-(SELECT size FROM artifacts WHERE id=NEW.artifact);
END;
CREATE VIEW retained AS SELECT * FROM artifacts WHERE id NOT IN (SELECT artifact FROM expired);
