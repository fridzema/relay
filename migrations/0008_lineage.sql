CREATE TABLE outputs(
 artifact TEXT PRIMARY KEY NOT NULL REFERENCES artifacts(id),
 job TEXT NOT NULL REFERENCES jobs(id),
 attempt INTEGER NOT NULL,
 node TEXT NOT NULL,
 UNIQUE(job,attempt,node)
);
CREATE TABLE artifact_relations(
 child TEXT NOT NULL REFERENCES outputs(artifact),
 parent TEXT NOT NULL REFERENCES artifacts(id),
 PRIMARY KEY(child,parent),
 CHECK(child<>parent)
);
CREATE INDEX parent_outputs ON artifact_relations(parent);
CREATE VIEW artifact_usage AS
 SELECT artifact,id AS job FROM jobs UNION ALL SELECT artifact,job FROM outputs;
DROP TRIGGER expire_completed;
CREATE TRIGGER expire_completed BEFORE INSERT ON expired
WHEN NOT EXISTS (SELECT 1 FROM artifact_usage WHERE artifact=NEW.artifact)
OR EXISTS (SELECT 1 FROM artifact_usage u JOIN jobs j ON u.job=j.id
 WHERE u.artifact=NEW.artifact AND j.status!='completed')
BEGIN SELECT RAISE(ABORT,'artifact still needed'); END;
