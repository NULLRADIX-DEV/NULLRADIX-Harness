-- the normalized git remote URL; folders of one repository land in one project (memory v2)
-- a migration of its own: sqlx applies and records it in one transaction, and adding a column
-- cannot run twice
ALTER TABLE projects ADD COLUMN remote_url TEXT CHECK (length(remote_url) BETWEEN 1 AND 2000);

CREATE INDEX ix_projects_remote_url ON projects (remote_url) WHERE remote_url IS NOT NULL;
