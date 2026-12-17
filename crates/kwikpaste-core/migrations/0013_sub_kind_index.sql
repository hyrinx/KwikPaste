-- 语义子类型（链接 / 邮箱 / 颜色 / 路径）现在是跨 kind 的过滤维度：
-- 分类查询按 sub_kind 等值过滤，再按列表顺序排序。列顺序沿用 0007 的列表索引前缀。
CREATE INDEX IF NOT EXISTS idx_clipboard_items_sub_kind_pinned_updated_manual
    ON clipboard_items (sub_kind, is_pinned DESC, pin_order DESC, updated_at DESC, created_at DESC);
