# frozen_string_literal: true
# The OpenSSL names a Rails app reaches when no libssl links, as on
# wasm32-wasi. Spinel's openssl package is glue over the system libssl
# and has no wasm32-wasi object. Random bytes come from SecureRandom,
# which draws from the WASI random_get import. The error classes and the
# verify modes exist so a rescue clause or a setting still names them.
# Anything that needs the real library (ciphers, keys, TLS) is absent,
# and a call to it stops the build as an unknown method.
require "securerandom"

module OpenSSL
  class OpenSSLError < StandardError
  end

  class CipherError < OpenSSLError
  end

  class Cipher
    class CipherError < OpenSSL::OpenSSLError
    end
  end

  module SSL
    VERIFY_NONE = 0
    VERIFY_PEER = 1

    class SSLError < OpenSSL::OpenSSLError
    end
  end

  module Random
    def self.random_bytes(n)
      SecureRandom.random_bytes(n)
    end
  end
end
