-- Provider of each account, and sealed secrets kept in the database (A3)
ALTER TABLE claude_accounts ADD COLUMN kind TEXT NOT NULL DEFAULT 'claude'
  CHECK (kind IN ('claude', 'codex', 'openrouter'));

-- One row, written on first secret use; the data key itself never enters the database
CREATE TABLE secret_vault (
  id           INTEGER PRIMARY KEY CHECK (id = 1),
  vault_id     BLOB NOT NULL CHECK (length(vault_id) = 16),
  key_version  INTEGER NOT NULL CHECK (key_version >= 1),
  canary_nonce BLOB NOT NULL CHECK (length(canary_nonce) = 24),
  canary       BLOB NOT NULL CHECK (length(canary) BETWEEN 17 AND 64),
  created_at   INTEGER NOT NULL
) STRICT;

CREATE TABLE account_secrets (
  account_id  BLOB NOT NULL REFERENCES claude_accounts (id) ON DELETE CASCADE,
  purpose     TEXT NOT NULL CHECK (purpose IN ('run-token', 'api-key', 'oauth-credentials')),
  key_version INTEGER NOT NULL CHECK (key_version >= 1),
  nonce       BLOB NOT NULL CHECK (length(nonce) = 24),
  ciphertext  BLOB NOT NULL CHECK (length(ciphertext) BETWEEN 17 AND 8208),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  PRIMARY KEY (account_id, purpose)
) STRICT, WITHOUT ROWID;
