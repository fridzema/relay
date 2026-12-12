ALTER TABLE users ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1));
ALTER TABLE users ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
CREATE INDEX session_user ON sessions(username);
CREATE TRIGGER revoke_on_account_change AFTER UPDATE OF enabled,password,role ON users
BEGIN
  DELETE FROM sessions WHERE username=NEW.username;
  UPDATE users SET revision=OLD.revision+1 WHERE username=NEW.username;
END;
