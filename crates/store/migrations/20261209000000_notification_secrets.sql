-- Sealed secrets of the notification channels (X3): Telegram bot token, Discord webhook URL, ntfy access token
CREATE TABLE notification_secrets (
  channel     TEXT PRIMARY KEY CHECK (channel IN ('ntfy', 'telegram', 'discord')),
  key_version INTEGER NOT NULL CHECK (key_version >= 1),
  nonce       BLOB NOT NULL CHECK (length(nonce) = 24),
  ciphertext  BLOB NOT NULL CHECK (length(ciphertext) BETWEEN 17 AND 8208),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
