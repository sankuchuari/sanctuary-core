-- Sanctuary Core v2.0.0 存储层演进（STORAGE_V2）：
-- 1. moments.content 正文入库，消除 content.txt 双写；
-- 2. 插件命名空间隔离键值表 plugin_kv(plugin_id, key, value, updated_at)；
-- 3. 多插件联合唯一索引 UNIQUE(source, external_id)；
-- 4. moments / diaries FTS5 全文检索虚拟表与自动同步触发器。

ALTER TABLE moments ADD COLUMN content TEXT NOT NULL DEFAULT '';

CREATE TABLE IF NOT EXISTS plugin_kv (
    plugin_id TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (plugin_id, key)
);

DROP INDEX IF EXISTS idx_moments_external_id;
DROP INDEX IF EXISTS idx_diaries_external_id;
DROP INDEX IF EXISTS idx_albums_external_id;

CREATE UNIQUE INDEX IF NOT EXISTS idx_moments_source_external_id
    ON moments(source, external_id) WHERE source != '' AND external_id != '';

CREATE UNIQUE INDEX IF NOT EXISTS idx_diaries_source_external_id
    ON diaries(source, external_id) WHERE source != '' AND external_id != '';

CREATE UNIQUE INDEX IF NOT EXISTS idx_albums_source_external_id
    ON albums(source, external_id) WHERE source != '' AND external_id != '';

CREATE VIRTUAL TABLE IF NOT EXISTS moments_fts USING fts5(
    content,
    content='moments',
    content_rowid='id',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS moments_fts_ai AFTER INSERT ON moments BEGIN
    INSERT INTO moments_fts(rowid, content) VALUES (new.id, new.content);
END;

CREATE TRIGGER IF NOT EXISTS moments_fts_ad AFTER DELETE ON moments BEGIN
    INSERT INTO moments_fts(moments_fts, rowid, content) VALUES('delete', old.id, old.content);
END;

CREATE TRIGGER IF NOT EXISTS moments_fts_au AFTER UPDATE OF content ON moments BEGIN
    INSERT INTO moments_fts(moments_fts, rowid, content) VALUES('delete', old.id, old.content);
    INSERT INTO moments_fts(rowid, content) VALUES (new.id, new.content);
END;

CREATE VIRTUAL TABLE IF NOT EXISTS diaries_fts USING fts5(
    markdown,
    content='diaries',
    content_rowid='id',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS diaries_fts_ai AFTER INSERT ON diaries BEGIN
    INSERT INTO diaries_fts(rowid, markdown) VALUES (new.id, new.markdown);
END;

CREATE TRIGGER IF NOT EXISTS diaries_fts_ad AFTER DELETE ON diaries BEGIN
    INSERT INTO diaries_fts(diaries_fts, rowid, markdown) VALUES('delete', old.id, old.markdown);
END;

CREATE TRIGGER IF NOT EXISTS diaries_fts_au AFTER UPDATE OF markdown ON diaries BEGIN
    INSERT INTO diaries_fts(diaries_fts, rowid, markdown) VALUES('delete', old.id, old.markdown);
    INSERT INTO diaries_fts(rowid, markdown) VALUES (new.id, new.markdown);
END;

INSERT INTO moments_fts(moments_fts) VALUES('rebuild');
INSERT INTO diaries_fts(diaries_fts) VALUES('rebuild');
