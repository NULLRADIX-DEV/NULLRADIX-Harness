-- The old run token reference is gone: tokens live sealed in account_secrets (A3)
ALTER TABLE claude_accounts DROP COLUMN token_secret_ref;
