-- 单文件视频记录写 sub_kind='video'，「视频」分组按 sub_kind 索引查询（与 0014 的图片子类型同一套）。
UPDATE clipboard_items
SET sub_kind = 'video'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (lower(content) LIKE '%.mp4' OR lower(content) LIKE '%.m4v' OR lower(content) LIKE '%.mov'
       OR lower(content) LIKE '%.mkv' OR lower(content) LIKE '%.avi' OR lower(content) LIKE '%.wmv'
       OR lower(content) LIKE '%.flv' OR lower(content) LIKE '%.f4v' OR lower(content) LIKE '%.webm'
       OR lower(content) LIKE '%.mpg' OR lower(content) LIKE '%.mpeg' OR lower(content) LIKE '%.mpe'
       OR lower(content) LIKE '%.m2v' OR lower(content) LIKE '%.ts' OR lower(content) LIKE '%.mts'
       OR lower(content) LIKE '%.m2ts' OR lower(content) LIKE '%.3gp' OR lower(content) LIKE '%.3g2'
       OR lower(content) LIKE '%.rm' OR lower(content) LIKE '%.rmvb' OR lower(content) LIKE '%.vob'
       OR lower(content) LIKE '%.asf' OR lower(content) LIKE '%.ogv' OR lower(content) LIKE '%.dv'
       OR lower(content) LIKE '%.divx' OR lower(content) LIKE '%.mod');
