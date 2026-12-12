-- A started external command or remote upload may have acted before the
-- worker disappeared. Never automatically repeat an uncommitted dispatch.
CREATE VIEW uncertain_dispatch AS
SELECT s.job,s.attempt,s.node
FROM job_steps s
WHERE s.status='running' AND (s.detail GLOB 'exec.*' OR s.detail GLOB 'upload.*')
AND NOT EXISTS (
 SELECT 1 FROM checkpoints c WHERE c.job=s.job AND c.attempt=s.attempt AND c.node=s.node
);
