-- 归并组首次出现时固定自动显示来源：
-- name_source_id / icon_source_id 记录组形成时选定的成员，后续新成员加入不改变已固定的显示；
-- 只有已固定的成员离开组后，下一次读取才按当前成员重新选择并写回。
CREATE TABLE app_group_identity (
    group_id       TEXT NOT NULL PRIMARY KEY,
    name_source_id TEXT NOT NULL,
    icon_source_id TEXT NOT NULL,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
