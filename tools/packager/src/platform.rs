//! 打包器里与平台相关的小工具：递归拷贝目录、生成 macOS 的 `.app.tar.gz`。

use std::fs;
use std::path::Path;

use anyhow::{anyhow, bail};

/// 递归拷贝目录（保留符号链接与文件权限之外的基本属性；macOS 上可执行位由调用方补）。
pub fn copy_dir(from: &Path, to: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            #[cfg(unix)]
            {
                let link = fs::read_link(entry.path())?;
                std::os::unix::fs::symlink(&link, &target)?;
            }
        } else if file_type.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(entry.path())?.permissions().mode();
                fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
            }
        }
    }
    Ok(())
}

/// 把 `<product>.app/` 打成 `<out>`（gzip 压缩的 tar），顶层只有 `<product>.app/`，不带 `./` 前缀。
/// 可执行文件 `Contents/MacOS/<product>` 强制 0755（`check-native-artifacts` 要求）。
pub fn tar_gz(app: &Path, out: &Path, product: &str) -> anyhow::Result<()> {
    let executable = app.join("Contents/MacOS").join(product);
    if executable.is_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))?;
        }
    } else {
        bail!("{} is missing", executable.display());
    }

    let file = fs::File::create(out)?;
    let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut archive = tar::Builder::new(encoder);
    archive.follow_symlinks(false);
    append_dir(&mut archive, app, Path::new(product))
        .map_err(|err| anyhow!("cannot archive {}: {err}", app.display()))?;
    let encoder = archive.into_inner()?;
    encoder.finish()?;
    Ok(())
}

fn append_dir(
    archive: &mut tar::Builder<impl std::io::Write>,
    dir: &Path,
    prefix: &Path,
) -> std::io::Result<()> {
    archive.append_dir(prefix, dir)?;
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let relative = prefix.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            append_dir(archive, &path, &relative)?;
        } else if file_type.is_file() {
            archive.append_path_with_name(&path, &relative)?;
        } else if file_type.is_symlink() {
            let target = fs::read_link(&path)?;
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o777);
            header.set_cksum();
            archive.append_link(&mut header, &relative, &target)?;
        }
    }
    Ok(())
}
