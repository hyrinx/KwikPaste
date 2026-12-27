-- 归并组显示来源已统一固定在 app_group_identity：把旧版 app_group_display 里仍有效的手动选择并入，
-- 再删除旧表。某项手动指定的成员已不在组内时保留组内已有固定来源，没有则回退到自动代表。
INSERT INTO app_group_identity (group_id, name_source_id, icon_source_id, created_at, updated_at)
SELECT
    d.group_id,
    COALESCE(
        (
            SELECT a.id
            FROM clipboard_apps a
            WHERE a.id = d.name_source_id
              AND (CASE WHEN a.canonical_id = '' THEN a.id ELSE a.canonical_id END) = d.group_id
        ),
        (
            SELECT a.id
            FROM clipboard_apps a
            WHERE a.id = p.name_source_id
              AND (CASE WHEN a.canonical_id = '' THEN a.id ELSE a.canonical_id END) = d.group_id
        ),
        (
            SELECT a.id
            FROM clipboard_apps a
            WHERE (CASE WHEN a.canonical_id = '' THEN a.id ELSE a.canonical_id END) = d.group_id
            ORDER BY length(a.name), (a.icon_file IS NULL), a.id
            LIMIT 1
        )
    ),
    COALESCE(
        (
            SELECT a.id
            FROM clipboard_apps a
            WHERE a.id = d.icon_source_id
              AND (CASE WHEN a.canonical_id = '' THEN a.id ELSE a.canonical_id END) = d.group_id
        ),
        (
            SELECT a.id
            FROM clipboard_apps a
            WHERE a.id = p.icon_source_id
              AND (CASE WHEN a.canonical_id = '' THEN a.id ELSE a.canonical_id END) = d.group_id
        ),
        (
            SELECT a.id
            FROM clipboard_apps a
            WHERE (CASE WHEN a.canonical_id = '' THEN a.id ELSE a.canonical_id END) = d.group_id
            ORDER BY length(a.name), (a.icon_file IS NULL), a.id
            LIMIT 1
        )
    ),
    COALESCE(p.created_at, d.created_at, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
FROM app_group_display d
LEFT JOIN app_group_identity p ON p.group_id = d.group_id
WHERE EXISTS (
    SELECT 1
    FROM clipboard_apps a
    WHERE (CASE WHEN a.canonical_id = '' THEN a.id ELSE a.canonical_id END) = d.group_id
)
ON CONFLICT(group_id) DO UPDATE SET
    name_source_id = excluded.name_source_id,
    icon_source_id = excluded.icon_source_id,
    updated_at = excluded.updated_at;

DROP TABLE app_group_display;
