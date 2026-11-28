//! Windows-owned Cursor safe storage: DPAPI key and authenticated Chromium v10 envelope.
#[cfg(test)]
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::*;

struct Aes {
    algorithm: BCRYPT_ALG_HANDLE,
    key: BCRYPT_KEY_HANDLE,
}
impl Drop for Aes {
    fn drop(&mut self) {
        unsafe {
            if !self.key.0.is_null() {
                let _ = BCryptDestroyKey(self.key);
            }
            if !self.algorithm.0.is_null() {
                let _ = BCryptCloseAlgorithmProvider(self.algorithm, 0);
            }
        }
    }
}
impl Aes {
    fn new(secret: &[u8]) -> Result<Self, String> {
        let mut aes = Self {
            algorithm: BCRYPT_ALG_HANDLE::default(),
            key: BCRYPT_KEY_HANDLE::default(),
        };
        unsafe {
            BCryptOpenAlgorithmProvider(
                &mut aes.algorithm,
                BCRYPT_AES_ALGORITHM,
                None,
                BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
            )
            .ok()
            .map_err(|_| "无法初始化 Cursor 登录解密。")?;
            let mode: Vec<u8> = "ChainingModeGCM\0"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            BCryptSetProperty(aes.algorithm.into(), BCRYPT_CHAINING_MODE, &mode, 0)
                .ok()
                .map_err(|_| "无法初始化 Cursor 登录解密。")?;
            BCryptGenerateSymmetricKey(aes.algorithm, &mut aes.key, None, secret, 0)
                .ok()
                .map_err(|_| "Cursor 登录加密密钥不可用。")?;
        }
        Ok(aes)
    }
}
pub(super) fn decrypt(key: &[u8], envelope: &[u8]) -> Result<Vec<u8>, String> {
    if key.len() != 32 || envelope.len() < 31 || !envelope.starts_with(b"v10") {
        return Err("Cursor 登录加密格式不支持。".into());
    }
    let aes = Aes::new(key)?;
    let tag_start = envelope.len() - 16;
    let mut nonce = envelope[3..15].to_vec();
    let mut tag = envelope[tag_start..].to_vec();
    let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: nonce.as_mut_ptr(),
        cbNonce: nonce.len() as u32,
        pbTag: tag.as_mut_ptr(),
        cbTag: tag.len() as u32,
        ..Default::default()
    };
    let mut result = vec![0; tag_start - 15];
    let mut written = 0;
    unsafe {
        BCryptDecrypt(
            aes.key,
            Some(&envelope[15..tag_start]),
            Some((&info as *const BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast()),
            None,
            Some(&mut result),
            &mut written,
            BCRYPT_FLAGS(0),
        )
        .ok()
        .map_err(|_| "Cursor 登录解密或完整性校验失败，请打开 Cursor 后重试。")?;
    }
    result.truncate(written as usize);
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::unprotect;
    #[test]
    fn cursor_gcm_authentication_and_dpapi_roundtrip() {
        // NIST AES-256-GCM, zero key / nonce / one zero block.
        let mut envelope = b"v10".to_vec();
        envelope.extend([0; 12]);
        envelope.extend([
            0xce, 0xa7, 0x40, 0x3d, 0x4d, 0x60, 0x6b, 0x6e, 0x07, 0x4e, 0xc5, 0xd3, 0xba, 0xf3,
            0x9d, 0x18,
        ]);
        envelope.extend([
            0xd0, 0xd1, 0xc8, 0xa7, 0x99, 0x99, 0x6b, 0xf0, 0x26, 0x5b, 0x98, 0xb5, 0xd4, 0x8a,
            0xb9, 0x19,
        ]);
        assert_eq!(decrypt(&[0; 32], &envelope).unwrap(), vec![0; 16]);
        envelope[20] ^= 1;
        assert!(decrypt(&[0; 32], &envelope).is_err());
        let bytes = b"synthetic-key-only";
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptProtectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .unwrap();
            let sealed = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
            assert_eq!(unprotect(&sealed).unwrap(), bytes);
        }
    }
}
