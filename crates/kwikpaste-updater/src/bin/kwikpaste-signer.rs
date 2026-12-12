//! 发布签名工具：给发布产物生成 minisign 签名（`.sig`），以及生成干跑用的一次性密钥对。
//! 纯 Rust 实现，不依赖 Node、Tauri CLI 或外部 `minisign`。
//!
//! 用法（`cargo run -p kwikpaste-updater --features signer --bin kwikpaste-signer -- …`）：
//!
//! - `keygen --pubkey <pub> --secret <secret> [--force]`：生成一对一次性 minisign 密钥（干跑用）。
//!   两个文件都是 base64 的 minisign 文本文件，与 `crates/kwikpaste-updater/pubkey.txt` 同格式。
//! - `sign <file>... [--secret <secret> | 环境变量签名私钥] [--pubkey <pub>] [--legacy]`：
//!   给每个文件写 `<file>.sig`（base64 的 minisign 签名文件）；给 `--pubkey` 时顺带确认这把私钥
//!   与发布公钥是同一对。
//! - `verify <file> <file.sig> --pubkey <pub>`：校验签名，并打印 trusted comment 里的文件名。
//! - `public-key [--secret <secret> | 环境变量签名私钥]`：由私钥导出 base64 公钥。
//!
//! 私钥的读取顺序：`--secret <file>`；否则环境变量 `KWIKPASTE_SIGNING_PRIVATE_KEY` 或
//! `KWIKPASTE_RELEASE_SIGNING_KEY`（值是私钥文件路径、base64 内容或明文 minisign 私钥文件）。
//! 签名器只支持未加密的 ed25519 私钥；带口令的私钥会直接报错。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, anyhow, bail};
use base64::Engine;
use kwikpaste_updater::SigningPair;

const SECRET_ENV: &[&str] = &[
    "KWIKPASTE_SIGNING_PRIVATE_KEY",
    "KWIKPASTE_RELEASE_SIGNING_KEY",
];

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("kwikpaste-signer: {err:#}");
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
        "keygen" => keygen(rest),
        "sign" => sign(rest),
        "verify" => verify(rest),
        "public-key" => public_key(rest),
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
  kwikpaste-signer keygen --pubkey <pub> --secret <secret> [--force]
  kwikpaste-signer sign <file>... [--secret <secret>] [--pubkey <pub>] [--legacy]
  kwikpaste-signer verify <file> <file.sig> --pubkey <pub>
  kwikpaste-signer public-key [--secret <secret>]"
    );
}

/// `--name value` 的参数解析：返回命中的值和剩余的位置参数。
fn split_flag(args: &[String], flag: &str) -> anyhow::Result<(Option<String>, Vec<String>)> {
    let mut value = None;
    let mut positional: Vec<String> = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            let next = iter.next().ok_or_else(|| anyhow!("{flag} needs a value"))?;
            value = Some(next.clone());
        } else {
            positional.push(arg.clone());
        }
    }
    Ok((value, positional))
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| arg == flag)
}

fn keygen(args: &[String]) -> anyhow::Result<()> {
    let (pubkey, _) = split_flag(args, "--pubkey")?;
    let (secret, _) = split_flag(args, "--secret")?;
    let pubkey = pubkey.ok_or_else(|| anyhow!("keygen needs --pubkey <file>"))?;
    let secret = secret.ok_or_else(|| anyhow!("keygen needs --secret <file>"))?;
    let force = has_flag(args, "--force");

    if !force && (Path::new(&pubkey).exists() || Path::new(&secret).exists()) {
        bail!("key file already exists (pass --force to overwrite)");
    }

    let pair = SigningPair::generate();
    if let Some(parent) = Path::new(&pubkey).parent() {
        fs::create_dir_all(parent)?;
    }
    if let Some(parent) = Path::new(&secret).parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&pubkey, format!("{}\n", pair.public_key_b64()))?;
    fs::write(&secret, format!("{}\n", encode(&pair.secret_text())))?;

    println!("wrote {pubkey} and {secret}");
    Ok(())
}

fn sign(args: &[String]) -> anyhow::Result<()> {
    let (secret, rest) = split_flag(args, "--secret")?;
    let (pubkey, rest) = split_flag(&rest, "--pubkey")?;
    let legacy = has_flag(args, "--legacy");

    let files: Vec<String> = rest
        .into_iter()
        .filter(|arg| !arg.starts_with("--"))
        .collect();
    if files.is_empty() {
        bail!("sign needs at least one <file>");
    }

    let pair = load_secret(secret.as_deref())?;
    pair.validate()?;
    if let Some(pubkey) = &pubkey {
        let expected = fs::read_to_string(pubkey).with_context(|| format!("read {pubkey}"))?;
        let expected_trimmed = expected.trim();
        if expected_trimmed.is_empty() {
            bail!("{pubkey} is empty");
        }
        // 打包脚本会把 `--pubkey` 传进来，确认私钥与发布公钥是同一对。
        if pair.public_key_b64() != expected_trimmed {
            bail!("secret key does not match the public key in {pubkey}");
        }
    }

    for file in &files {
        let data = fs::read(file).with_context(|| format!("read {file}"))?;
        let name = Path::new(file)
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow!("invalid file name {file}"))?;
        let signature = pair.sign(&data, name, !legacy);
        let sig_path = PathBuf::from(format!("{file}.sig"));
        fs::write(&sig_path, format!("{signature}\n"))?;
        println!("signed {file} -> {}", sig_path.display());
    }
    Ok(())
}

fn verify(args: &[String]) -> anyhow::Result<()> {
    let (pubkey, rest) = split_flag(args, "--pubkey")?;
    let published = pubkey.ok_or_else(|| anyhow!("verify needs --pubkey <file>"))?;
    if rest.len() != 2 {
        bail!("verify needs <file> <file.sig>");
    }
    let (file, sig) = (&rest[0], &rest[1]);
    let data = fs::read(file).with_context(|| format!("read {file}"))?;
    let signature = fs::read_to_string(sig).with_context(|| format!("read {sig}"))?;
    let key = fs::read_to_string(&published).with_context(|| format!("read {published}"))?;

    let named = verify_signature(&data, signature.trim(), key.trim())?;
    println!("ok {named}");
    Ok(())
}

fn public_key(args: &[String]) -> anyhow::Result<()> {
    let (secret, _) = split_flag(args, "--secret")?;
    let pair = load_secret(secret.as_deref())?;
    pair.validate()?;
    println!("{}", pair.public_key_b64());
    Ok(())
}

fn load_secret(path: Option<&str>) -> anyhow::Result<SigningPair> {
    let value = match path {
        Some(path) => {
            let text = fs::read_to_string(path).with_context(|| format!("read {path}"))?;
            decode_private_key(&text)?
        }
        None => {
            let raw = SECRET_ENV
                .iter()
                .find_map(|name| env::var(name).ok())
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    anyhow!(
                        "no signing key: pass --secret <file> or set {} / {}",
                        SECRET_ENV[0],
                        SECRET_ENV[1]
                    )
                })?;
            decode_private_key(&raw)?
        }
    };
    SigningPair::from_secret_text(&value)
}

/// 私钥输入可能是 base64 的 minisign 私钥文件，也可能是私钥文件路径（发布流水线的两种写法）。
fn decode_private_key(value: &str) -> anyhow::Result<String> {
    let trimmed = value.trim();
    if let Ok(path) = fs::read_to_string(trimmed) {
        if path.contains("untrusted comment:") {
            return Ok(path);
        }
    }
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(trimmed) {
        if let Ok(text) = String::from_utf8(bytes) {
            if text.contains("untrusted comment:") {
                return Ok(text);
            }
        }
    }
    if trimmed.contains("untrusted comment:") {
        return Ok(trimmed.to_owned());
    }
    bail!("signing key is neither a minisign secret key file nor base64 of one")
}

/// 验签：与 `kwikpaste-updater` 运行时相同的规则，返回 trusted comment 里的文件名。
fn verify_signature(data: &[u8], signature: &str, public_key: &str) -> anyhow::Result<String> {
    let public_key = minisign_verify::PublicKey::decode(&decode_b64_text(public_key)?)
        .map_err(|err| anyhow!("invalid public key: {err}"))?;
    let signature = minisign_verify::Signature::decode(&decode_b64_text(signature)?)
        .map_err(|err| anyhow!("invalid signature: {err}"))?;
    public_key
        .verify(data, &signature, true)
        .map_err(|err| anyhow!("signature verification failed: {err}"))?;
    signature
        .trusted_comment()
        .split('\t')
        .find_map(|field| field.strip_prefix("file:"))
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("signature does not name the signed file"))
}

fn decode_b64_text(value: &str) -> anyhow::Result<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .context("not base64")?;
    String::from_utf8(bytes).context("not utf-8")
}

fn encode(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
}
