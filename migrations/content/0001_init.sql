-- Sanctuary Core 内容库基础表结构（zone_content.db，对齐 v1.3.0 基线）

CREATE TABLE IF NOT EXISTS moments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts_dir TEXT NOT NULL,
    txt_url TEXT NOT NULL,
    images_json TEXT NOT NULL DEFAULT '[]',
    likes INTEGER NOT NULL DEFAULT 0,
    comments_json_url TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER,
    source TEXT NOT NULL DEFAULT '',
    external_id TEXT NOT NULL DEFAULT '',
    quoted_json TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS diaries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    markdown TEXT NOT NULL DEFAULT '',
    ts_dir TEXT NOT NULL,
    md_url TEXT NOT NULL,
    likes INTEGER NOT NULL DEFAULT 0,
    comments_json_url TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL DEFAULT '',
    external_id TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS albums (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    album_name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    ts_dir TEXT NOT NULL,
    album_url TEXT NOT NULL,
    image_count INTEGER NOT NULL DEFAULT 0,
    images_json TEXT NOT NULL DEFAULT '[]',
    photo_meta_json TEXT NOT NULL DEFAULT '{}',
    likes INTEGER NOT NULL DEFAULT 0,
    comments_json_url TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_upload_at INTEGER NOT NULL DEFAULT 0,
    deleted_at INTEGER,
    source TEXT NOT NULL DEFAULT '',
    external_id TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS comments (
    comment_uid TEXT PRIMARY KEY,
    target_type TEXT NOT NULL,
    target_id INTEGER NOT NULL,
    user_id TEXT NOT NULL DEFAULT '',
    username TEXT NOT NULL,
    avatar_url TEXT NOT NULL DEFAULT '',
    content TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    parent_id TEXT,
    reply_to TEXT
);

CREATE TABLE IF NOT EXISTS activities (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    target_type TEXT NOT NULL,
    target_id INTEGER NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    summary TEXT NOT NULL DEFAULT '',
    images_json TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL,
    updated_at INTEGER,
    views INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS likes (
    user_id TEXT NOT NULL,
    username TEXT NOT NULL DEFAULT '',
    target_type TEXT NOT NULL,
    target_id INTEGER NOT NULL,
    PRIMARY KEY (user_id, target_type, target_id)
);

CREATE TABLE IF NOT EXISTS sync_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS ama_questions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id TEXT NOT NULL DEFAULT '',
    question TEXT NOT NULL,
    answer TEXT NOT NULL DEFAULT '',
    card_style TEXT NOT NULL DEFAULT 'default',
    avatar_bg TEXT NOT NULL DEFAULT '#7C6FE6',
    views INTEGER NOT NULL DEFAULT 0,
    likes INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    answered_at INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_comments_target ON comments(target_type, target_id);
CREATE INDEX IF NOT EXISTS idx_activities_target ON activities(target_type, target_id);
CREATE INDEX IF NOT EXISTS idx_comments_user_id ON comments(user_id);
