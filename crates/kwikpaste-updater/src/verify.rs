//! minisign 验签与签名：公钥、私钥和签名都是「minisign 文本文件」再 base64 一层，允许旧式（不预哈希）签名。
//!
//! 公钥编进二进制，来自 `crates/kwikpaste-updater/pubkey.txt`（1.x 与 2.x 用同一把 minisign 私钥
//! 签名，私钥只在发布流水线的 secrets 里）；发布签名由 `kwikpaste-signer` 生成。

#[cfg(any(test, feature = "signer"))]
use anyhow::bail;
use anyhow::{Context, anyhow};
use base64::Engine;
use minisign_verify::{PublicKey, Signature};

/// 生产公钥（base64 的 minisign 公钥文件）。
const PRODUCTION_PUBLIC_KEY: &str = include_str!("../pubkey.txt");

/// 本次运行用的公钥：默认是生产公钥；只有编进 `e2e-overrides` 时才能用环境变量换成测试公钥。
pub(crate) fn public_key() -> String {
    crate::overrides::var(crate::overrides::PUBLIC_KEY)
        .unwrap_or_else(|| PRODUCTION_PUBLIC_KEY.trim().to_owned())
}

/// 用 `public_key`（base64 的公钥文件）校验 `data` 的 `signature`（base64 的签名文件），返回签名时的文件名。
///
/// 签名器的 trusted comment 是 `timestamp:<秒>\tfile:<文件名>`，受全局签名保护。同一把密钥签 1.x、2.x
/// 和扩展，调用方必须拿文件名确认签的就是期望的那个发布产物。
pub(crate) fn verify(data: &[u8], signature: &str, public_key: &str) -> anyhow::Result<String> {
    let public_key = PublicKey::decode(&decode_text(public_key).context("invalid public key")?)
        .map_err(|err| anyhow!("invalid public key: {err}"))?;
    let signature = Signature::decode(&decode_text(signature).context("invalid signature")?)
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

fn decode_text(value: &str) -> anyhow::Result<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .context("not base64")?;
    String::from_utf8(bytes).context("not utf-8")
}

/// 公钥文本里「base64 的公钥文件」那一层：解出来是 `untrusted comment:` + 一行公钥。
#[cfg(any(test, feature = "signer"))]
fn encode_text(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
}

/// 解析后的 minisign 密钥对：`key_id` 是 8 个字节，公钥/私钥各 32 字节。
/// 只在签名工具（`signer` 特性）和测试里使用。
#[cfg(any(test, feature = "signer"))]
#[derive(Clone, Debug)]
pub struct SigningPair {
    key_id: [u8; 8],
    public_key: [u8; 32],
    secret_key: [u8; 32],
    comment: String,
}

#[cfg(any(test, feature = "signer"))]
impl SigningPair {
    /// 生成一把随机密钥（`kwikpaste-signer keygen`，或测试里的一次性密钥）。
    pub fn generate() -> Self {
        use ed25519_dalek::SigningKey;
        use rand::RngCore;

        let mut secret = [0u8; 32];
        let mut key_id = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut secret);
        rand::rngs::OsRng.fill_bytes(&mut key_id);
        let signing = SigningKey::from_bytes(&secret);
        Self {
            key_id,
            public_key: signing.verifying_key().to_bytes(),
            secret_key: secret,
            comment: "minisign key".to_owned(),
        }
    }

    /// 从 base64 的 minisign 私钥文件解析（环境变量/发布流水线的写法）。
    pub fn from_secret_b64(value: &str) -> anyhow::Result<Self> {
        let trimmed = value.trim();
        let text = decode_text(trimmed).or_else(|_| Ok::<_, anyhow::Error>(trimmed.to_owned()))?;
        Self::from_secret_text(&text)
    }

    /// 从 minisign 私钥文本解析：`untrusted comment:` 行之后是 base64 的 104 字节密钥体。
    pub fn from_secret_text(text: &str) -> anyhow::Result<Self> {
        let mut lines = text.lines();
        let comment = lines
            .next()
            .ok_or_else(|| anyhow!("secret key file is empty"))?
            .trim()
            .to_owned();
        let body = lines
            .next()
            .ok_or_else(|| anyhow!("secret key file has no key line"))?
            .trim();

        if comment.contains("minisign encrypted key") {
            bail!(
                "secret key is password protected; kwikpaste-signer only accepts unencrypted keys"
            );
        }

        let bin = base64::engine::general_purpose::STANDARD
            .decode(body)
            .context("secret key body is not base64")?;
        if bin.len() != 104 {
            bail!("secret key body is {} bytes, expected 104", bin.len());
        }
        if &bin[0..2] != b"Ed" {
            bail!("secret key is not an ed25519 minisign key");
        }

        let mut key_id = [0u8; 8];
        key_id.copy_from_slice(&bin[2..10]);
        let mut secret_key = [0u8; 32];
        secret_key.copy_from_slice(&bin[10..42]);
        let mut public_key = [0u8; 32];
        public_key.copy_from_slice(&bin[42..74]);

        Ok(Self {
            key_id,
            public_key,
            secret_key,
            comment,
        })
    }

    /// 写成 minisign 私钥文本（明文）：`untrusted comment:` + 一行 base64。
    pub fn secret_text(&self) -> String {
        let mut bin = b"Ed".to_vec();
        bin.extend_from_slice(&self.key_id);
        bin.extend_from_slice(&self.secret_key);
        bin.extend_from_slice(&self.public_key);
        bin.extend_from_slice(&[0u8; 30]);
        format!(
            "{}\n{}\n",
            minisign_comment(&self.comment),
            base64::engine::general_purpose::STANDARD.encode(bin)
        )
    }

    /// 校验私钥与公钥是一对：手工拼出的密钥文件里两半可能对不上。
    pub fn validate(&self) -> anyhow::Result<()> {
        let signing = ed25519_dalek::SigningKey::from_bytes(&self.secret_key);
        if signing.verifying_key().to_bytes() != self.public_key {
            bail!("secret key does not match its public key");
        }
        Ok(())
    }

    /// 与 `pubkey.txt` 同格式的公钥（base64 的 minisign 公钥文件）。
    pub fn public_key_b64(&self) -> String {
        let mut bin = b"Ed".to_vec();
        bin.extend_from_slice(&self.key_id);
        bin.extend_from_slice(&self.public_key);
        encode_text(&format!(
            "untrusted comment: minisign public key: {}\n{}\n",
            self.key_id_hex(),
            base64::engine::general_purpose::STANDARD.encode(bin)
        ))
    }

    /// 生成签名（`prehashed = true` 是新式 `ED` 格式）：签 `data`，trusted comment 里记 `file:<name>`。
    pub fn sign(&self, data: &[u8], file: &str, prehashed: bool) -> String {
        use blake2::{Blake2b512, Digest};
        use ed25519_dalek::{Signer, SigningKey};

        let signing = SigningKey::from_bytes(&self.secret_key);
        let (algorithm, message) = if prehashed {
            (&b"ED"[..], Blake2b512::digest(data).to_vec())
        } else {
            (&b"Ed"[..], data.to_vec())
        };
        let signature = signing.sign(&message).to_bytes();
        let mut bin = algorithm.to_vec();
        bin.extend_from_slice(&self.key_id);
        bin.extend_from_slice(&signature);

        let trusted = format!("timestamp:{}\tfile:{file}", unix_timestamp());
        let mut global = signature.to_vec();
        global.extend_from_slice(trusted.as_bytes());
        let global = signing.sign(&global).to_bytes();

        let text = format!(
            "untrusted comment: signature from minisign secret key\n{}\ntrusted comment: {trusted}\n{}\n",
            base64::engine::general_purpose::STANDARD.encode(&bin),
            base64::engine::general_purpose::STANDARD.encode(global)
        );
        encode_text(&text)
    }

    fn key_id_hex(&self) -> String {
        self.key_id
            .iter()
            .rev()
            .map(|byte| format!("{byte:02X}"))
            .collect()
    }
}

#[cfg(any(test, feature = "signer"))]
fn unix_timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(any(test, feature = "signer"))]
fn minisign_comment(comment: &str) -> String {
    if comment.starts_with("untrusted comment:") {
        comment.to_owned()
    } else {
        format!("untrusted comment: {comment}")
    }
}

/// 测试用的一次性 minisign 密钥：每次在内存里新生成，绝不落盘，与生产私钥无关。
#[cfg(test)]
pub(crate) mod testing {
    use super::SigningPair;

    pub(crate) struct TestKey(SigningPair);

    impl TestKey {
        pub fn generate() -> Self {
            Self(SigningPair::generate())
        }

        /// 与 `pubkey.txt` 同格式的公钥。
        pub fn public_key(&self) -> String {
            self.0.public_key_b64()
        }

        /// 与清单 `signature` 字段同格式的签名；`prehashed` 对应 minisign 的新格式。签名记的文件名无关紧要时用。
        pub fn sign(&self, data: &[u8], prehashed: bool) -> String {
            self.0.sign(data, "KwikPaste-test", prehashed)
        }

        /// 像 `kwikpaste-signer sign <file>` 一样把文件名写进 trusted comment。
        pub fn sign_as(&self, data: &[u8], file: &str) -> String {
            self.0.sign(data, file, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TestKey;
    use super::*;

    #[test]
    fn prehashed_and_legacy_signatures_verify() {
        let key = TestKey::generate();
        let data = b"MZ installer bytes";

        for prehashed in [true, false] {
            let signature = key.sign(data, prehashed);
            assert_eq!(
                verify(data, &signature, &key.public_key()).unwrap(),
                "KwikPaste-test"
            );
            assert!(verify(b"MZ tampered bytes", &signature, &key.public_key()).is_err());
        }
        let signature = key.sign_as(data, "KwikPaste_2.0.1_x64-setup.exe");
        assert_eq!(
            verify(data, &signature, &key.public_key()).unwrap(),
            "KwikPaste_2.0.1_x64-setup.exe"
        );
    }

    #[test]
    fn signatures_from_another_key_are_rejected() {
        let key = TestKey::generate();
        let other = TestKey::generate();
        let signature = other.sign(b"data", true);

        assert!(verify(b"data", &signature, &key.public_key()).is_err());
        assert!(verify(b"data", "not base64!", &key.public_key()).is_err());
        assert!(verify(b"data", &signature, "bm90IGEga2V5").is_err());
    }

    #[test]
    fn secret_key_round_trips_through_wire_format() {
        let pair = SigningPair::generate();
        #[allow(unused_imports)]
        let _ = encode_text;
        let secret_text = pair.secret_text();
        let parsed = SigningPair::from_secret_text(&secret_text).unwrap();
        parsed.validate().unwrap();

        assert_eq!(parsed.public_key_b64(), pair.public_key_b64());

        let wire = encode_text(&secret_text);
        let from_wire = SigningPair::from_secret_b64(&wire).unwrap();
        assert_eq!(from_wire.public_key_b64(), pair.public_key_b64());

        let signature = parsed.sign(b"payload", "KwikPaste_2.0.13_x64-setup.exe", true);
        assert_eq!(
            verify(b"payload", &signature, &pair.public_key_b64()).unwrap(),
            "KwikPaste_2.0.13_x64-setup.exe"
        );
        assert!(verify(b"other", &signature, &pair.public_key_b64()).is_err());
    }

    #[test]
    fn encrypted_secret_keys_are_refused() {
        let text = "untrusted comment: minisign encrypted key\nAAAA\n";
        let err = SigningPair::from_secret_text(text).unwrap_err();

        assert!(err.to_string().contains("password protected"));
    }

    /// 编进二进制的公钥必须是合法的 minisign 公钥，且与 `pubkey.txt` 一致；打包脚本给产物签名时读的
    /// 就是 `pubkey.txt`，两者必须是同一把。
    #[test]
    fn production_key_is_packaging_key() {
        let file = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("pubkey.txt"),
        )
        .unwrap();

        assert_eq!(PRODUCTION_PUBLIC_KEY, file);
        PublicKey::decode(&decode_text(PRODUCTION_PUBLIC_KEY).unwrap()).unwrap();
        if !cfg!(feature = "e2e-overrides") {
            assert_eq!(public_key(), PRODUCTION_PUBLIC_KEY.trim());
        }
    }
}
