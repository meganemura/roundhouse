//! AES-256-GCM goes to the host in a wasm32-wasi program.
//!
//! With `ROUNDHOUSE_WASI=1` there is no libcrypto, so
//! `MessageDigest.aes_256_gcm_encrypt` and `_decrypt` had no cipher, and
//! the session cookie, which Rails seals with AES-256-GCM, failed every
//! request. This pass rewrites both methods in
//! `runtime/message_digest.rb` to call `HostCrypto`, appended to the
//! same file so it is defined wherever the digest is, and HostCrypto calls
//! the host import `spinel_host.aes_gcm`.

const HOST_CRYPTO: &str = include_str!("../../runtime/spinel/wasi/host_crypto.rb");
const PATH: &str = "runtime/message_digest.rb";

const ENCRYPT: &str = "  def self.aes_256_gcm_encrypt(";
const DECRYPT: &str = "  def self.aes_256_gcm_decrypt(";
const ENCRYPT_BY_HOST: &str = "  def self.aes_256_gcm_encrypt(key, iv, plain)\n    HostCrypto.seal(key, iv, plain)\n  end\n";
const DECRYPT_BY_HOST: &str = "  def self.aes_256_gcm_decrypt(key, iv, ct, tag)\n    return \"\" if tag.bytesize != 16\n    HostCrypto.open(key, iv, ct + tag)\n  end\n";

pub fn apply_if_requested(files: &mut [(String, String)]) {
    if !matches!(std::env::var("ROUNDHOUSE_WASI").ok().as_deref(), Some("1") | Some("true")) {
        return;
    }
    apply(files);
}

pub fn apply(files: &mut [(String, String)]) {
    let Some((_, content)) = files.iter_mut().find(|(path, _)| path == PATH) else {
        return;
    };
    if content.contains("module HostCrypto") {
        return;
    }
    replace_method(content, ENCRYPT, ENCRYPT_BY_HOST);
    replace_method(content, DECRYPT, DECRYPT_BY_HOST);
    if !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(HOST_CRYPTO);
}

/// The method from its `def` line through the first `  end` line after
/// it. Both cipher methods are flat at that indent, whichever body an
/// earlier pass left them with.
fn replace_method(content: &mut String, head: &str, with: &str) {
    let Some(start) = content.find(head) else { return };
    let Some(rel) = content[start..].find("\n  end\n") else { return };
    let end = start + rel + "\n  end\n".len();
    content.replace_range(start..end, with);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_cipher_methods_call_the_host() {
        let digest = "module MessageDigest\n  def self.aes_256_gcm_encrypt(_key, _iv, _plain)\n    raise NotImplementedError, \"no\"\n  end\n\n  def self.aes_256_gcm_decrypt(key, iv, ct, tag)\n    return \"\" if tag.bytesize != 16\n    begin\n      x\n    rescue E\n      \"\"\n    end\n  end\nend\n";
        let mut files = vec![(PATH.to_string(), digest.to_string())];
        apply(&mut files);
        let out = &files[0].1;
        assert!(out.contains("HostCrypto.seal(key, iv, plain)"));
        assert!(out.contains("HostCrypto.open(key, iv, ct + tag)"));
        assert!(!out.contains("NotImplementedError"));
        assert!(!out.contains("rescue E"));
        assert!(out.contains("import_name(\"aes_gcm\")"));
        apply(&mut files);
        assert_eq!(files[0].1.matches("module HostCrypto").count(), 1, "a second pass adds nothing");
    }
}
