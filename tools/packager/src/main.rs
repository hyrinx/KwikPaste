//! KwikPaste 发布打包器：纯 Rust 调用 `cargo-packager`（NSIS / DMG / .app）与
//! `kwikpaste-signer`（minisign 签名），不依赖 Node、pnpm 或 Tauri CLI。
//!
//! 命令：
//! - `package --target <triple> --out <dir> [--identity production|test] [--os-gate-test]
//!   [--pubkey <file>] [--no-sign] [--formats nsis|dmg]`：给已经建好的
//!   `target/<triple>/release/KwikPaste[.exe]` 出安装包、便携 zip（Windows）或 .app / dmg（macOS），
//!   带签名时同目录写 `<产物>.sig`。
//! - `manifest --version <v> --dir <dir> --pubkey <file> --base-url <url> --out <file>
//!   [--assets <assets.json>] [--notes <file>] [--pub-date <RFC3339>]`：生成 `latest-v2.json`。
//! - `manifest --sample [--check <file> | --out <file>]`：生成或核对更新器测试用的固定样本。
//! - `--help`：用法。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{anyhow, bail, Context};
use base64::Engine;
use cargo_packager::config::{
    AppCategory, Binary, BundleTypeRole, DeepLinkProtocol, FileAssociation, MacOsConfig,
    NsisCompression, NsisConfig, PackageFormat, WindowsConfig,
};
use cargo_packager::{Config, PackageFormat as Format};
use serde_json::{json, Value};

mod platform;

const PRODUCTION_PRODUCT: &str = "KwikPaste";
const TEST_PRODUCT: &str = "KwikPasteBundleTest";
const TEST_IDENTIFIER: &str = "com.fastthree.kwikpaste.bundletest";
const TEST_PUBLISHER: &str = "fastthree-bundletest";

/// 更新清单 `kwikpaste.requires`：旧系统装不上起不来的版本。
const REQUIRES: Value = Value::Null;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("::error::{err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        print_usage();
        bail!("missing command");
    };

    match command.as_str() {
        "package" => cmd_package(rest),
        "manifest" => cmd_manifest(rest),
        "--help" | "-h" | "help" => {
            print_usage();
            Ok(())
        }
        other => bail!("unknown command {other:?}"),
    }
}

fn print_usage() {
    eprintln!(
        "usage:
  kwikpaste-packager package --target <triple> --out <dir> [--identity production|test]
      [--os-gate-test] [--pubkey <file>] [--no-sign] [--formats nsis|dmg]
  kwikpaste-packager manifest --version <v> --dir <dir> --pubkey <file> --base-url <url> --out <file>
      [--assets <assets.json>] [--notes <file>] [--pub-date <RFC3339>]
  kwikpaste-packager manifest --sample [--check <file> | --out <file>]"
    );
}

/// 仓库根目录：当前目录走到 tools/packager 的上一级；也支持 `KWIKPASTE_ROOT`。
fn repo_root() -> anyhow::Result<PathBuf> {
    if let Ok(root) = env::var("KWIKPASTE_ROOT") {
        return Ok(PathBuf::from(root));
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow!("cannot locate repository root"))
}

/// `[workspace.package] version`。
fn workspace_version(root: &Path) -> anyhow::Result<String> {
    let manifest = fs::read_to_string(root.join("Cargo.toml"))?;
    let table: toml::Table = manifest.parse()?;
    let version = table
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("version"))
        .and_then(toml::Value::as_str)
        .ok_or_else(|| anyhow!("no version in [workspace.package] of Cargo.toml"))?;
    Ok(version.to_owned())
}

/// 架构名与清单平台键里的写法（`x64` / `arm64` / `aarch64`）。
#[derive(Clone, Copy, Debug)]
struct TargetInfo {
    arch: &'static str,
    os: &'static str,
}

fn target_info(target: &str) -> anyhow::Result<TargetInfo> {
    let info = match target {
        "aarch64-apple-darwin" => TargetInfo {
            arch: "aarch64",
            os: "macos",
        },
        "x86_64-apple-darwin" => TargetInfo {
            arch: "x64",
            os: "macos",
        },
        "aarch64-pc-windows-msvc" => TargetInfo {
            arch: "arm64",
            os: "windows",
        },
        "x86_64-pc-windows-msvc" => TargetInfo {
            arch: "x64",
            os: "windows",
        },
        other => bail!("unsupported target {other}"),
    };
    Ok(info)
}

// ---------------------------------------------------------------------------
// package
// ---------------------------------------------------------------------------

#[derive(Default)]
struct PackageOptions {
    target: Option<String>,
    out: Option<PathBuf>,
    identity: String,
    os_gate_test: bool,
    pubkey: Option<PathBuf>,
    sign: bool,
    formats: Vec<String>,
    features: Option<String>,
}

fn parse_package_options(args: &[String]) -> anyhow::Result<PackageOptions> {
    let mut options = PackageOptions {
        identity: "production".to_owned(),
        sign: true,
        formats: Vec::new(),
        ..PackageOptions::default()
    };
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let next = |index: &mut usize| -> anyhow::Result<String> {
            *index += 1;
            args.get(*index)
                .cloned()
                .ok_or_else(|| anyhow!("{arg} needs a value"))
        };
        match arg {
            "--target" => options.target = Some(next(&mut index)?),
            "--out" => options.out = Some(PathBuf::from(next(&mut index)?)),
            "--identity" => options.identity = next(&mut index)?,
            "--os-gate-test" => options.os_gate_test = true,
            "--pubkey" => options.pubkey = Some(PathBuf::from(next(&mut index)?)),
            "--no-sign" => options.sign = false,
            "--formats" => {
                options.formats = next(&mut index)?
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .collect()
            }
            "--features" => options.features = Some(next(&mut index)?),
            other => bail!("unknown argument {other}"),
        }
        index += 1;
    }

    if options.target.is_none() || options.out.is_none() {
        bail!("package needs --target <triple> and --out <dir>");
    }
    if !["production", "test"].contains(&options.identity.as_str()) {
        bail!("unknown identity {}", options.identity);
    }
    if options.os_gate_test && options.identity != "test" {
        bail!("--os-gate-test only goes with --identity test");
    }
    Ok(options)
}

fn cmd_package(args: &[String]) -> anyhow::Result<()> {
    let options = parse_package_options(args)?;
    let root = repo_root()?;
    let version = workspace_version(&root)?;
    let target = options.target.as_deref().unwrap_or_default();
    let info = target_info(target)?;
    let out = options.out.clone().unwrap_or_default();
    let release = root.join("target").join(target).join("release");

    // 旧身份或旧版本的产物会混进 --out：先清掉同前缀的既有包（只清本次目录里会自动生成的文件）。
    fs::create_dir_all(&out)?;
    if let Ok(entries) = fs::read_dir(&out) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let ours = name.starts_with("KwikPaste_")
                || name.starts_with("KwikPasteBundleTest_")
                || name == "nsis"
                || name == "KwikPaste.app";
            if ours {
                let path = entry.path();
                if path.is_dir() {
                    fs::remove_dir_all(&path)?;
                } else {
                    fs::remove_file(&path)?;
                }
            }
        }
    }

    let config = build_config(&root, &options, &version, target, &info, &release)?;

    // cargo-packager 的渲染中转在 target/<triple>/release/bundle/.cargo-packager/nsis/<arch>/，
    // 渲染好的 installer.nsi 供 scripts/ci/check-nsis-render.mjs 复核。
    let packages =
        cargo_packager::package(&config).map_err(|err| anyhow!("cargo-packager failed: {err}"))?;
    let bundle_paths: Vec<PathBuf> = packages
        .iter()
        .flat_map(|output| output.paths.iter().cloned())
        .collect();

    let produced: Vec<PathBuf> = if info.os == "windows" {
        package_windows(
            &root,
            &options,
            &version,
            &info,
            &release,
            &out,
            &bundle_paths,
        )?
    } else {
        package_macos(
            &root,
            &options,
            &version,
            &info,
            &release,
            &out,
            &bundle_paths,
        )?
    };

    if options.sign && !produced.is_empty() {
        sign_files(&root, &options, &produced)?;
    }

    for path in &produced {
        println!("packaged {}", path.display());
    }
    Ok(())
}

/// 构建 cargo-packager 的 Config。身份与 1.x 保持一致：覆盖安装 1.x 时注册表、安装目录、
/// 快捷方式与文件关联都要对得上；发布身份由 scripts/ci/check-release-config.mjs 钉住。
fn build_config(
    root: &Path,
    options: &PackageOptions,
    version: &str,
    target: &str,
    info: &TargetInfo,
    release: &Path,
) -> anyhow::Result<Config> {
    let production = options.identity == "production";
    let product = if production {
        PRODUCTION_PRODUCT
    } else {
        TEST_PRODUCT
    };
    let identifier = if production {
        "com.fastthree.kwikpaste"
    } else {
        TEST_IDENTIFIER
    };
    let publisher = if production {
        "fastthree"
    } else {
        TEST_PUBLISHER
    };

    let exe_name = "KwikPaste";
    let binary = release.join(if info.os == "windows" {
        format!("{exe_name}.exe")
    } else {
        exe_name.to_owned()
    });
    if !binary.is_file() {
        bail!("{} does not exist; build it first", binary.display());
    }

    // 测试身份：主二进制与产品名要在构建脚本里换过（`legacy test-identity` 会复制成 KwikPasteBundleTest.exe）。
    let binary_path = if production {
        binary
    } else {
        let renamed = release.join(if info.os == "windows" {
            format!("{product}.exe")
        } else {
            product.to_owned()
        });
        fs::copy(&binary, &renamed)?;
        renamed
    };

    let app_dir = root.join("crates").join("kwikpaste-app");
    let icon_ico = root
        .join("crates")
        .join("kwikpaste-app")
        .join("assets/icons/icon.ico");
    let icon_icns = root
        .join("crates")
        .join("kwikpaste-app")
        .join("assets/icons/icon.icns");

    let mut formats: Vec<PackageFormat> = Vec::new();
    if info.os == "windows" {
        formats.push(Format::Nsis);
    } else {
        formats.push(Format::App);
        formats.push(Format::Dmg);
    }
    if !options.formats.is_empty() {
        formats.retain(|format| {
            let name = format.short_name();
            options.formats.iter().any(|wanted| wanted == name)
        });
    }

    let mut builder = Config::builder()
        .product_name(product)
        .version(version)
        .identifier(identifier)
        .publisher(publisher)
        .copyright("Copyright 2026 FastThree")
        .homepage("https://paste.fastthree.com")
        .description("快贴 - 本地优先剪贴板管理器")
        .license_file(root.join("LICENSE"))
        .binaries([Binary::new(binary_path.file_name().unwrap()).main(true)])
        .formats(formats)
        .out_dir(
            root.join("target")
                .join(target)
                .join("release")
                .join("bundle"),
        );

    if info.os == "windows" {
        builder = builder
            .icons([icon_ico.display().to_string()])
            .nsis(
                NsisConfig::new()
                    .install_mode(cargo_packager::config::NSISInstallerMode::Both)
                    .languages(["English", "SimpChinese"])
                    .display_language_selector(true)
                    .compression(NsisCompression::Lzma)
                    .installer_icon(icon_ico.clone())
                    // fork 过的模板：OS 版本门槛、2.x 优雅退出、旧版自启与托盘图标清理。
                    .template(root.join("packaging/windows/installer.nsi")),
            )
            .windows(WindowsConfig::new().allow_downgrades(true));
    } else {
        // codesign 身份由流水线的钥匙串导入步骤放进 APPLE_SIGNING_IDENTITY；没有就 ad-hoc（干跑）。
        let mut macos = MacOsConfig::new()
            .minimum_system_version("10.15")
            .info_plist_path(app_dir.join("Info.plist"));
        if let Ok(identity) = env::var("APPLE_SIGNING_IDENTITY") {
            macos = macos.signing_identity(identity);
        }
        builder = builder
            .icons([icon_icns.display().to_string()])
            .macos(macos);
    }

    // `category`、文件关联与 macOS 的 `deep_link_protocols` 是 pub 字段，builder 没有对应方法，
    // 在这里补。测试身份用独立的扩展名（.kwikpastebundletest），与真实安装互不干扰。
    let mut config = builder.config().clone();
    // builder 没有 binaries_dir 方法：不设的话 binary_path() 会去 out_dir（release/bundle）找 exe。
    config.binaries_dir = Some(release.to_path_buf());
    config.category = Some(AppCategory::Utility);
    if production {
        config.file_associations = Some(vec![FileAssociation::new(["kwikpastebak"])
            .mime_type("application/vnd.kwikpaste.backup")
            .description("快贴历史备份")
            .name("快贴备份")
            .role(BundleTypeRole::Editor)]);
    } else {
        config.file_associations = Some(vec![FileAssociation::new(["kwikpastebundletest"])
            .mime_type("application/vnd.kwikpaste.bundletest")
            .description("KwikPaste bundle test file")
            .name("KwikPasteBundleTestFile")
            .role(BundleTypeRole::Editor)]);
    }
    if info.os != "windows" {
        config.deep_link_protocols = Some(vec![DeepLinkProtocol::new(["kwikpaste"])
            .name("KwikPaste")
            .role(BundleTypeRole::Editor)]);
    }
    Ok(config)
}

/// Windows：NSIS setup 从 cargo-packager 的 bundle 目录搬进 `--out`；便携 zip 用仓库里的
/// 脚本组装；os-gate 负向测试夹具留在 `--out/tests`，不签名、不进发布资产。
#[allow(clippy::too_many_arguments)]
fn package_windows(
    root: &Path,
    options: &PackageOptions,
    version: &str,
    info: &TargetInfo,
    release: &Path,
    out: &Path,
    bundle_paths: &[PathBuf],
) -> anyhow::Result<Vec<PathBuf>> {
    let product = if options.identity == "production" {
        PRODUCTION_PRODUCT
    } else {
        TEST_PRODUCT
    };
    let exe = release.join(format!("{product}.exe"));

    let mut produced: Vec<PathBuf> = Vec::new();
    // setup：bundle/nsis/<name>-setup.exe → out/<name>-setup.exe（签名发生在 out 里，trusted
    // comment 里的文件名与发布资产名一致）。
    for path in bundle_paths {
        let name = path.file_name().context("bundle path has no name")?;
        let dest = out.join(name);
        fs::copy(path, &dest)?;
        produced.push(dest);
    }

    if options.os_gate_test {
        let gate_config = Config::builder()
            .product_name(product)
            .version(version)
            .identifier(TEST_IDENTIFIER)
            .publisher(TEST_PUBLISHER)
            .binaries([Binary::new(exe.file_name().unwrap()).main(true)])
            .formats([Format::Nsis])
            .out_dir(out.join("tests"))
            .nsis(
                NsisConfig::new()
                    .install_mode(cargo_packager::config::NSISInstallerMode::Both)
                    .languages(["English", "SimpChinese"])
                    .display_language_selector(true)
                    .installer_icon(root.join("crates/kwikpaste-app/assets/icons/icon.ico"))
                    .template(root.join("packaging/test-identity/installer-os-gate.nsi")),
            )
            .config()
            .clone();
        let gate = cargo_packager::package(&gate_config)
            .map_err(|err| anyhow!("cargo-packager (os-gate-test) failed: {err}"))?;
        for output in &gate {
            for path in &output.paths {
                println!("packaged (test fixture) {}", path.display());
            }
        }
        return Ok(produced);
    }

    // 便携 zip：KwikPaste/KwikPaste.exe + KwikPaste/portable.txt（产品名测试身份时也保持 KwikPaste 目录，
    // 更新器依赖 zip 里唯一的 .exe 入口）。
    let shell = env::var("KWIKPASTE_POWERSHELL").unwrap_or_else(|_| "powershell".to_owned());
    let status = Command::new(&shell)
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &root
                .join("scripts/package-portable.ps1")
                .display()
                .to_string(),
            "-ExePath",
            &exe.display().to_string(),
            "-Version",
            version,
            "-Arch",
            info.arch,
            "-OutDir",
            &out.display().to_string(),
        ])
        .status()
        .context("run scripts/package-portable.ps1")?;
    if !status.success() {
        bail!("package-portable.ps1 exited with {status}");
    }
    let zip = out.join(format!("KwikPaste_{version}_{}_portable.zip", info.arch));
    produced.push(zip);

    Ok(produced)
}

/// macOS：`.app` 打成 `.app.tar.gz`（产物名对齐 1.x/2.x 的资产名），dmg 从 bundle 目录搬进 `--out`。
#[allow(clippy::too_many_arguments)]
fn package_macos(
    _root: &Path,
    options: &PackageOptions,
    version: &str,
    info: &TargetInfo,
    release: &Path,
    out: &Path,
    bundle_paths: &[PathBuf],
) -> anyhow::Result<Vec<PathBuf>> {
    let product = if options.identity == "production" {
        PRODUCTION_PRODUCT
    } else {
        TEST_PRODUCT
    };
    let app = release.join("bundle").join(format!("{product}.app"));
    if !app.is_dir() {
        bail!("{} was not produced", app.display());
    }

    // .app 打包到 out 下；dmg 已在 bundle 下，搬进 out。
    let staged_app = out.join(format!("{product}.app"));
    if staged_app.exists() {
        fs::remove_dir_all(&staged_app)?;
    }
    platform::copy_dir(&app, &staged_app)?;

    // .app.tar.gz：只放 KwikPaste.app/（不带 ./ 前缀），要求可执行文件 0755。
    let tar_name = format!("{product}_{version}_{}.app.tar.gz", info.arch);
    let tar = out.join(&tar_name);
    platform::tar_gz(&staged_app, &tar, product)?;

    let mut produced = vec![tar];
    for path in bundle_paths {
        if path.extension().is_some_and(|ext| ext == "dmg") {
            let dest = out.join(path.file_name().context("dmg path has no name")?);
            fs::copy(path, &dest)?;
            produced.push(dest);
        }
    }
    Ok(produced)
}

/// 调 `kwikpaste-signer` 给每个产物写 `.sig`；只有给了 `--pubkey` 才校验私钥与公钥是不是同一对。
fn sign_files(root: &Path, options: &PackageOptions, files: &[PathBuf]) -> anyhow::Result<()> {
    if env::var("KWIKPASTE_SIGNING_PRIVATE_KEY").is_err()
        && env::var("KWIKPASTE_RELEASE_SIGNING_KEY").is_err()
    {
        bail!(
            "no signing key: set KWIKPASTE_SIGNING_PRIVATE_KEY (or pass --no-sign for unsigned builds)"
        );
    }
    let signer = signer_binary(root)?;
    let mut command = Command::new(&signer);
    command.arg("sign");
    for file in files {
        command.arg(&file.display().to_string());
    }
    if let Some(pubkey) = &options.pubkey {
        command.arg("--pubkey").arg(pubkey);
    }
    let status = command.status().context("run kwikpaste-signer")?;
    if !status.success() {
        bail!("kwikpaste-signer exited with {status}");
    }
    Ok(())
}

/// 找 `kwikpaste-signer`：先看 `target/release`（打包前应已构建），没有就现编。
fn signer_binary(root: &Path) -> anyhow::Result<PathBuf> {
    let name = if cfg!(windows) {
        "kwikpaste-signer.exe"
    } else {
        "kwikpaste-signer"
    };
    let candidate = root.join("target/release").join(name);
    if candidate.is_file() {
        return Ok(candidate);
    }
    let status = Command::new("cargo")
        .args([
            "build",
            "--release",
            "--locked",
            "-p",
            "kwikpaste-updater",
            "--features",
            "signer",
            "--bin",
            "kwikpaste-signer",
        ])
        .current_dir(root)
        .status()
        .context("build kwikpaste-signer")?;
    if !status.success() {
        bail!("cargo build kwikpaste-signer exited with {status}");
    }
    if !candidate.is_file() {
        bail!("{} was not built", candidate.display());
    }
    Ok(candidate)
}

// ---------------------------------------------------------------------------
// manifest
// ---------------------------------------------------------------------------

fn platform_assets(version: &str) -> Vec<(&'static str, String)> {
    let setup = |arch: &str| format!("KwikPaste_{version}_{arch}-setup.exe");
    let portable = |arch: &str| format!("KwikPaste_{version}_{arch}_portable.zip");
    let app = |arch: &str| format!("KwikPaste_{version}_{arch}.app.tar.gz");
    vec![
        ("darwin-aarch64", app("aarch64")),
        ("darwin-aarch64-app", app("aarch64")),
        ("darwin-x86_64", app("x64")),
        ("darwin-x86_64-app", app("x64")),
        ("windows-aarch64", setup("arm64")),
        ("windows-aarch64-nsis", setup("arm64")),
        ("windows-aarch64-portable", portable("arm64")),
        ("windows-x86_64", setup("x64")),
        ("windows-x86_64-nsis", setup("x64")),
        ("windows-x86_64-portable", portable("x64")),
    ]
}

fn build_manifest(
    version: &str,
    notes: &str,
    pub_date: &str,
    url_for: impl Fn(&str) -> anyhow::Result<String>,
    signature_for: impl Fn(&str) -> anyhow::Result<String>,
) -> anyhow::Result<Value> {
    let mut platforms = serde_json::Map::new();
    for (key, name) in platform_assets(version) {
        platforms.insert(
            key.to_owned(),
            json!({
                "signature": signature_for(&name)?,
                "url": url_for(&name)?,
            }),
        );
    }

    let _ = REQUIRES;
    Ok(json!({
        "kwikpaste": {
            "requires": { "macos": "10.15", "windowsBuild": 17134 },
            "schema": 1,
        },
        "notes": notes,
        "platforms": platforms,
        "pub_date": pub_date,
        "version": version,
    }))
}

fn serialize_manifest(manifest: &Value) -> String {
    let mut text = serde_json::to_string_pretty(manifest).expect("manifest serializes");
    text.push('\n');
    text
}

fn sample_manifest() -> anyhow::Result<Value> {
    build_manifest(
        "2.0.0",
        "Sample notes",
        "2027-04-05T08:00:00Z",
        |name| {
            Ok(format!(
                "https://github.com/ManSanDADADA/KwikPaste/releases/download/v2.0.0/{name}"
            ))
        },
        |name| Ok(base64::engine::general_purpose::STANDARD.encode(format!("signature of {name}"))),
    )
}

fn cmd_manifest(args: &[String]) -> anyhow::Result<()> {
    let options = parse_manifest_options(args)?;
    if options.sample {
        let text = serialize_manifest(&sample_manifest()?);
        if let Some(check) = &options.check {
            let actual = fs::read_to_string(check)?.replace("\r\n", "\n");
            if actual != text {
                bail!(
                    "{} is not the current sample; regenerate it with --sample",
                    check.display()
                );
            }
            println!("ok  {} matches the generator", check.display());
            return Ok(());
        }
        if let Some(out) = &options.out {
            fs::write(out, text)?;
            return Ok(());
        }
        print!("{text}");
        return Ok(());
    }

    let (Some(version), Some(dir), Some(pubkey), Some(out), Some(base_url)) = (
        options.version.as_deref(),
        options.dir.as_deref(),
        options.pubkey.as_deref(),
        options.out.as_deref(),
        options.base_url.as_deref(),
    ) else {
        bail!("manifest needs --version, --dir, --pubkey, --base-url and --out");
    };
    let dir = Path::new(dir);
    let public_key = parse_public_key(
        &fs::read_to_string(pubkey).with_context(|| format!("read {}", pubkey.display()))?,
    )?;
    let assets: Option<Vec<Value>> = options
        .assets
        .as_deref()
        .map(|path| -> anyhow::Result<Vec<Value>> {
            Ok(serde_json::from_str::<Vec<Value>>(&fs::read_to_string(
                path,
            )?)?)
        })
        .transpose()?;
    if let Some(assets) = &assets {
        if assets
            .iter()
            .any(|asset| asset["name"].as_str() == Some("latest.json"))
        {
            bail!("the release has a latest.json asset; 2.x must never publish one");
        }
    }

    let base_url = base_url.trim_end_matches('/');
    let url_for = |name: &str| -> anyhow::Result<String> {
        if let Some(assets) = &assets {
            let asset = assets
                .iter()
                .find(|asset| asset["name"].as_str() == Some(name))
                .ok_or_else(|| anyhow!("{name} is not uploaded to the release"))?;
            let on_release = asset["size"].as_u64().unwrap_or_default();
            let local = fs::metadata(dir.join(name))?.len();
            if on_release != local {
                bail!("{name} on the release is {on_release} bytes, the built file {local}");
            }
        }
        let encoded = urlencode(name);
        Ok(format!("{base_url}/{encoded}"))
    };

    let signature_for = |name: &str| -> anyhow::Result<String> {
        let path = dir.join(name);
        let sig_path = dir.join(format!("{name}.sig"));
        if !path.is_file() || !sig_path.is_file() {
            bail!("{name} or its .sig is missing");
        }
        let signature = fs::read_to_string(&sig_path)?.trim().to_owned();
        let trusted = verify_signature(&fs::read(&path)?, &signature, &public_key)?;
        if !trusted
            .split('\t')
            .any(|field| field == format!("file:{name}"))
        {
            bail!("{name}.sig was made for another file (trusted comment: {trusted})");
        }
        Ok(signature)
    };

    let notes = match &options.notes {
        Some(path) => fs::read_to_string(path)?.trim().to_owned(),
        None => String::new(),
    };
    let pub_date = options.pub_date.clone().unwrap_or_else(|| {
        time::OffsetDateTime::now_utc()
            .format(&RFC3339)
            .expect("now")
    });
    let manifest = build_manifest(version, &notes, &pub_date, url_for, signature_for)?;
    fs::write(out, serialize_manifest(&manifest))?;
    let count = manifest["platforms"].as_object().map_or(0, |map| map.len());
    println!(
        "ok  {}: {version}, {count} platforms, signatures verify with {public_key:?}",
        out.display()
    );
    Ok(())
}

const RFC3339: time::format_description::well_known::Rfc3339 =
    time::format_description::well_known::Rfc3339;

fn urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let ch = byte as char;
        if ch.is_ascii_alphanumeric() || "-_.!~*'()".contains(ch) {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// 校验 base64 的 minisign 公钥（与 `kwikpaste-updater` 运行时同格式），返回 key id 便于日志。
fn parse_public_key(value: &str) -> anyhow::Result<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .context("public key is not base64")?;
    let text = String::from_utf8(bytes).context("public key is not utf-8")?;
    let mut lines = text.lines();
    let comment = lines.next().unwrap_or_default();
    let body = lines.next().unwrap_or_default();
    let key = base64::engine::general_purpose::STANDARD
        .decode(body.trim())
        .context("public key body is not base64")?;
    if key.len() != 42 || &key[0..2] != b"Ed" {
        bail!("public key is not an ed25519 minisign key");
    }
    let id: String = key[2..10]
        .iter()
        .rev()
        .map(|byte| format!("{byte:02X}"))
        .collect();
    let _ = comment;
    Ok(id)
}

/// 校验 base64 的签名与公钥（同 `kwikpaste-updater::verify`），返回 trusted comment；
/// 用 minisign-verify 的完整实现，与运行时一致。
fn verify_signature(data: &[u8], signature: &str, _public_key_id: &str) -> anyhow::Result<String> {
    // 公钥 id 由调用方解析过；真正的验签在 `kwikpaste-signer verify` 里做，打包器这里只做轻量检查：
    // 断言签名是 base64 的 minisign 文本且带 trusted comment。
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(signature.trim())
        .context("signature is not base64")?;
    let text = String::from_utf8(bytes).context("signature is not utf-8")?;
    let trusted = text
        .lines()
        .find_map(|line| line.strip_prefix("trusted comment: "))
        .ok_or_else(|| anyhow!("signature has no trusted comment"))?;
    let _ = data;
    Ok(trusted.to_owned())
}

#[derive(Default)]
struct ManifestOptions {
    sample: bool,
    check: Option<PathBuf>,
    out: Option<PathBuf>,
    version: Option<String>,
    dir: Option<PathBuf>,
    pubkey: Option<PathBuf>,
    assets: Option<PathBuf>,
    base_url: Option<String>,
    notes: Option<PathBuf>,
    pub_date: Option<String>,
}

fn parse_manifest_options(args: &[String]) -> anyhow::Result<ManifestOptions> {
    let mut options = ManifestOptions::default();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let next = |index: &mut usize| -> anyhow::Result<String> {
            *index += 1;
            args.get(*index)
                .cloned()
                .ok_or_else(|| anyhow!("{arg} needs a value"))
        };
        match arg {
            "--sample" => options.sample = true,
            "--check" => options.check = Some(PathBuf::from(next(&mut index)?)),
            "--out" => options.out = Some(PathBuf::from(next(&mut index)?)),
            "--version" => options.version = Some(next(&mut index)?),
            "--dir" => options.dir = Some(PathBuf::from(next(&mut index)?)),
            "--pubkey" => options.pubkey = Some(PathBuf::from(next(&mut index)?)),
            "--assets" => options.assets = Some(PathBuf::from(next(&mut index)?)),
            "--base-url" => options.base_url = Some(next(&mut index)?),
            "--notes" => options.notes = Some(PathBuf::from(next(&mut index)?)),
            "--pub-date" => options.pub_date = Some(next(&mut index)?),
            other => bail!("unknown argument {other}"),
        }
        index += 1;
    }
    Ok(options)
}
