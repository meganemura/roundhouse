# frozen_string_literal: true
# Turbo Stream broadcasts handed to the host, for a wasm32-wasi program
# (ROUNDHOUSE_WASI=1). A Workers run serves one request and ends, so it
# holds no WebSocket and has no Cable registry to publish into. Here each
# broadcast goes to the host import `spinel_host.broadcast` with its
# stream name and the message JSON, written as Rails writes it. The host
# keeps the sockets (a Durable Object per stream on Cloudflare) and wraps
# the message in each subscriber's identifier.

module HostCable
  ffi_source <<~C
    __attribute__((import_module("spinel_host"), import_name("broadcast")))
    extern int spinel_host_broadcast(const char *stream, int stream_len, const char *json, int json_len);

    static char sp_cable_stream[1024];
    static char sp_cable_in[1048576];

    int sp_cable_send(const char *stream, int stream_len, const char *json, int json_len) {
      int i;
      if (stream_len < 0 || stream_len > 1024) return -1;
      if (json_len < 0 || json_len > 1048576) return -1;
      for (i = 0; i < stream_len; i++) sp_cable_stream[i] = stream[i];
      for (i = 0; i < json_len; i++) sp_cable_in[i] = json[i];
      return spinel_host_broadcast(sp_cable_stream, stream_len, sp_cable_in, json_len);
    }
  C
  ffi_func :sp_cable_send, [:str, :int, :str, :int], :int

  class Transport
    def broadcast(stream, fragment)
      # The same text Cable::Transport publishes: ActiveSupport::JSON
      # escapes `<`, `>` and `&` inside strings, plain JSON.generate does not.
      json = JsonBuilder.escape_html_entities(JSON.generate(fragment))
      # A broadcast the host refuses is lost, as one to a stream nobody
      # subscribes to is lost. The request that made it still succeeds.
      HostCable.sp_cable_send(stream, stream.bytesize, json, json.bytesize)
      nil
    end
  end
end

Broadcasts.set_transport(HostCable::Transport.new)
