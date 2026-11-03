# RH/1 entry for a Roundhouse spinel module.
# Wire format: one request per process. Field lines are "NAME value"
# (a single space, no colon). The response is a CGI Status: block.
#
# Splice this file into main.rb in place of the Tep::Server tail when
# ROUNDHOUSE_CGI=1. Tests set $roundhouse_cgi_library_only so requiring
# the file does not run the tail.

require "stringio"

module Roundhouse
  module Cgi
    LIMITS = {
      header_block: 32768,
      name: 256,
      value: 8192,
      fields: 128,
    }.freeze

    FIXED = %w[
      REQUEST_METHOD SCRIPT_NAME PATH_INFO QUERY_STRING
      SERVER_NAME SERVER_PORT SERVER_PROTOCOL rack.url_scheme CONTENT_LENGTH
    ].freeze

    class ProtocolError < StandardError
      attr_reader :status

      def initialize(status, message)
        super(message)
        @status = status
      end
    end

    def self.parse_request(bytes)
      raw = bytes.to_s.b
      split = raw.index("\r\n\r\n".b)
      raise ProtocolError.new(400, "CGI request has no header block") if split.nil?
      raise ProtocolError.new(431, "CGI header block exceeds 32768 octets") if split > LIMITS[:header_block]

      head = raw.byteslice(0, split)
      lines = head.split("\r\n".b, -1)
      raise ProtocolError.new(400, "CGI request version is not RH/1") unless lines[0] == "RH/1".b
      fields = lines.drop(1)
      raise ProtocolError.new(431, "too many CGI fields") if fields.length > LIMITS[:fields]

      values = {}
      fields.each do |line|
        space = line.index(" ".b)
        raise ProtocolError.new(400, "CGI field has no value separator") if space.nil? || space <= 0
        name = line.byteslice(0, space)
        value = line.byteslice(space + 1, line.bytesize - space - 1)
        raise ProtocolError.new(400, "CGI field name is not a token") unless name.match?(/\A[A-Za-z0-9_.]+\z/)
        raise ProtocolError.new(431, "CGI field name is too long") if name.bytesize > LIMITS[:name]
        raise ProtocolError.new(431, "CGI field value is too long") if value.bytesize > LIMITS[:value]
        if name == "HTTP_CONTENT_TYPE".b || name == "HTTP_CONTENT_LENGTH".b
          raise ProtocolError.new(400, "#{name} is not a request field")
        end
        raise ProtocolError.new(400, "duplicate CGI field #{name}") if values.key?(name)
        unless name.start_with?("HTTP_".b) || name == "CONTENT_TYPE".b || FIXED.include?(name)
          raise ProtocolError.new(400, "unknown CGI field #{name}")
        end
        values[name] = value
      end

      body = raw.byteslice(split + 4, raw.bytesize - split - 4)
      length = utf8!(values, "CONTENT_LENGTH")
      raise ProtocolError.new(400, "CONTENT_LENGTH is not decimal") unless length.match?(/\A\d+\z/)
      raise ProtocolError.new(400, "CONTENT_LENGTH does not match the body") if length.to_i != body.bytesize

      {
        method: utf8!(values, "REQUEST_METHOD"),
        script_name: utf8!(values, "SCRIPT_NAME"),
        path_info: utf8!(values, "PATH_INFO"),
        query_string: utf8!(values, "QUERY_STRING"),
        server_name: utf8!(values, "SERVER_NAME"),
        server_port: utf8!(values, "SERVER_PORT"),
        server_protocol: utf8!(values, "SERVER_PROTOCOL"),
        scheme: utf8!(values, "rack.url_scheme"),
        content_type: values["CONTENT_TYPE".b],
        headers: values.select { |name, _| name.start_with?("HTTP_".b) },
        body: body,
      }
    end

    # Rack SPEC keys the adapter owns, plus the meta-variables from the wire.
    # rack.input is the body. Hijack is unavailable on this target.
    def self.to_rack(message)
      env = {
        "REQUEST_METHOD" => message[:method],
        "SCRIPT_NAME" => message[:script_name],
        "PATH_INFO" => message[:path_info],
        "QUERY_STRING" => message[:query_string],
        "SERVER_NAME" => message[:server_name],
        "SERVER_PORT" => message[:server_port],
        "SERVER_PROTOCOL" => message[:server_protocol],
        "rack.url_scheme" => message[:scheme],
        "CONTENT_LENGTH" => message[:body].bytesize.to_s,
        "rack.input" => StringIO.new(message[:body]),
        "rack.errors" => $stderr,
        "rack.version" => [1, 3],
        "rack.multithread" => false,
        "rack.multiprocess" => false,
        "rack.run_once" => true,
        "rack.hijack?" => false,
      }
      env["CONTENT_TYPE"] = message[:content_type] if message[:content_type]
      message[:headers].each { |name, value| env[name] = value }
      env
    end

    # CGI response. `headers` is a list of pairs so Set-Cookie is not merged.
    def self.write_response(io, status, headers, body, reason = nil)
      head = +"Status: #{status}"
      head << " #{reason}" if reason && !reason.empty?
      head << "\r\n"
      headers.each do |name, value|
        next if name.to_s.downcase == "status"
        text = value.to_s
        raise ProtocolError.new(502, "response header value contains CR or LF") if text.include?("\r") || text.include?("\n")
        raise ProtocolError.new(502, "response header value exceeds 8192 octets") if text.bytesize > LIMITS[:value]
        head << "#{name}: #{text}\r\n"
      end
      raise ProtocolError.new(502, "CGI response header block exceeds 32768 octets") if head.bytesize > LIMITS[:header_block]
      head << "\r\n"
      io.write(head)
      io.write(body.to_s)
    end

    def self.utf8!(values, name)
      value = values[name.b]
      raise ProtocolError.new(400, "missing #{name}") if value.nil?
      copy = value.dup
      copy.force_encoding(Encoding::UTF_8)
      raise ProtocolError.new(400, "#{name} is not UTF-8") unless copy.valid_encoding?
      copy
    end
  end
end

# Fill a Tep::Request from the Rack env. PATH_INFO is already decoded.
# QUERY_STRING is raw. HTTP_* names become the downcased header names
# the rest of Tep reads (HTTP_COOKIE -> "cookie").
module Tep
  class Request
    def self.from_rack(env, body)
      req = Request.new
      req.verb = env["REQUEST_METHOD"].to_s
      path = env["PATH_INFO"].to_s
      path = "/" if path.length == 0
      req.path = path
      query = env["QUERY_STRING"].to_s
      req.raw_query = query
      if query.length > 0
        req.raw_path = path + "?" + query
      else
        req.raw_path = path
      end
      version = env["SERVER_PROTOCOL"].to_s
      req.http_version = version.length > 0 ? version : "HTTP/1.1"
      req.query = Url.parse_query(query)
      req.query.each do |key, value|
        req.req_params[key] = value
      end
      if env["CONTENT_TYPE"]
        req.req_headers["content-type"] = env["CONTENT_TYPE"].to_s
      end
      req.req_headers["content-length"] = env["CONTENT_LENGTH"].to_s
      host = env["SERVER_NAME"].to_s
      port = env["SERVER_PORT"].to_s
      if port.length > 0 && port != "80" && port != "443"
        host = host + ":" + port
      end
      req.req_headers["host"] = host
      env.each do |key, value|
        next unless key.to_s.start_with?("HTTP_")
        header = key.to_s.sub(/\AHTTP_/, "").tr("_", "-").downcase
        req.req_headers[header] = value.to_s
      end
      cookie_blob = req.req_headers["cookie"].to_s
      if cookie_blob.length > 0
        cookie_blob.split(";").each do |pair|
          eq = pair.index("=")
          if !eq.nil? && eq > 0
            cname = pair[0, eq].strip
            cvalue = pair[eq + 1, pair.length - eq - 1].strip
            req.cookies[cname] = Url.unescape(cvalue)
          end
        end
      end
      req.raw_body = body.to_s
      req.remote_host = env["SERVER_NAME"].to_s
      # Rack SCRIPT_NAME is the mount prefix. "/" and a trailing slash
      # are the root, which route helpers spell as no prefix at all.
      script = env["SCRIPT_NAME"].to_s
      if script.end_with?("/")
        script = script.chomp("/")
      end
      req.script_name = script
      req
    end
  end
end

unless $roundhouse_cgi_library_only
  begin
    message = Roundhouse::Cgi.parse_request(STDIN.binmode.read)
  rescue Roundhouse::Cgi::ProtocolError => e
    Roundhouse::Cgi.write_response(STDOUT, e.status, [], e.message)
    exit(0)
  end
  env = Roundhouse::Cgi.to_rack(message)
  Main.configure_default_adapter!
  req = Tep::Request.from_rack(env, message[:body])
  req.parse_body_params
  res = Tep::Response.new
  begin
    Db.with_connection { Main.dispatch(req, res) }
  rescue => e
    res.status = 500
    res.body = e.message.to_s
  end
  reason = "OK"
  reason = "Created" if res.status == 201
  reason = "Found" if res.status == 302 || res.status == 303
  reason = "Not Found" if res.status == 404
  reason = "Unprocessable Entity" if res.status == 422
  reason = "Internal Server Error" if res.status == 500
  headers = []
  if res.body.length > 0 && !res.headers.key?("Content-Type")
    headers << ["Content-Type", "text/html; charset=utf-8"]
  end
  res.headers.each do |key, value|
    headers << [key, value] unless key.to_s.downcase == "set-cookie"
  end
  res.set_cookies.each do |line|
    headers << ["Set-Cookie", line] if line.length > 0
  end
  Roundhouse::Cgi.write_response(STDOUT, res.status, headers, res.body, reason)
end
