//! Checks that a text was signed with a certain key, with Windows' own cryptography.

use windows::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE,
    BCRYPT_ECDSA_PUBLIC_P256_MAGIC, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE,
    BCryptDestroyKey, BCryptHash, BCryptImportKeyPair, BCryptVerifySignature,
};

/// The bytes of one of the key's two numbers, and of the signature's.
const NUMBER: u32 = 32;

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim().as_bytes();
    if !digits.len().is_multiple_of(2) || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

pub fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut hash = [0u8; 32];
    let algorithm = BCRYPT_ALG_HANDLE(BCRYPT_SHA256_ALG_HANDLE.0);
    // SAFETY: both slices live through the call, and `hash` has the size of this kind of hash.
    unsafe { BCryptHash(algorithm, None, data, &mut hash) }
        .is_ok()
        .then_some(hash)
}

/// Whether `signature` is one of `text` by the owner of `key`: ECDSA on the curve P-256 over
/// SHA-256. The key is its X and Y, the signature its R and S, all in hex.
pub fn is_signed_by(key: &str, text: &[u8], signature: &str) -> bool {
    let (Some(point), Some(signature), Some(hash)) = (unhex(key), unhex(signature), sha256(text))
    else {
        return false;
    };
    let both = 2 * NUMBER as usize;
    if point.len() != both || signature.len() != both {
        return false;
    }
    let blob = [
        &BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes()[..],
        &NUMBER.to_le_bytes(),
        &point,
    ]
    .concat();
    let mut handle = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the blob is a BCRYPT_ECCKEY_BLOB with its two numbers after it, as the type
    // asks for; the key is destroyed once, after its last use, and only if it was made.
    unsafe {
        let made = BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            None,
            BCRYPT_ECCPUBLIC_BLOB,
            &mut handle,
            &blob,
            0,
        );
        if made.is_err() {
            return false;
        }
        let good = BCryptVerifySignature(handle, None, &hash, &signature, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(handle);
        good
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From RFC 6979, A.2.5: the curve P-256 with SHA-256 and the message "sample".
    const KEY: &str = "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6\
                       7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299";
    const SIGNATURE: &str = "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716\
                             f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8";

    #[test]
    fn a_published_signature_is_good_for_its_text_only() {
        assert!(is_signed_by(KEY, b"sample", SIGNATURE));
        assert!(!is_signed_by(KEY, b"samplf", SIGNATURE));
        assert!(!is_signed_by(
            KEY,
            b"sample",
            &SIGNATURE.replace("efd4", "efd5")
        ));
        assert!(!is_signed_by(
            &KEY.replace("60fe", "60ff"),
            b"sample",
            SIGNATURE
        ));
        assert!(!is_signed_by("", b"sample", SIGNATURE));
        assert!(!is_signed_by(KEY, b"sample", ""));
    }

    #[test]
    fn a_published_hash_comes_out() {
        let of_abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256(b"abc").map(|h| h.to_vec()), unhex(of_abc));
    }

    #[test]
    fn only_hex_digits_are_hex() {
        assert_eq!(unhex(" 00ff\r\n"), Some(vec![0, 255]));
        for not_hex in ["0", "0g", "+1", "é"] {
            assert_eq!(unhex(not_hex), None, "{not_hex}");
        }
    }
}
