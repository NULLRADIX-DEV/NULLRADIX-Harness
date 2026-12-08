-- Spending limits per local day or month over all runs, one project or one account (X2)
CREATE TABLE budgets (
  id             BLOB PRIMARY KEY CHECK (length(id) = 16),
  project_id     BLOB REFERENCES projects (id) ON DELETE CASCADE,
  account_id     BLOB REFERENCES claude_accounts (id) ON DELETE CASCADE,
  period         TEXT NOT NULL CHECK (period IN ('day', 'month')),
  limit_cents    INTEGER CHECK (limit_cents IS NULL OR limit_cents BETWEEN 1 AND 10000000),
  limit_tokens   INTEGER CHECK (limit_tokens IS NULL OR limit_tokens BETWEEN 1 AND 1000000000000),
  released_until INTEGER,
  created_at     INTEGER NOT NULL,
  updated_at     INTEGER NOT NULL,
  version        INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
  CHECK (project_id IS NULL OR account_id IS NULL),
  CHECK (limit_cents IS NOT NULL OR limit_tokens IS NOT NULL)
) STRICT;

CREATE UNIQUE INDEX ux_budgets_scope ON budgets (ifnull(project_id, x''), ifnull(account_id, x''), period);
CREATE INDEX ix_runs_account_created ON runs (account_id, created_at) WHERE account_id IS NOT NULL;
