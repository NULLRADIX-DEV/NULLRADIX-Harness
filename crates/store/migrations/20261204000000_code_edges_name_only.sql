-- callers of a method known by its bare name are read by name, not by walking every reference
CREATE INDEX ix_code_edges_name_only ON code_edges (index_id, target_name) WHERE match_mode = 2;
