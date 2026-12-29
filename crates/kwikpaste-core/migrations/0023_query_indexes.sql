CREATE INDEX IF NOT EXISTS idx_clipboard_items_updated_at
    ON clipboard_items (updated_at DESC);

DROP INDEX IF EXISTS idx_clipboard_items_content_hash;
CREATE INDEX IF NOT EXISTS idx_clipboard_items_content_hash_created
    ON clipboard_items (content_hash, created_at DESC);
