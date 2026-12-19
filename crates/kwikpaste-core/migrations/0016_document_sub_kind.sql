-- 单文件文档记录写 sub_kind='document'，「文档」分组按 sub_kind 索引查询（与 0015 的视频子类型同一套）。
UPDATE clipboard_items
SET sub_kind = 'document'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (lower(content) LIKE '%.pdf' OR lower(content) LIKE '%.doc' OR lower(content) LIKE '%.docx'
       OR lower(content) LIKE '%.docm' OR lower(content) LIKE '%.dot' OR lower(content) LIKE '%.dotx'
       OR lower(content) LIKE '%.xls' OR lower(content) LIKE '%.xlsx' OR lower(content) LIKE '%.xlsm'
       OR lower(content) LIKE '%.xlsb' OR lower(content) LIKE '%.xlt' OR lower(content) LIKE '%.xltx'
       OR lower(content) LIKE '%.ppt' OR lower(content) LIKE '%.pptx' OR lower(content) LIKE '%.pptm'
       OR lower(content) LIKE '%.pot' OR lower(content) LIKE '%.potx' OR lower(content) LIKE '%.pps'
       OR lower(content) LIKE '%.ppsx' OR lower(content) LIKE '%.odt' OR lower(content) LIKE '%.ods'
       OR lower(content) LIKE '%.odp' OR lower(content) LIKE '%.rtf' OR lower(content) LIKE '%.txt'
       OR lower(content) LIKE '%.md' OR lower(content) LIKE '%.markdown' OR lower(content) LIKE '%.csv'
       OR lower(content) LIKE '%.tsv' OR lower(content) LIKE '%.wps' OR lower(content) LIKE '%.et'
       OR lower(content) LIKE '%.dps' OR lower(content) LIKE '%.pages' OR lower(content) LIKE '%.numbers'
       OR lower(content) LIKE '%.key' OR lower(content) LIKE '%.epub');
