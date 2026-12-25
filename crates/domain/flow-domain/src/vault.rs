//! 三级凭据加密保险箱（AES-256-GCM + 每条目独立盐值 HKDF-SHA256 + AAD 认证）。
//!
//! 加密方案与 `zhuye-secrets` 完全同构：
//! - 每条凭据使用独立 16 字节随机盐派生条目密钥；
//! - 12 字节随机 Nonce，密文包含认证标签；
//! - AAD 绑定 `(credential_id, scope, key_version)`，防止跨作用域或跨行替换密文。

use aes_gcm::aead::{Aead, Generate, Key, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use flow_protocol::CredentialScope;
use hkdf::Hkdf;
use sha2::Sha256;
use thiserror::Error;
use typenum::U12;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

const MASTER_KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

/// 凭据加解密错误。
#[derive(Debug, Error)]
pub enum VaultError {
    #[error("主密钥格式或长度非法（需 32 字节或 64 位 Hex）: {0}")]
    InvalidMasterKey(String),
    #[error("加密失败")]
    EncryptFailed,
    #[error("解密或认证校验失败（密钥不匹配或密文已被篡改）")]
    DecryptFailed,
    #[error("密文信封格式损坏: {0}")]
    CorruptEnvelope(String),
}

/// 凭据加密保险箱（无状态纯内存运算，绝不记录明文密钥，释放时自动清零）。
#[derive(Clone)]
pub struct CredentialVault {
    master_key: [u8; MASTER_KEY_LEN],
    key_version: i32,
}

impl Drop for CredentialVault {
    fn drop(&mut self) {
        self.master_key.zeroize();
    }
}

impl std::fmt::Debug for CredentialVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialVault")
            .field("key_version", &self.key_version)
            .field("master_key", &"<redacted>")
            .finish()
    }
}

impl CredentialVault {
    /// 从环境变量配置字符串构造保险箱：支持 64 位 Hex 字符串，或对任意非空口令经 SHA-256 归一化为 32 字节密钥。
    pub fn from_passphrase_or_hex(raw: &str, key_version: i32) -> Result<Self, VaultError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(VaultError::InvalidMasterKey("主密钥不能为空".to_string()));
        }
        let master_key = if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            let bytes = decode_hex(trimmed)?;
            bytes
                .try_into()
                .map_err(|_| VaultError::InvalidMasterKey("Hex 长度异常".to_string()))?
        } else {
            let mut hasher = Sha256::new();
            use sha2::Digest;
            hasher.update(trimmed.as_bytes());
            let digest = hasher.finalize();
            let mut arr = [0u8; MASTER_KEY_LEN];
            arr.copy_from_slice(&digest);
            arr
        };
        Ok(Self {
            master_key,
            key_version,
        })
    }

    pub fn key_version(&self) -> i32 {
        self.key_version
    }

    /// 加密明文载荷并返回自包含二进制信封：`[salt(16) || nonce(12) || ciphertext]`。
    pub fn encrypt(
        &self,
        credential_id: Uuid,
        scope: CredentialScope,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, VaultError> {
        let mut salt = [0u8; SALT_LEN];
        let rand_block = Key::<Aes256Gcm>::generate();
        salt.copy_from_slice(&rand_block[..SALT_LEN]);

        let entry_key = self.derive_entry_key(&salt);
        let cipher =
            Aes256Gcm::new_from_slice(&*entry_key).map_err(|_| VaultError::EncryptFailed)?;
        let nonce = Nonce::<U12>::generate();
        let aad = build_aad(credential_id, scope, self.key_version);

        let ct = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| VaultError::EncryptFailed)?;

        let mut out = Vec::with_capacity(SALT_LEN + NONCE_LEN + ct.len());
        out.extend_from_slice(&salt);
        out.extend_from_slice(nonce.as_slice());
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// 解密并验证 AAD 绑定。
    pub fn decrypt(
        &self,
        credential_id: Uuid,
        scope: CredentialScope,
        key_version: i32,
        envelope: &[u8],
    ) -> Result<Vec<u8>, VaultError> {
        if envelope.len() <= SALT_LEN + NONCE_LEN {
            return Err(VaultError::CorruptEnvelope("信封长度不足".to_string()));
        }
        let salt: [u8; SALT_LEN] = envelope[..SALT_LEN]
            .try_into()
            .map_err(|_| VaultError::CorruptEnvelope("盐值长度异常".to_string()))?;
        let nonce_arr: [u8; NONCE_LEN] = envelope[SALT_LEN..SALT_LEN + NONCE_LEN]
            .try_into()
            .map_err(|_| VaultError::CorruptEnvelope("Nonce 长度异常".to_string()))?;
        let ct = &envelope[SALT_LEN + NONCE_LEN..];

        let entry_key = self.derive_entry_key(&salt);
        let cipher =
            Aes256Gcm::new_from_slice(&*entry_key).map_err(|_| VaultError::DecryptFailed)?;
        let nonce = Nonce::<U12>::from(nonce_arr);
        let aad = build_aad(credential_id, scope, key_version);

        cipher
            .decrypt(&nonce, Payload { msg: ct, aad: &aad })
            .map_err(|_| VaultError::DecryptFailed)
    }

    fn derive_entry_key(&self, salt: &[u8; SALT_LEN]) -> Zeroizing<[u8; MASTER_KEY_LEN]> {
        let hk = Hkdf::<Sha256>::new(Some(salt), &self.master_key);
        let mut okm = Zeroizing::new([0u8; MASTER_KEY_LEN]);
        hk.expand(b"zhuye-flow:vault:v1", &mut *okm)
            .expect("HKDF length is valid");
        okm
    }

    /// 加密 UTF-8 明文并返回十六进制密文信封（便于存入 TEXT 字段）。
    pub fn encrypt_hex(
        &self,
        credential_id: Uuid,
        scope: CredentialScope,
        plaintext: &str,
    ) -> Result<String, VaultError> {
        let bytes = self.encrypt(credential_id, scope, plaintext.as_bytes())?;
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// 解析十六进制密文信封并解密为 UTF-8 明文。
    pub fn decrypt_hex(
        &self,
        credential_id: Uuid,
        scope: CredentialScope,
        key_version: i32,
        hex_str: &str,
    ) -> Result<String, VaultError> {
        let bytes = decode_hex(hex_str.trim())?;
        let raw = self.decrypt(credential_id, scope, key_version, &bytes)?;
        String::from_utf8(raw)
            .map_err(|e| VaultError::CorruptEnvelope(format!("UTF-8 解码失败: {e}")))
    }
}

/// 生成供界面安全展示的脱敏预览串（如 `sk-****a1b2`）。
pub fn mask_secret_preview(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 6 {
        return "****".to_string();
    }
    if chars.len() <= 12 {
        let tail: String = chars[chars.len() - 2..].iter().collect();
        return format!("****{tail}");
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

fn build_aad(credential_id: Uuid, scope: CredentialScope, key_version: i32) -> Vec<u8> {
    format!("zf-vault:v{key_version}:{}:{credential_id}", scope.as_str()).into_bytes()
}

fn decode_hex(s: &str) -> Result<Vec<u8>, VaultError> {
    if !s.len().is_multiple_of(2) {
        return Err(VaultError::CorruptEnvelope(
            "Hex 密文长度必须为偶数".to_string(),
        ));
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for pair in bytes.as_chunks::<2>().0 {
        let hex_str = std::str::from_utf8(pair)
            .map_err(|_| VaultError::InvalidMasterKey("非 UTF-8 字符".to_string()))?;
        let val = u8::from_str_radix(hex_str, 16)
            .map_err(|_| VaultError::InvalidMasterKey("非法 Hex 字符".to_string()))?;
        out.push(val);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip_and_aad_protection() {
        let vault = CredentialVault::from_passphrase_or_hex(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            1,
        )
        .unwrap();
        let id = Uuid::new_v4();
        let ct = vault
            .encrypt(id, CredentialScope::UserPersonal, b"sk-ant-secret-123456")
            .unwrap();
        let pt = vault
            .decrypt(id, CredentialScope::UserPersonal, 1, &ct)
            .unwrap();
        assert_eq!(pt, b"sk-ant-secret-123456");

        // 跨作用域重放必须失败
        assert!(
            vault
                .decrypt(id, CredentialScope::ProjectShared, 1, &ct)
                .is_err()
        );
        // 换 ID 重放必须失败
        assert!(
            vault
                .decrypt(Uuid::new_v4(), CredentialScope::UserPersonal, 1, &ct)
                .is_err()
        );
    }

    #[test]
    fn mask_preview_hides_middle() {
        assert_eq!(mask_secret_preview("abcd"), "****");
        assert_eq!(mask_secret_preview("sk-1234567890abcd"), "sk-****abcd");
    }
}
