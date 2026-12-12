
# AES-256-GCM handed to the host, for a wasm32-wasi program
# (ROUNDHOUSE_WASI=1). wasm32-wasi has no libcrypto, and Rails seals the
# session cookie with this cipher, so without it every request raised.
# The host import `spinel_host.aes_gcm` runs the cipher (node:crypto on
# Cloudflare Workers). Every value crosses as base64 text, so a NUL byte
# in a key or a ciphertext cannot cut a C string short.
module HostCrypto
  ffi_source <<~C
    __attribute__((import_module("spinel_host"), import_name("aes_gcm")))
    extern int spinel_host_aes_gcm(int op, const char *key, int key_len, const char *iv, int iv_len,
                                   const char *in, int in_len, char *out, int out_cap);

    static char sp_aes_key[128];
    static char sp_aes_iv[128];
    static char sp_aes_in[1048576];
    static char sp_aes_out[1048576];

    int sp_aes_run(int op, const char *key, int key_len, const char *iv, int iv_len, const char *in, int in_len) {
      int i, n;
      sp_aes_out[0] = 0;
      if (key_len < 0 || key_len > 127 || iv_len < 0 || iv_len > 127) return -1;
      if (in_len < 0 || in_len > 1048575) return -1;
      for (i = 0; i < key_len; i++) sp_aes_key[i] = key[i];
      for (i = 0; i < iv_len; i++) sp_aes_iv[i] = iv[i];
      for (i = 0; i < in_len; i++) sp_aes_in[i] = in[i];
      n = spinel_host_aes_gcm(op, sp_aes_key, key_len, sp_aes_iv, iv_len, sp_aes_in, in_len, sp_aes_out, 1048575);
      if (n < 0 || n > 1048575) { sp_aes_out[0] = 0; return -1; }
      sp_aes_out[n] = 0;
      return n;
    }

    const char *sp_aes_out_text(void) { return sp_aes_out; }
  C
  ffi_func :sp_aes_run, [:int, :str, :int, :str, :int, :str, :int], :int
  ffi_func :sp_aes_out_text, [], :str

  # Ciphertext followed by the 16-byte tag, as OpenSSL's update + final + auth_tag.
  def self.seal(key, iv, plain)
    run(0, key, iv, plain)
  end

  # The plaintext, or "" when the tag does not authenticate.
  def self.open(key, iv, sealed)
    run(1, key, iv, sealed)
  end

  def self.run(op, key, iv, data)
    k = Base64.strict_encode64(key)
    v = Base64.strict_encode64(iv)
    d = Base64.strict_encode64(data)
    n = HostCrypto.sp_aes_run(op, k, k.bytesize, v, v.bytesize, d, d.bytesize)
    return "" if n < 0
    Base64.strict_decode64(HostCrypto.sp_aes_out_text + "")
  end
end
