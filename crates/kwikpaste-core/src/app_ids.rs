//! 来源应用 id 的比较与归并。Windows 的应用 id 是 exe 原样路径：商店应用装在带版本号的包目录里
//! （`WindowsApps\Claude_2.19675.1.0_x64__pzs8sxrjxfjjc\app\claude.exe`），Squirrel 安装的应用
//! 在 `app-1.2.3\` 下，每次升级都会多出一个应用 id。
//!
//! 已保存的 `source_app_id` 是发布过的数据契约，原样保留；归属一次确定后落在
//! `clipboard_apps.group_id`（见 [`AppCanonical`]），读取时不再重算归并。
//! 路径族键用于新版本继承归属、以及尚不在 `clipboard_apps` 里的 id 兜底；
//! 「平台 + 归一化名称 + 图标」用于首次入库时给换目录/换盘符的同一程序找到已有归属。

use std::collections::{HashMap, HashSet};

use crate::db::models::{ClipboardApp, Platform};

/// 来源应用的路径族键：商店包目录、Squirrel 的 `app-<版本>`、以及 64 位十六进制目录段
/// （如 `AppRuntime\<hash>\`）换成不含版本/哈希的形式，其余不区分大小写原样比较。
pub fn app_family_key(app_id: &str) -> String {
    let lower = app_id.to_lowercase();
    let mut previous = "";
    let segments: Vec<String> = lower
        .split('\\')
        .map(|segment| {
            let parts: Vec<&str> = segment.split('_').collect();
            let family = match parts.as_slice() {
                // 包全名是 名称_版本_架构_资源 id_发布者 id，去掉中间三段就是包系列名。
                [name, _, _, _, publisher] if previous == "windowsapps" => {
                    format!("{name}_{publisher}")
                }
                _ if is_hex_directory(segment) => "*".to_owned(),
                _ if segment.strip_prefix("app-").is_some_and(|version| {
                    version.contains('.') && version.chars().all(|c| c.is_ascii_digit() || c == '.')
                }) =>
                {
                    "app-*".to_owned()
                }
                _ => segment.to_owned(),
            };
            previous = segment;
            family
        })
        .collect();
    segments.join("\\")
}

/// 64 位小写十六进制目录段：内容寻址的构建/运行时目录（例如 `AppRuntime\<sha256>\`）。
fn is_hex_directory(segment: &str) -> bool {
    segment.len() == 64
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 归一化应用名：去首尾空白、转 Unicode 小写、把连续空白折叠成一个半角空格，
/// 再剥掉名称末尾用分隔符隔开的版本号与平台/架构后缀（`BongoCat-1.16.2-windows-x64` → `bongocat`）。
/// 括号、`(x86)`、扩展名与任意数字都不折叠：名称已有图标作第二重判据，过度折叠会扩大误并面。
pub fn normalize_app_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut pending_space = false;

    for ch in name.trim().chars().flat_map(char::to_lowercase) {
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(ch);
    }

    strip_name_suffixes(out)
}

/// 名称尾部可剥离的平台/架构标识（均按小写比较）。
const PLATFORM_TOKENS: &[&str] = &[
    "windows",
    "win",
    "win32",
    "win64",
    "x64",
    "x86",
    "x86_64",
    "x86-64",
    "amd64",
    "arm64",
    "aarch64",
    "macos",
    "macosx",
    "osx",
    "mac",
    "universal",
    "linux",
];

/// 反复剥掉末尾由 `-`、`_` 或空格隔开的版本号/平台/架构 token；全部剥空时保留原值。
fn strip_name_suffixes(mut base: String) -> String {
    loop {
        let trimmed = base.trim_end_matches([' ', '-', '_']);
        if trimmed.len() != base.len() {
            if trimmed.is_empty() {
                break;
            }
            base = trimmed.to_owned();
            continue;
        }

        let Some((prefix, token)) = split_last_token(&base) else {
            break;
        };
        if !PLATFORM_TOKENS.contains(&token) && !is_version_token(token) {
            break;
        }

        let prefix = prefix.trim_end_matches([' ', '-', '_']);
        if prefix.is_empty() {
            break;
        }
        base = prefix.to_owned();
    }

    base
}

/// 取名称最后一个分隔 token；`x86_64` / `x86-64` 这类自带分隔符的架构标识整体作为一个 token。
fn split_last_token(value: &str) -> Option<(&str, &str)> {
    for (suffix, token) in [
        ("-x86_64", "x86_64"),
        ("_x86_64", "x86_64"),
        (" x86_64", "x86_64"),
        ("-x86-64", "x86-64"),
        ("_x86-64", "x86-64"),
        (" x86-64", "x86-64"),
    ] {
        if let Some(prefix) = value.strip_suffix(suffix) {
            return Some((prefix, token));
        }
    }
    value.rsplit_once([' ', '-', '_'])
}

/// 版本号 token：至少两段纯数字（`1.2`、`v1.2.3`、`1.2.3.4`），或带 `v` 前缀的单个整数（`v2`）。
/// 不带 `v` 的单段数字保留（`Foo-2024` 可能是名称的一部分）。
fn is_version_token(token: &str) -> bool {
    let prefixed = token.strip_prefix('v');
    let rest = prefixed.unwrap_or(token);
    let mut parts = rest.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    if first.is_empty() || !first.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }

    let mut count = 1;
    for part in parts {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        count += 1;
    }

    count >= 2 || prefixed.is_some()
}

/// 名称匹配键：平台 + 归一化名称；名称为空返回 `None`。是否归并还须图标一致，见 [`group_for_new_app`]。
pub fn app_name_key(platform: Platform, name: &str) -> Option<String> {
    let name = normalize_app_name(name);
    if name.is_empty() {
        return None;
    }
    let platform = match platform {
        Platform::Macos => "macos",
        Platform::Windows => "windows",
    };
    Some(format!("{platform}|{name}"))
}

/// 已登记 id → 所属组 id 的快照；未登记的 id 先按路径族找已有归属，再退化为路径族键。
#[derive(Clone, Debug, Default)]
pub struct AppCanonical {
    map: HashMap<String, String>,
    families: HashMap<String, String>,
}

impl AppCanonical {
    /// 从应用表构建归属快照。
    pub fn from_apps<'a>(apps: impl IntoIterator<Item = &'a ClipboardApp>) -> Self {
        let apps = apps.into_iter();
        let (lower, _) = apps.size_hint();
        let mut map = HashMap::with_capacity(lower * 2);
        let mut families = HashMap::with_capacity(lower);
        for app in apps {
            // 尚未入库的应用（group_id 为空）不进入映射，由调用方按路径族兜底。
            if app.group_id.is_empty() {
                continue;
            }
            let group = app.group_id.clone();
            map.insert(app.id.clone(), group.clone());
            map.entry(group.clone()).or_insert(group.clone());
            families.insert(app_family_key(&app.id), group);
        }
        Self { map, families }
    }

    /// 某个 id 的归属组键；未登记的 id 先按路径族继承归属，再退化为路径族键。
    pub fn key(&self, id: &str) -> String {
        if let Some(group) = self.map.get(id) {
            return group.clone();
        }
        let family = app_family_key(id);
        self.families.get(&family).cloned().unwrap_or(family)
    }
}

/// 两个 id 是不是同一个应用（可能是不同的安装版本）。
pub fn same_app(left: &str, right: &str) -> bool {
    same_app_with(&AppCanonical::default(), left, right)
}

/// 按归属快照判断两个 id 是不是同一个应用。
pub fn same_app_with(canonical: &AppCanonical, left: &str, right: &str) -> bool {
    canonical.key(left) == canonical.key(right)
}

/// `app_ids` 里有没有 `app_id` 这个应用（任一安装版本）的 id。
pub fn contains_app(app_ids: &[String], app_id: &str) -> bool {
    contains_app_with(&AppCanonical::default(), app_ids, app_id)
}

/// 按归属快照判断 `app_ids` 里有没有 `app_id` 这个应用。
pub fn contains_app_with(canonical: &AppCanonical, app_ids: &[String], app_id: &str) -> bool {
    let key = canonical.key(app_id);
    app_ids.iter().any(|id| canonical.key(id) == key)
}

/// 列表里有几个不同的应用；同一应用的多个版本算一个。
pub fn count_apps<'a>(app_ids: impl IntoIterator<Item = &'a str>) -> usize {
    count_apps_with(&AppCanonical::default(), app_ids)
}

/// 按归属快照统计列表里有几个不同的应用。
pub fn count_apps_with<'a>(
    canonical: &AppCanonical,
    app_ids: impl IntoIterator<Item = &'a str>,
) -> usize {
    app_ids
        .into_iter()
        .map(|id| canonical.key(id))
        .collect::<HashSet<_>>()
        .len()
}

/// 在列表里勾选或取消一个应用。勾选时列表里还没有这个应用的任何版本才追加 `app_id`；
/// 取消时去掉它的全部版本，否则留下的旧版本 id 仍会命中。其余 id 原样保留。
pub fn set_app_listed(app_ids: &mut Vec<String>, app_id: &str, listed: bool) {
    set_app_listed_with(&AppCanonical::default(), app_ids, app_id, listed);
}

/// 按归属快照在列表里勾选或取消一个应用。
pub fn set_app_listed_with(
    canonical: &AppCanonical,
    app_ids: &mut Vec<String>,
    app_id: &str,
    listed: bool,
) {
    let key = canonical.key(app_id);
    if !listed {
        app_ids.retain(|id| canonical.key(id) != key);
        return;
    }
    if !app_ids.iter().any(|id| canonical.key(id) == key) {
        app_ids.push(app_id.to_owned());
    }
}

/// 把同归属组里其他 id 补进只接受 id 列表的接口（例如原生暂停应用列表）。
pub fn expand_ids(canonical: &AppCanonical, ids: &[String]) -> Vec<String> {
    let mut out = ids.to_vec();
    let keys: HashSet<String> = ids.iter().map(|id| canonical.key(id)).collect();
    for (id, group) in &canonical.map {
        if keys.contains(group) && !out.iter().any(|existing| existing.eq_ignore_ascii_case(id)) {
            out.push(id.clone());
        }
    }
    out
}

/// 新来源首次入库时继承的已有组 id：同路径族，或同「平台 + 归一化名称 + 图标」的已有成员；
/// 都没有则返回 `None`，由调用方为它新建组。
pub fn group_for_new_app(app: &ClipboardApp, existing: &[ClipboardApp]) -> Option<String> {
    let family = app_family_key(&app.id);
    if let Some(found) = existing
        .iter()
        .find(|other| !other.group_id.is_empty() && app_family_key(&other.id) == family)
    {
        return Some(found.group_id.clone());
    }
    let key = app_name_key(app.platform, &app.name)?;
    existing
        .iter()
        .find(|other| {
            !other.group_id.is_empty()
                && app_name_key(other.platform, &other.name).as_deref() == Some(key.as_str())
                && app.icon_file.is_some()
                && other.icon_file == app.icon_file
        })
        .map(|other| other.group_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE_OLD: &str =
        r"C:\Program Files\WindowsApps\Claude_2.19675.0.0_x64__pzs8sxrjxfjjc\app\claude.exe";
    const CLAUDE_NEW: &str =
        r"C:\Program Files\WindowsApps\Claude_2.19675.1.0_x64__pzs8sxrjxfjjc\app\claude.exe";
    const CODEX: &str = r"C:\Program Files\WindowsApps\OpenAI.Codex_26.930.3930.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe";
    const DISCORD_OLD: &str = r"C:\Users\a\AppData\Local\Discord\app-1.0.9163\Discord.exe";
    const DISCORD_NEW: &str = r"C:\Users\a\AppData\Local\Discord\app-1.0.9170\discord.exe";

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn app(id: &str, name: &str, icon: Option<&str>) -> ClipboardApp {
        app_on_platform(Platform::Windows, id, name, icon)
    }

    fn app_on_platform(
        platform: Platform,
        id: &str,
        name: &str,
        icon: Option<&str>,
    ) -> ClipboardApp {
        ClipboardApp {
            id: id.to_owned(),
            name: name.to_owned(),
            icon_file: icon.map(str::to_owned),
            group_id: id.to_owned(),
            platform,
            created_at: chrono::DateTime::UNIX_EPOCH,
            updated_at: chrono::DateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn app_family_key_drops_install_versions() {
        assert_eq!(app_family_key(CLAUDE_OLD), app_family_key(CLAUDE_NEW));
        assert_eq!(app_family_key(DISCORD_OLD), app_family_key(DISCORD_NEW));
        assert_eq!(
            app_family_key(
                r"E:\便携\Pulse\AppRuntime\979f36e8553849597e84284616b77c8488ec7b00dfb49a5c6724802e3dca6bbe\pulse.exe"
            ),
            app_family_key(
                r"E:\便携\Pulse\AppRuntime\b63c70685657be62e191f8b69ab6913dca75bd2b5f305b586ee14fc21f9e5f35\pulse.exe"
            )
        );
        assert_ne!(
            app_family_key(CLAUDE_NEW),
            app_family_key(r"C:\Users\a\.local\bin\claude.exe")
        );
        assert_ne!(app_family_key(CLAUDE_NEW), app_family_key(CODEX));
        assert_eq!(
            app_family_key(r"C:\Tools\App-Store\run.exe"),
            r"c:\tools\app-store\run.exe"
        );
        assert_eq!(app_family_key("com.apple.Safari"), "com.apple.safari");
    }

    #[test]
    fn stored_ids_match_later_versions_of_the_same_app() {
        let listed = ids(&[CLAUDE_OLD, DISCORD_OLD]);

        assert!(contains_app(&listed, CLAUDE_NEW));
        assert!(contains_app(&listed, DISCORD_NEW));
        assert!(contains_app(&listed, &CLAUDE_OLD.to_uppercase()));
        assert!(!contains_app(&listed, CODEX));
        assert!(!contains_app(&listed, r"C:\Users\a\.local\bin\claude.exe"));
        assert!(!contains_app(&[], CLAUDE_NEW));
    }

    #[test]
    fn versions_of_one_app_count_once() {
        assert_eq!(
            count_apps([CLAUDE_OLD, CLAUDE_NEW, CODEX, DISCORD_OLD, DISCORD_NEW]),
            3
        );
        assert_eq!(count_apps([]), 0);
    }

    #[test]
    fn checking_an_app_keeps_stored_ids_and_adds_none_for_a_listed_family() {
        let mut listed = ids(&[CLAUDE_OLD, "com.apple.Passwords"]);

        set_app_listed(&mut listed, CLAUDE_NEW, true);
        assert_eq!(listed, ids(&[CLAUDE_OLD, "com.apple.Passwords"]));

        set_app_listed(&mut listed, CODEX, true);
        assert_eq!(listed, ids(&[CLAUDE_OLD, "com.apple.Passwords", CODEX]));
    }

    #[test]
    fn unchecking_an_app_removes_every_version() {
        let mut listed = ids(&[CLAUDE_OLD, CODEX, CLAUDE_NEW]);

        set_app_listed(&mut listed, CLAUDE_NEW, false);
        assert_eq!(listed, ids(&[CODEX]));

        set_app_listed(&mut listed, DISCORD_NEW, false);
        assert_eq!(listed, ids(&[CODEX]));
    }

    #[test]
    fn normalize_app_name_only_trims_lowercases_and_collapses_whitespace() {
        assert_eq!(
            normalize_app_name("  Microsoft\u{3000}Edge  "),
            "microsoft edge"
        );
        assert_eq!(
            normalize_app_name("Claude\u{00a0}2.0 (x86)"),
            "claude 2.0 (x86)"
        );
        assert_eq!(normalize_app_name("  "), "");
    }

    #[test]
    fn normalize_app_name_strips_trailing_version_and_platform_tokens() {
        assert_eq!(
            normalize_app_name("BongoCat-1.16.2-windows-x64"),
            "bongocat"
        );
        assert_eq!(
            normalize_app_name("BongoCat-1.16.3-windows-x64"),
            "bongocat"
        );
        assert_eq!(normalize_app_name("BongoCat"), "bongocat");
        assert_eq!(normalize_app_name("foo_v2.3.4_x86_64"), "foo");
        assert_eq!(normalize_app_name("foo-1.2.3-macos-universal"), "foo");
        assert_eq!(normalize_app_name("foo-x64-1.2.3"), "foo");
        assert_eq!(normalize_app_name("Foo-v2-windows-x64"), "foo");

        assert_eq!(normalize_app_name("BongoCatTurbo"), "bongocatturbo");
        assert_eq!(normalize_app_name("7-Zip"), "7-zip");
        assert_eq!(normalize_app_name("Windows 11"), "windows 11");
        assert_eq!(normalize_app_name("Foo (x86)"), "foo (x86)");
        assert_eq!(normalize_app_name("Foo-2024"), "foo-2024");
        assert_eq!(normalize_app_name("1.2.3"), "1.2.3");
        assert_eq!(normalize_app_name("windows"), "windows");
    }

    #[test]
    fn canonical_override_is_stable_and_transitive() {
        let first = r"C:\A\foo.exe";
        let second = r"D:\B\bar.exe";
        let canonical = AppCanonical::from_apps(&[
            app(first, "Foo", Some("icon-a.ico")),
            ClipboardApp {
                group_id: first.to_owned(),
                ..app(second, "Bar", Some("icon-a.ico"))
            },
        ]);

        assert!(same_app_with(&canonical, first, second));
        assert!(contains_app_with(&canonical, &ids(&[first]), second));
        assert_eq!(count_apps_with(&canonical, [first, second]), 1);

        let mut listed = ids(&[first]);
        set_app_listed_with(&canonical, &mut listed, second, false);
        assert!(listed.is_empty());
        assert_eq!(
            expand_ids(&canonical, &ids(&[first])),
            ids(&[first, second])
        );
    }

    #[test]
    fn new_app_inherits_group_from_existing_versions_and_semantic_match() {
        let old = app(r"C:\A\app-1.0\foo.exe", "Foo", Some("foo.ico"));
        let moved = app(r"D:\B\foo.exe", "Foo", Some("foo.ico"));
        let unrelated = app(r"E:\C\bar.exe", "Bar", Some("bar.ico"));
        let existing = vec![
            ClipboardApp {
                group_id: "group-1".to_owned(),
                ..old.clone()
            },
            ClipboardApp {
                group_id: "group-1".to_owned(),
                ..moved.clone()
            },
            ClipboardApp {
                group_id: "group-2".to_owned(),
                ..unrelated.clone()
            },
        ];
        let upgraded = app(r"C:\A\app-2.0\FOO.exe", "Foo 2", Some("new.ico"));
        let relocated = app(r"F:\G\foo.exe", " foo ", Some("foo.ico"));
        let fresh = app(r"F:\G\other.exe", "Other", Some("other.ico"));
        assert_eq!(
            group_for_new_app(&upgraded, &existing),
            Some("group-1".to_owned())
        );
        assert_eq!(
            group_for_new_app(&relocated, &existing),
            Some("group-1".to_owned())
        );
        assert_eq!(group_for_new_app(&fresh, &existing), None);
    }
}
