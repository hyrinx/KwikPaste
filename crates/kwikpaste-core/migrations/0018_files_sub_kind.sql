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

-- 其余单文件按扩展名写入更细的文件分类。

UPDATE clipboard_items
SET sub_kind = 'audio'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (file_types IS NULL OR file_types <> 'd')
  AND (lower(content) LIKE '%.mp3' OR lower(content) LIKE '%.wav' OR lower(content) LIKE '%.flac' OR lower(content) LIKE '%.aac' OR lower(content) LIKE '%.ogg' OR lower(content) LIKE '%.oga' OR lower(content) LIKE '%.m4a' OR lower(content) LIKE '%.wma' OR lower(content) LIKE '%.opus' OR lower(content) LIKE '%.aiff' OR lower(content) LIKE '%.aif' OR lower(content) LIKE '%.alac' OR lower(content) LIKE '%.amr' OR lower(content) LIKE '%.mid' OR lower(content) LIKE '%.midi' OR lower(content) LIKE '%.mka' OR lower(content) LIKE '%.ape' OR lower(content) LIKE '%.ac3' OR lower(content) LIKE '%.dts' OR lower(content) LIKE '%.m4b' OR lower(content) LIKE '%.m4r' OR lower(content) LIKE '%.cda' OR lower(content) LIKE '%.dff' OR lower(content) LIKE '%.dsf' OR lower(content) LIKE '%.pcm');

UPDATE clipboard_items
SET sub_kind = 'archive'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (file_types IS NULL OR file_types <> 'd')
  AND (lower(content) LIKE '%.zip' OR lower(content) LIKE '%.rar' OR lower(content) LIKE '%.7z' OR lower(content) LIKE '%.tar' OR lower(content) LIKE '%.gz' OR lower(content) LIKE '%.tgz' OR lower(content) LIKE '%.bz2' OR lower(content) LIKE '%.tbz2' OR lower(content) LIKE '%.xz' OR lower(content) LIKE '%.txz' OR lower(content) LIKE '%.zst' OR lower(content) LIKE '%.tzst' OR lower(content) LIKE '%.lz' OR lower(content) LIKE '%.lzma' OR lower(content) LIKE '%.cab' OR lower(content) LIKE '%.arj' OR lower(content) LIKE '%.lzh' OR lower(content) LIKE '%.jar' OR lower(content) LIKE '%.war' OR lower(content) LIKE '%.ear' OR lower(content) LIKE '%.iso');

UPDATE clipboard_items
SET sub_kind = 'code'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (file_types IS NULL OR file_types <> 'd')
  AND (lower(content) LIKE '%.rs' OR lower(content) LIKE '%.tsx' OR lower(content) LIKE '%.js' OR lower(content) LIKE '%.jsx' OR lower(content) LIKE '%.mjs' OR lower(content) LIKE '%.cjs' OR lower(content) LIKE '%.json' OR lower(content) LIKE '%.jsonc' OR lower(content) LIKE '%.py' OR lower(content) LIKE '%.pyw' OR lower(content) LIKE '%.java' OR lower(content) LIKE '%.kt' OR lower(content) LIKE '%.kts' OR lower(content) LIKE '%.c' OR lower(content) LIKE '%.h' OR lower(content) LIKE '%.cc' OR lower(content) LIKE '%.cpp' OR lower(content) LIKE '%.cxx' OR lower(content) LIKE '%.hpp' OR lower(content) LIKE '%.hh' OR lower(content) LIKE '%.cs' OR lower(content) LIKE '%.go' OR lower(content) LIKE '%.rb' OR lower(content) LIKE '%.php' OR lower(content) LIKE '%.swift' OR lower(content) LIKE '%.m' OR lower(content) LIKE '%.mm' OR lower(content) LIKE '%.scala' OR lower(content) LIKE '%.lua' OR lower(content) LIKE '%.sh' OR lower(content) LIKE '%.bash' OR lower(content) LIKE '%.zsh' OR lower(content) LIKE '%.fish' OR lower(content) LIKE '%.ps1' OR lower(content) LIKE '%.psm1' OR lower(content) LIKE '%.bat' OR lower(content) LIKE '%.cmd' OR lower(content) LIKE '%.html' OR lower(content) LIKE '%.htm' OR lower(content) LIKE '%.css' OR lower(content) LIKE '%.scss' OR lower(content) LIKE '%.sass' OR lower(content) LIKE '%.less' OR lower(content) LIKE '%.xml' OR lower(content) LIKE '%.yaml' OR lower(content) LIKE '%.yml' OR lower(content) LIKE '%.toml' OR lower(content) LIKE '%.ini' OR lower(content) LIKE '%.cfg' OR lower(content) LIKE '%.conf' OR lower(content) LIKE '%.sql' OR lower(content) LIKE '%.vue' OR lower(content) LIKE '%.svelte' OR lower(content) LIKE '%.dart' OR lower(content) LIKE '%.r' OR lower(content) LIKE '%.pl' OR lower(content) LIKE '%.ex' OR lower(content) LIKE '%.exs' OR lower(content) LIKE '%.erl' OR lower(content) LIKE '%.clj' OR lower(content) LIKE '%.groovy' OR lower(content) LIKE '%.zig');

UPDATE clipboard_items
SET sub_kind = 'executable'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (file_types IS NULL OR file_types <> 'd')
  AND (lower(content) LIKE '%.exe' OR lower(content) LIKE '%.msi' OR lower(content) LIKE '%.msix' OR lower(content) LIKE '%.appx' OR lower(content) LIKE '%.app' OR lower(content) LIKE '%.dmg' OR lower(content) LIKE '%.pkg' OR lower(content) LIKE '%.deb' OR lower(content) LIKE '%.rpm' OR lower(content) LIKE '%.apk' OR lower(content) LIKE '%.ipa' OR lower(content) LIKE '%.appimage' OR lower(content) LIKE '%.com' OR lower(content) LIKE '%.lnk' OR lower(content) LIKE '%.scr' OR lower(content) LIKE '%.bin' OR lower(content) LIKE '%.elf' OR lower(content) LIKE '%.run');

UPDATE clipboard_items
SET sub_kind = 'font'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (file_types IS NULL OR file_types <> 'd')
  AND (lower(content) LIKE '%.ttf' OR lower(content) LIKE '%.otf' OR lower(content) LIKE '%.ttc' OR lower(content) LIKE '%.otc' OR lower(content) LIKE '%.woff' OR lower(content) LIKE '%.woff2' OR lower(content) LIKE '%.eot' OR lower(content) LIKE '%.fon' OR lower(content) LIKE '%.fnt');

UPDATE clipboard_items
SET sub_kind = 'design'
WHERE kind = 'files'
  AND sub_kind IS NULL
  AND instr(content, char(10)) = 0
  AND (file_types IS NULL OR file_types <> 'd')
  AND (lower(content) LIKE '%.psd' OR lower(content) LIKE '%.psb' OR lower(content) LIKE '%.ai' OR lower(content) LIKE '%.eps' OR lower(content) LIKE '%.sketch' OR lower(content) LIKE '%.fig' OR lower(content) LIKE '%.xd' OR lower(content) LIKE '%.indd' OR lower(content) LIKE '%.indt' OR lower(content) LIKE '%.cdr' OR lower(content) LIKE '%.afdesign' OR lower(content) LIKE '%.afphoto' OR lower(content) LIKE '%.afpub' OR lower(content) LIKE '%.blend' OR lower(content) LIKE '%.fbx' OR lower(content) LIKE '%.stl');
