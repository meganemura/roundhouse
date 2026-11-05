# frozen_string_literal: true
# Net::HTTP for a wasm32-wasi program, where no outbound connection
# exists. Spinel's net package needs its timeout package, which starts a
# Thread, and OpenSSL, which links libssl; wasm32-wasi has neither. This
# file keeps the names a Rails app writes against (the client, the
# request classes, the response hierarchy, the error classes), and every
# request raises SocketError before any connection. A caller that
# rescues network errors (Lobsters' Sponge#try_fetch) takes its
# no-response path. A host fetch bridge can replace `do_start` later.

require "socket"

module Net
  class ProtocolError < StandardError
  end

  class HTTPBadResponse < StandardError
  end

  class OpenTimeout < StandardError
  end

  class ReadTimeout < StandardError
  end

  class HTTPResponse
    attr_reader :code, :body

    def initialize(code, body)
      @code = code
      @body = body
      @fields = {}
    end

    def [](name)
      @fields[name.downcase]
    end

    def get_fields(name)
      value = @fields[name.downcase]
      value ? [value] : nil
    end
  end

  class HTTPSuccess < HTTPResponse
  end

  class HTTPOK < HTTPSuccess
  end

  class HTTPRedirection < HTTPResponse
  end

  class HTTPGenericRequest
    attr_reader :path
    attr_accessor :body

    def initialize(path, headers = nil)
      @path = path
      @headers = headers || {}
      @body = nil
    end

    def [](name)
      @headers[name]
    end

    def []=(name, value)
      @headers[name] = value
    end
  end

  class HTTP
    class Get < HTTPGenericRequest
    end

    class Post < HTTPGenericRequest
    end

    class Put < HTTPGenericRequest
    end

    class Patch < HTTPGenericRequest
    end

    class Delete < HTTPGenericRequest
    end

    attr_accessor :address, :port, :use_ssl, :verify_mode, :open_timeout, :read_timeout

    def self.start(address, port = nil, *_args, **_opts)
      http = new(address, port)
      http.start { |started| yield started }
    end

    def initialize(address, port = nil)
      @address = address
      @port = port
      @use_ssl = false
      @verify_mode = nil
      @open_timeout = nil
      @read_timeout = nil
    end

    def set_debug_output(_io)
      nil
    end

    def use_ssl?
      @use_ssl
    end

    def start
      do_start
      return yield(self) if block_given?
      self
    end

    def finish
      do_finish
    end

    def request(req, body = nil)
      do_start
      HTTPResponse.new("599", nil)
    end

    def get(path, headers = nil)
      request(Get.new(path, headers))
    end

    def delete(path, headers = nil)
      request(Delete.new(path, headers))
    end

    def head(path, headers = nil)
      request(Get.new(path, headers))
    end

    def post(path, data, headers = nil)
      request(Post.new(path, headers), data)
    end

    def put(path, data = nil, headers = nil)
      request(Put.new(path, headers), data)
    end

    def patch(path, data = nil, headers = nil)
      request(Patch.new(path, headers), data)
    end

    def do_start
      raise SocketError, "no outbound HTTP on wasm32-wasi: #{@address}"
    end

    def do_finish
      nil
    end
  end
end
