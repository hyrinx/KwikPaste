-- 网盘分享链接标为 sub_kind='cloud'，供分组栏「网盘」与内容概览归类；「链接」分组同时包含 url 与 cloud。
-- 判定与 Rust 侧 detect_text_sub_kind 的域名表一致（只认各网盘的分享站点，不含下载 CDN 主机）。
UPDATE clipboard_items
SET sub_kind = 'cloud'
WHERE kind IN ('text', 'html', 'rtf')
  AND (sub_kind IS NULL OR sub_kind = 'url')
  AND (
    lower(coalesce(search_text, content)) LIKE '%pan.baidu.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%yun.baidu.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%pan.quark.cn/%'
    OR lower(coalesce(search_text, content)) LIKE '%drive.uc.cn/%'
    OR lower(coalesce(search_text, content)) LIKE '%123pan.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%123684.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%123865.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%123912.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%123pan.cn/%'
    OR lower(coalesce(search_text, content)) LIKE '%drive.google.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%docs.google.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%alipan.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%aliyundrive.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%cloud.189.cn/%'
    OR lower(coalesce(search_text, content)) LIKE '%pan.xunlei.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%weiyun.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%115.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%caiyun.139.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%lanzou_.com/%'
    OR lower(coalesce(search_text, content)) LIKE '%://lanzou.com/%'
  );
