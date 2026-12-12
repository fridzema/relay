-- Maintain the quota projection in the same transaction as the objects.
-- A full scan under the SQLite writer lock penalizes every new submission.
CREATE TABLE storage_totals (
    id INTEGER PRIMARY KEY CHECK(id=1),
    bytes INTEGER NOT NULL CHECK(bytes>=0)
);
INSERT INTO storage_totals SELECT 1,coalesce(sum(size),0) FROM artifacts;
CREATE TRIGGER storage_add AFTER INSERT ON artifacts BEGIN
    UPDATE storage_totals SET bytes=bytes+NEW.size;
END;
CREATE TRIGGER storage_remove AFTER DELETE ON artifacts BEGIN
    UPDATE storage_totals SET bytes=bytes-OLD.size;
END;
CREATE TRIGGER immutable_artifact BEFORE UPDATE ON artifacts BEGIN
    SELECT RAISE(ABORT,'registered inputs are immutable');
END;
