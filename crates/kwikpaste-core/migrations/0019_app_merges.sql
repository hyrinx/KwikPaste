-- 来源归并：
-- 1) clipboard_apps.canonical_id 存该来源所属归并组的代表 id；用户手动拖入/拆出、整组合并只改这一列，不改历史记录。
-- 2) 先清空 canonical_id，让启动时 backfill_app_canonical_ids 按「同一平台内归一化同名即并」一次性重算。
-- 3) app_group_display 存用户为归并组手动指定的显示名称 / 显示图标来源，未指定时按组内成员自动选择。
ALTER TABLE clipboard_apps ADD COLUMN canonical_id TEXT NOT NULL DEFAULT '';
UPDATE clipboard_apps SET canonical_id = '';

CREATE TABLE app_group_display (
    group_id       TEXT NOT NULL PRIMARY KEY,
    name_source_id TEXT,
    icon_source_id TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
