-- An explicit operator retry starts a new epoch. Automatic retries share it.
CREATE TABLE checkpoints (
    job TEXT NOT NULL REFERENCES jobs(id),
    epoch INTEGER NOT NULL,
    node TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK(attempt >= epoch),
    workflow TEXT NOT NULL,
    version INTEGER NOT NULL,
    artifact TEXT NOT NULL REFERENCES artifacts(id),
    name TEXT NOT NULL,
    variables TEXT NOT NULL CHECK(json_valid(variables)),
    parents TEXT NOT NULL CHECK(json_valid(parents)),
    failure INTEGER NOT NULL CHECK(failure IN (0,1)),
    PRIMARY KEY(job,epoch,node),
    FOREIGN KEY(workflow,version) REFERENCES versions(workflow,version)
);
