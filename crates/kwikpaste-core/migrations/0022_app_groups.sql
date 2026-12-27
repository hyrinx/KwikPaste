-- 来源归并组改为独立实体：每个组有自己的 id、成组时固定的显示名称与图标快照，
-- 成员通过 clipboard_apps.group_id 指向组。旧模型以 canonical_id 指向代表成员并借其 id 作组键，
-- 固定显示来源存在 app_group_identity；这里把旧组迁成组行并快照解析后的名称与图标，再移除旧结构。
CREATE TABLE clipboard_app_groups (
    id         TEXT    NOT NULL PRIMARY KEY,
    name       TEXT    NOT NULL,
    icon_file  TEXT,
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

ALTER TABLE clipboard_apps ADD COLUMN group_id TEXT NOT NULL DEFAULT '';

-- 暂存旧组键（代表成员 id），用于和旧固定来源表配对，并为每个旧组生成独立的新组 id。
CREATE TABLE _app_group_migration (
    legacy_key TEXT NOT NULL PRIMARY KEY,
    new_id     TEXT NOT NULL
);

INSERT INTO _app_group_migration (legacy_key, new_id)
SELECT legacy_key, lower(hex(randomblob(16)))
FROM (
    SELECT DISTINCT CASE WHEN canonical_id = '' THEN id ELSE canonical_id END AS legacy_key
    FROM clipboard_apps
    UNION
    SELECT DISTINCT group_id FROM app_group_identity
);

UPDATE clipboard_apps
SET group_id = CASE WHEN canonical_id = '' THEN id ELSE canonical_id END;

INSERT INTO clipboard_app_groups (id, name, icon_file, created_at, updated_at)
SELECT
    m.new_id,
    COALESCE(
        (
            SELECT CASE WHEN a.name = '' THEN a.id ELSE a.name END
            FROM clipboard_apps a
            WHERE a.id = COALESCE(
                (
                    SELECT i.name_source_id
                    FROM app_group_identity i
                    WHERE i.group_id = m.legacy_key
                      AND EXISTS (
                          SELECT 1 FROM clipboard_apps member
                          WHERE member.id = i.name_source_id
                            AND member.group_id = m.legacy_key
                      )
                ),
                (
                    SELECT auto.id
                    FROM clipboard_apps auto
                    WHERE auto.group_id = m.legacy_key
                    ORDER BY length(auto.name), (auto.icon_file IS NULL), auto.id
                    LIMIT 1
                )
            )
        ),
        m.legacy_key
    ),
    COALESCE(
        (
            SELECT a.icon_file
            FROM clipboard_apps a
            WHERE a.group_id = m.legacy_key
              AND a.id = COALESCE(
                  (
                      SELECT i.icon_source_id
                      FROM app_group_identity i
                      WHERE i.group_id = m.legacy_key
                        AND EXISTS (
                            SELECT 1 FROM clipboard_apps member
                            WHERE member.id = i.icon_source_id
                              AND member.group_id = m.legacy_key
                        )
                  ),
                  (
                      SELECT auto.id
                      FROM clipboard_apps auto
                      WHERE auto.group_id = m.legacy_key
                      ORDER BY length(auto.name), (auto.icon_file IS NULL), auto.id
                      LIMIT 1
                  )
              )
        ),
        (
            SELECT fallback.icon_file
            FROM clipboard_apps fallback
            WHERE fallback.group_id = m.legacy_key
              AND fallback.icon_file IS NOT NULL
            ORDER BY fallback.name COLLATE NOCASE, fallback.id
            LIMIT 1
        )
    ),
    strftime('%Y-%m-%dT%H:%M:%SZ', 'now'),
    strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
FROM _app_group_migration m;

UPDATE clipboard_apps
SET group_id = (
    SELECT m.new_id FROM _app_group_migration m WHERE m.legacy_key = clipboard_apps.group_id
);

DROP TABLE _app_group_migration;
DROP TABLE app_group_identity;
ALTER TABLE clipboard_apps DROP COLUMN canonical_id;

CREATE INDEX idx_clipboard_apps_group_id ON clipboard_apps(group_id);
