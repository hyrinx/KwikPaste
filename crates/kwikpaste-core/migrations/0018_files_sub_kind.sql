-- 多文件记录与单目录记录分别写 sub_kind='files' / 'directory'；其他单文件保持为空。
-- 图片 / 视频 / 文档记录已在 0014–0016 写入对应子类型；图片记录若仍为空也一并补齐。
UPDATE clipboard_items
SET sub_kind = 'image'
WHERE kind = 'image' AND sub_kind IS NULL;

UPDATE clipboard_items
SET sub_kind = 'files'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) > 0;

UPDATE clipboard_items
SET sub_kind = 'directory'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND file_types = 'd';
