-- 图片记录与「只复制了一个图片文件」的文件记录统一写 sub_kind='image'，
-- 「图片」分组改为按 sub_kind 索引查询，不再靠 kind + content LIKE 的 OR 条件。
UPDATE clipboard_items
SET sub_kind = 'image'
WHERE kind = 'image' AND sub_kind IS NULL;

UPDATE clipboard_items
SET sub_kind = 'image'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (content LIKE '%.jpg' OR content LIKE '%.jpeg' OR content LIKE '%.png' OR content LIKE '%.webp'
       OR content LIKE '%.avif' OR content LIKE '%.gif' OR content LIKE '%.svg' OR content LIKE '%.bmp'
       OR content LIKE '%.ico' OR content LIKE '%.tif' OR content LIKE '%.tiff' OR content LIKE '%.heic'
       OR content LIKE '%.apng');
