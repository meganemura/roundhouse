//! Single-thread stand-ins for a wasm32-wasi Spinel program.
//!
//! Spinel refuses `Thread`, `Mutex`, `Queue`, and `ConditionVariable`
//! on wasm32-wasi, and `Fiber.new` cannot allocate a fiber stack there.
//! The native spinel binary still uses those names. Set
//! `ROUNDHOUSE_WASI=1` while emitting `--target spinel` to rewrite the
//! constructors and to tolerate the scheduler's fiber seed failing.
//! The same flag swaps Net::HTTP and OpenSSL for stand-ins: Spinel's
//! net package starts a Thread through its timeout package, and its
//! openssl package has no wasm32-wasi object.

const WASM_SLOT: &str = include_str!("../../runtime/spinel/wasm_slot.rb");
// In runtime/spinel/wasi/: walk_flat copies only runtime/spinel/*.rb, and
// ruby_sources skips wasi/, so no tree emits these or resolves names by them.
const NET_HTTP_WASI: &str = include_str!("../../runtime/spinel/wasi/net_http.rb");
const OPENSSL_WASI: &str = include_str!("../../runtime/spinel/wasi/openssl.rb");

// Spinel's openssl package is glue over the system libssl and has no
// wasm32-wasi object, so the link fails on any file that requires it.
const OPENSSL_REQUIRES: &[&str] = &["require \"openssl\"\n", "require 'openssl'\n"];

// `concat!` keeps the indentation. A `\` line continuation in a string
// drops the following line's leading spaces, so the seed would not match.
const FIBER_SEED: &str = concat!(
    "      @sched_fibers   = [Tep::FiberSlot.new(Fiber.new { Tep.seed_fiber_noop })]\n",
    "      @sched_fibers.pop\n",
);

const FIBER_SEED_RESCUE: &str = concat!(
    "      # wasm32-wasi has no fiber stacks: Fiber.new raises FiberError.\n",
    "      # The seed only pins the array's element type, then is dropped.\n",
    "      @sched_fibers = []\n",
    "      begin\n",
    "        @sched_fibers << Tep::FiberSlot.new(Fiber.new { Tep.seed_fiber_noop })\n",
    "        @sched_fibers.pop\n",
    "      rescue FiberError\n",
    "        nil\n",
    "      end\n",
);

const AES_RAISES: &[(&str, &str)] = &[
    (
        concat!(
            "  def self.aes_256_gcm_encrypt(key, iv, plain)\n",
            "    c = OpenSSL::Cipher.new(\"aes-256-gcm\")\n",
            "    c.encrypt\n",
            "    c.key = key\n",
            "    c.iv = iv\n",
            "    c.auth_data = \"\"\n",
            "    ct = c.update(plain) + c.final\n",
            "    ct + c.auth_tag\n",
            "  end\n",
        ),
        concat!(
            "  def self.aes_256_gcm_encrypt(_key, _iv, _plain)\n",
            "    raise NotImplementedError, \"cookies.encrypted / MessageEncryptor AES-256-GCM is not implemented on wasm32-wasi\"\n",
            "  end\n",
        ),
    ),
    (
        concat!(
            "  def self.aes_256_gcm_decrypt(key, iv, ct, tag)\n",
            "    return \"\" if tag.bytesize != 16\n",
            "    c = OpenSSL::Cipher.new(\"aes-256-gcm\")\n",
            "    c.decrypt\n",
            "    c.key = key\n",
            "    c.iv = iv\n",
            "    c.auth_tag = tag\n",
            "    c.auth_data = \"\"\n",
            "    begin\n",
            "      c.update(ct) + c.final\n",
            "    rescue OpenSSL::CipherError\n",
            "      \"\"\n",
            "    end\n",
            "  end\n",
        ),
        concat!(
            "  def self.aes_256_gcm_decrypt(_key, _iv, _ct, _tag)\n",
            "    raise NotImplementedError, \"cookies.encrypted / MessageEncryptor AES-256-GCM is not implemented on wasm32-wasi\"\n",
            "  end\n",
        ),
    ),
];

const REPLACEMENTS: &[(&str, &str)] = &[
    ("Thread.current", "WasmSlot.bag"),
    ("Thread.new", "WasmSlot.spawn"),
    ("Thread.pass", "nil"),
    ("Mutex.new", "WasmSlot.lock"),
    ("ConditionVariable.new", "WasmSlot.cv"),
    ("Queue.new", "WasmSlot.queue"),
];

pub fn apply_if_requested(files: &mut Vec<(String, String)>) {
    if !env_flag("ROUNDHOUSE_WASI") {
        return;
    }
    apply(files);
}

pub fn apply(files: &mut Vec<(String, String)>) {
    for (path, content) in files.iter_mut() {
        if !path.ends_with(".rb") {
            continue;
        }
        if path == "runtime/wasm_slot.rb" {
            continue;
        }
        for (from, to) in REPLACEMENTS {
            if content.contains(from) {
                *content = content.replace(from, to);
            }
        }
        if content.contains(FIBER_SEED) {
            *content = content.replace(FIBER_SEED, FIBER_SEED_RESCUE);
        }
        // `require "timeout"` splices Spinel's timeout package, which
        // starts a Thread. The in-tree port next to this file does not.
        if path.starts_with("runtime/") && content.contains("require \"timeout\"") {
            *content = content.replace("require \"timeout\"", "require_relative \"timeout\"");
        }
        // `require "openssl"` links libssl. wasm32-wasi has no such
        // library. Signed cookies use sp_crypto. cookies.encrypted and
        // MessageEncryptor call the AES methods, which raise instead of
        // returning empty ciphertext.
        // Every file loses the require; boot loads `runtime/openssl_wasi`,
        // which keeps the names a rescue clause or a setting spells.
        for require in OPENSSL_REQUIRES {
            if content.contains(require) {
                *content = content.replace(require, "");
            }
        }
        if path == "runtime/message_digest.rb" {
            for (from, to) in AES_RAISES {
                if content.contains(from) {
                    *content = content.replace(from, to);
                }
            }
        }
        // The reopen over Spinel's net package pulls in that package's
        // `require "timeout"` (a Thread) and `require "openssl"`. There is
        // no outbound socket on wasm32-wasi, so the client never connects.
        if path == "runtime/net_http.rb" {
            *content = NET_HTTP_WASI.to_string();
        }
        if path == "boot.rb" && !content.contains("runtime/wasm_slot") {
            let needle = "require_relative \"runtime/sqlite_adapter\"\n";
            if let Some(at) = content.find(needle) {
                content.insert_str(
                    at,
                    "require_relative \"runtime/openssl_wasi\"\nrequire_relative \"runtime/wasm_slot\"\n",
                );
            }
        }
    }
    if !files.iter().any(|(path, _)| path == "runtime/wasm_slot.rb") {
        files.push(("runtime/wasm_slot.rb".to_string(), WASM_SLOT.to_string()));
    }
    if !files.iter().any(|(path, _)| path == "runtime/openssl_wasi.rb") {
        files.push(("runtime/openssl_wasi.rb".to_string(), OPENSSL_WASI.to_string()));
    }
}

fn env_flag(name: &str) -> bool {
    matches!(std::env::var(name).ok().as_deref(), Some("1") | Some("true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_concurrency_constructors_and_keeps_threaded_names() {
        let mut files = vec![
            (
                "runtime/thread_state.rb".to_string(),
                "bag = Thread.current\nThread.new { 1 }\nThread.pass\nMutex.new\nConditionVariable.new\nQueue.new\nclass Threaded; end\nTep::Server::Threaded\n".to_string(),
            ),
            (
                "runtime/tep/app.rb".to_string(),
                format!("before\n{FIBER_SEED}after\n"),
            ),
            (
                "boot.rb".to_string(),
                "require_relative \"runtime/sqlite_adapter\"\n".to_string(),
            ),
            (
                "runtime/active_storage_previewer.rb".to_string(),
                "require \"timeout\"\n".to_string(),
            ),
            (
                "runtime/message_digest.rb".to_string(),
                "require \"openssl\"\n  def self.aes_256_gcm_encrypt(key, iv, plain)\n    c = OpenSSL::Cipher.new(\"aes-256-gcm\")\n    c.encrypt\n    c.key = key\n    c.iv = iv\n    c.auth_data = \"\"\n    ct = c.update(plain) + c.final\n    ct + c.auth_tag\n  end\n  def self.aes_256_gcm_decrypt(key, iv, ct, tag)\n    return \"\" if tag.bytesize != 16\n    c = OpenSSL::Cipher.new(\"aes-256-gcm\")\n    c.decrypt\n    c.key = key\n    c.iv = iv\n    c.auth_tag = tag\n    c.auth_data = \"\"\n    begin\n      c.update(ct) + c.final\n    rescue OpenSSL::CipherError\n      \"\"\n    end\n  end\n".to_string(),
            ),
        ];
        apply(&mut files);
        let state = &files[0].1;
        assert!(!state.contains("Thread.current"));
        assert!(!state.contains("Thread.new"));
        assert!(!state.contains("Thread.pass"));
        assert!(state.contains("\nnil\n") || state.contains("nil\n"));
        assert!(!state.contains("Mutex.new"));
        assert!(!state.contains("ConditionVariable.new"));
        assert!(!state.contains("Queue.new"));
        assert!(state.contains("WasmSlot.bag"));
        assert!(state.contains("WasmSlot.spawn"));
        assert!(state.contains("class Threaded"));
        assert!(state.contains("Tep::Server::Threaded"));
        assert!(files[1].1.contains("rescue FiberError"));
        assert!(!files[1].1.contains(FIBER_SEED));
        assert!(files[2].1.starts_with("require_relative \"runtime/openssl_wasi\"\nrequire_relative \"runtime/wasm_slot\"\n"));
        assert_eq!(files[3].1, "require_relative \"timeout\"\n");
        assert!(!files[4].1.contains("require \"openssl\""));
        assert!(!files[4].1.contains("OpenSSL::Cipher"));
        assert!(files[4].1.contains("NotImplementedError"));
        assert!(files[4].1.contains("cookies.encrypted / MessageEncryptor"));
        assert!(files.iter().any(|(path, body)| path == "runtime/wasm_slot.rb" && body.contains("module WasmSlot")));
    }

    #[test]
    fn swaps_net_http_and_openssl_for_stand_ins() {
        let mut files = vec![
            (
                "runtime/net_http.rb".to_string(),
                "require \"openssl\"\nrequire \"net/http\"\n".to_string(),
            ),
            (
                "app/models/sponge.rb".to_string(),
                "require \"openssl\"\nrequire 'openssl'\nOpenSSL::SSL::VERIFY_PEER\n".to_string(),
            ),
            (
                "boot.rb".to_string(),
                "require_relative \"runtime/sqlite_adapter\"\n".to_string(),
            ),
        ];
        apply(&mut files);
        assert!(!files[0].1.contains("require \"net/http\""));
        assert!(files[0].1.contains("raise SocketError"));
        assert_eq!(files[1].1, "OpenSSL::SSL::VERIFY_PEER\n");
        assert!(files[2].1.starts_with(
            "require_relative \"runtime/openssl_wasi\"\nrequire_relative \"runtime/wasm_slot\"\n"
        ));
        let openssl = files
            .iter()
            .find(|(path, _)| path == "runtime/openssl_wasi.rb")
            .map(|(_, body)| body.as_str())
            .unwrap_or("");
        assert!(openssl.contains("class SSLError"));
        assert!(openssl.contains("SecureRandom.random_bytes"));
    }

    #[test]
    fn unset_flag_does_not_rewrite() {
        let mut files = vec![("boot.rb".to_string(), "Thread.current\n".to_string())];
        apply_if_requested(&mut files);
        assert_eq!(files.len(), 1);
        assert!(files[0].1.contains("Thread.current"));
    }
}
