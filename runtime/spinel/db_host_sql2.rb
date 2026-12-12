require_relative "active_support_time_parsing"

# Db surface backed by a host import instead of libsqlite3.
#
# SQL/2. Statements still use `spinel_host.sql`
# `(param i32 i32 i32 i32) (result i32)`. The SQL text is copied out
# before that call. The reply is split on "\n" and the tag is line 0:
#
#   S\n<cell>\t<cell>\n.\n<name>\t<name>\n
#                         rows, then a column-name line. The row loop stops
#                         at a line whose text is exactly ".". Cells and
#                         names share one escaping: "\\" is a backslash,
#                         "\t" a tab, "\n" a line feed, "\r" a carriage
#                         return, "\0" a NUL, "\." a dot. A cell whose whole
#                         text is "\N" is SQL NULL. An empty cell is the
#                         empty string, not NULL. Other UTF-8 bytes are
#                         copied unchanged, so a non-ASCII value round-trips.
#                         The name line is present for a zero-row result. A
#                         missing name line is a legacy reply: width comes
#                         from the first row.
#   I\n<rowid>\n             last_insert_rowid, and changes = 1
#   U\n<changes>\n           changes from line 1; a third line, when
#                            present, replaces last_insert_rowid
#   E\n<message>\n           Db raises line 1
#
# There is no W tag. BEGIN, COMMIT, ROLLBACK, SAVEPOINT, and RELEASE
# are not forwarded. HOST_TX_BEGIN, HOST_TX_COMMIT, and HOST_TX_ROLLBACK
# are not sent. The outermost transaction calls
# spinel_host.with_transaction. A nested transaction without
# requires_new yields on the open frame, and ActiveRecord::Rollback
# there does not undo the outer writes. requires_new calls
# spinel_host.with_savepoint. rh_invoke returns 0 when the block
# finishes, 1 for ActiveRecord::Rollback, and -1 after storing any
# other exception. A prepared statement may contain `?`. bind_* stores
# a literal, and the first step? sends the SQL with those literals
# inlined. The I rowid is the one the host assigned. This adapter does
# not invent it from sqlite_sequence or MAX(id).
#
# Emitted only when ROUNDHOUSE_HOST_SQL=2. SQL/1 stays
# runtime/spinel/db_host.rb. The sqlite pool in runtime/db.rb stays
# the default when the variable is unset.

module HostDb
  ffi_source <<~C
    __attribute__((import_module("spinel_host"), import_name("sql")))
    extern int spinel_host_sql(const char *sql, int sql_len, char *out, int out_cap);

    static char sp_sql_in[65536];
    static char sp_sql_buf[65536];

    int sp_sql_exec(const char *sql, int sql_len) {
      int ncopy = sql_len;
      int i;
      int n;
      if (ncopy < 0) ncopy = 0;
      if (ncopy >= (int)sizeof(sp_sql_in)) ncopy = (int)sizeof(sp_sql_in) - 1;
      for (i = 0; i < ncopy; i++) sp_sql_in[i] = sql[i];
      sp_sql_in[ncopy] = 0;
      n = spinel_host_sql(sp_sql_in, ncopy, sp_sql_buf, (int)sizeof(sp_sql_buf) - 1);
      if (n < 0) {
        sp_sql_buf[0] = 0;
        return n;
      }
      if (n >= (int)sizeof(sp_sql_buf)) n = (int)sizeof(sp_sql_buf) - 1;
      sp_sql_buf[n] = 0;
      return n;
    }

    const char *sp_sql_result(void) { return sp_sql_buf; }

    __attribute__((import_module("spinel_host"), import_name("with_transaction")))
    extern int spinel_host_with_transaction(int callback_id);

    __attribute__((import_module("spinel_host"), import_name("with_savepoint")))
    extern int spinel_host_with_savepoint(int callback_id);

    static int (*sp_rh_invoke_fn)(int);

    void sp_rh_set_invoke(int (*fn)(int)) { sp_rh_invoke_fn = fn; }

    int sp_with_transaction(int callback_id) {
      return spinel_host_with_transaction(callback_id);
    }

    int sp_with_savepoint(int callback_id) {
      return spinel_host_with_savepoint(callback_id);
    }

    /* SPINEL_LINK: -Wl,--export=rh_invoke */
    __attribute__((export_name("rh_invoke")))
    int rh_invoke(int callback_id) {
      if (!sp_rh_invoke_fn) return -1;
      return sp_rh_invoke_fn(callback_id);
    }
  C
  ffi_callback :invoke_cb, [:int], :int
  ffi_func :sp_sql_exec, [:str, :int], :int
  ffi_func :sp_sql_result, [], :str
  ffi_func :sp_rh_set_invoke, [:invoke_cb], :void
  ffi_func :sp_with_transaction, [:int], :int
  ffi_func :sp_with_savepoint, [:int], :int
end
# Keep rh_invoke in the wasm export table.
# SPINEL_LINK: -Wl,--export=rh_invoke


class DbStmt
  def initialize
    @rows = []
    @index = -1
    @sql = ""
    @binds = []
    @ran = false
    @columns = nil
  end

  def rows
    @rows
  end

  def index
    @index
  end

  def index=(value)
    @index = value
  end

  def sql
    @sql
  end

  def sql=(value)
    @sql = value
  end

  def binds
    @binds
  end

  def ran
    @ran
  end

  def ran=(value)
    @ran = value
  end

  def columns
    @columns
  end

  def columns=(value)
    @columns = value
  end
end

module Db
  def self.boot
    return if @booted
    @stmts = []
    @last_id = 0
    @changes = 0
    @leased = false
    @txn_depth = 0
    @booted = true
  end

  def self.configure(_path)
    boot
    0
  end

  # One database and one request per instance: a connection handle is
  # the shared one, as on PostgreSQL (db.rbs).
  def self.connection_slot(_base)
    -1
  end

  def self.enter_slot(_slot, _base)
    nil
  end

  def self.hold_slot(_slot, _base)
    nil
  end

  def self.leave_slot
    nil
  end

  # The relations whose `scoping { }` block runs now, innermost last
  # (relation.rb). Nil until the first push.
  def self._current_scopes
    Thread.current[:ar_current_scopes]
  end

  def self._push_current_scope(scope)
    scopes = Thread.current[:ar_current_scopes]
    if scopes.nil?
      scopes = [scope]
      Thread.current[:ar_current_scopes] = scopes
    else
      scopes << scope
    end
    scopes
  end

  # The host runs each statement on its own; a read snapshot holds
  # nothing open here.
  def self.read_snapshot_begin
    true
  end

  def self.read_snapshot_end
    true
  end

  def self.adapter_name
    "host"
  end

  # As in runtime/spinel/db.rb: bytes no quoted literal can carry are a
  # BLOB literal. A NUL ends the statement text, so D1 refused lobsters'
  # comment insert, whose `confidence_order` is three packed bytes.
  def self.escape_string(s)
    str = s.to_s
    return "X'" + str.unpack1("H*") + "'" if Db.blob_bytes?(str)
    "'" + str.gsub("'", "''") + "'"
  end

  def self.blob_bytes?(str)
    return true if str.include?("\0")
    return !str.valid_encoding? unless str.encoding == Encoding::ASCII_8BIT
    !str.dup.force_encoding("UTF-8").valid_encoding?
  end

  def self.escape_int(n)
    n.to_i.to_s
  end

  def self.escape_bool(b)
    b ? "1" : "0"
  end

  def self.escape_bool_opt(b)
    b.nil? ? "NULL" : escape_bool(b)
  end

  # Nullable writes and `IN (...)` lists. The sqlite pool in db.rb
  # already has these. Model insert/update and eager-load of a has_many
  # call them, so a host adapter that omits them does not link.
  def self.escape_string_opt(s)
    s.nil? ? "NULL" : escape_string(s)
  end

  def self.escape_int_opt(n)
    n.nil? ? "NULL" : escape_int(n)
  end

  def self.escape_float_opt(f)
    f.nil? ? "NULL" : f.to_f.to_s
  end

  def self.escape_int_list(ids)
    return "NULL" if ids.empty?
    ids.map { |i| i.to_i.to_s }.join(", ")
  end

  def self.escape_string_list(ids)
    return "NULL" if ids.empty?
    ids.map { |i| escape_string(i.to_s) }.join(", ")
  end

  def self.database_path
    ""
  end

  def self.close
    0
  end

  # The host keeps no replay cache, so there is nothing to suspend.
  def self.query_cache_begin
    nil
  end

  def self.query_cache_end
    nil
  end

  def self.query_cache_enabled?
    false
  end

  # ActiveRecord's transaction bookkeeping. One request, one instance,
  # so these live on the module. The arrays are seeded and cleared so
  # their element type is fixed before the first push.
  def self._txn_depth
    @ar_txn_depth.nil? ? 0 : @ar_txn_depth
  end

  def self._txn_depth=(value)
    @ar_txn_depth = value
  end

  def self._txn_joinable_bits
    @ar_txn_joinable_bits.nil? ? 0 : @ar_txn_joinable_bits
  end

  def self._txn_joinable_bits=(value)
    @ar_txn_joinable_bits = value
  end

  def self._txn_records
    if @ar_txn_records.nil?
      @ar_txn_records = [ActiveRecord::EnlistedRecord.new(ActiveRecord::Base.new, 0)]
      @ar_txn_records.clear
    end
    @ar_txn_records
  end

  def self._txn_callbacks
    if @ar_txn_callbacks.nil?
      @ar_txn_callbacks = [-> { nil }]
      @ar_txn_callbacks.clear
    end
    @ar_txn_callbacks
  end

  def self._unscoped_tables
    if @ar_unscoped_tables.nil?
      @ar_unscoped_tables = [""]
      @ar_unscoped_tables.clear
    end
    @ar_unscoped_tables
  end

  def self.invoke(sql)
    boot
    n = HostDb.sp_sql_exec(sql, sql.bytesize)
    raise "sql host failed" if n < 0
    HostDb.sp_sql_result
  end

  def self.reply_lines(text)
    lines = text.to_s.split("\n", -1)
    lines.pop if lines.length > 0 && lines[-1] == ""
    lines
  end

  def self.read_write(text)
    lines = reply_lines(text)
    kind = lines[0]
    raise lines[1].to_s if kind == "E"
    if kind == "I"
      @changes = 1
      @last_id = lines[1].to_i
    elsif kind == "U"
      @changes = lines[1].to_i
      @last_id = lines[2].to_i if lines.length > 2
    end
    kind
  end

  def self.txn_word(sql)
    text = sql.to_s.strip.upcase
    text = text.chomp(";").strip
    return "BEGIN" if text == "BEGIN" || text.start_with?("BEGIN ")
    return "COMMIT" if text == "COMMIT" || text == "COMMIT TRANSACTION"
    return "ROLLBACK" if text == "ROLLBACK" || text == "ROLLBACK TRANSACTION"
    return "SAVEPOINT" if text == "SAVEPOINT" || text.start_with?("SAVEPOINT ")
    return "RELEASE" if text == "RELEASE" || text.start_with?("RELEASE ")
    ""
  end

  def self.exec(sql)
    boot
    sql = ActiveRecord::Relation.inline_sql(sql.to_s)
    return 0 if txn_word(sql) != ""
    read_write(invoke(sql))
    0
  end

  def self.callback_stack
    if @callback_stack.nil?
      @callback_stack = [-> { nil }]
      @callback_stack.clear
    end
    @callback_stack
  end

  def self.host_frame?
    boot
    !@host_depth.nil? && @host_depth > 0
  end

  def self.enter_transaction(&block)
    enter_frame(false, block)
  end

  def self.enter_savepoint(&block)
    enter_frame(true, block)
  end

  def self.enter_frame(savepoint, block)
    boot
    callback_stack << block
    id = callback_stack.length - 1
    begin
      code = savepoint ? HostDb.sp_with_savepoint(id) : HostDb.sp_with_transaction(id)
      apply_callback_code(code)
    ensure
      callback_stack.pop
    end
  end

  def self.apply_callback_code(code)
    if code == 0 || code == 1
      nil
    elsif code == -2
      # The host retried the request transaction and every attempt
      # conflicted. Rails maps SQLite3::BusyException to this class.
      raise ActiveRecord::StatementTimeout, "SQLite database is busy"
    else
      err = @pending_error
      @pending_error = nil
      raise err if err
      raise "sql callback failed"
    end
  end

  def self.invoke_callback(callback_id)
    boot
    @host_depth = 0 if @host_depth.nil?
    @host_depth = @host_depth + 1
    begin
      work = callback_stack[callback_id]
      work.call
      0
    rescue ActiveRecord::Rollback
      1
    rescue Exception => e
      @pending_error = e
      -1
    ensure
      @host_depth = @host_depth - 1
    end
  end

  # The host gets the SQL with each bind mark written inline: the
  # marks are \x01 and \x02 bytes, and D1 refuses them as tokens.
  def self.prepare(sql)
    boot
    stmt = DbStmt.new
    stmt.sql = ActiveRecord::Relation.inline_sql(sql.to_s)
    @stmts << stmt
    @stmts.length - 1
  end

  def self.store_bind(stmt, idx, literal)
    cursor = @stmts[stmt]
    while cursor.binds.length < idx
      cursor.binds << "NULL"
    end
    cursor.binds[idx - 1] = literal
    0
  end

  def self.bind_int(stmt, idx, value)
    store_bind(stmt, idx, value.nil? ? "NULL" : value.to_i.to_s)
  end

  def self.bind_int_opt(stmt, idx, value)
    bind_int(stmt, idx, value)
  end

  def self.bind_text(stmt, idx, value)
    store_bind(stmt, idx, value.nil? ? "NULL" : escape_string(value.to_s))
  end

  def self.bind_text_opt(stmt, idx, value)
    bind_text(stmt, idx, value)
  end

  def self.bind_bool(stmt, idx, value)
    if value.nil?
      store_bind(stmt, idx, "NULL")
    elsif value
      store_bind(stmt, idx, "1")
    else
      store_bind(stmt, idx, "0")
    end
  end

  def self.bind_bool_opt(stmt, idx, value)
    bind_bool(stmt, idx, value)
  end

  # Replace `?` outside of quoted literals, in order. The compiler's
  # statements use `?` only as placeholders.
  def self.apply_binds(sql, binds)
    out = +""
    i = 0
    n = 0
    while i < sql.length
      c = sql[i, 1]
      if c == "'"
        out << c
        i = i + 1
        while i < sql.length
          d = sql[i, 1]
          out << d
          i = i + 1
          if d == "'"
            if i < sql.length && sql[i, 1] == "'"
              out << "'"
              i = i + 1
            else
              break
            end
          end
        end
      elsif c == "?"
        lit = n < binds.length ? binds[n] : "NULL"
        out << lit
        n = n + 1
        i = i + 1
      else
        out << c
        i = i + 1
      end
    end
    out
  end

  def self.materialize(stmt)
    cursor = @stmts[stmt]
    return if cursor.ran
    text = invoke(apply_binds(cursor.sql, cursor.binds))
    lines = reply_lines(text)
    if lines[0] == "S"
      read_rows(cursor, lines)
    else
      read_write(text)
    end
    cursor.ran = true
    nil
  end

  def self.read_rows(cursor, lines)
    i = 1
    while i < lines.length && lines[i] != "."
      cursor.rows << lines[i].split("\t", -1)
      i = i + 1
    end
    if lines[i] == "." && i + 1 < lines.length
      cursor.columns = lines[i + 1].split("\t", -1)
    end
    nil
  end

  # A write with a RETURNING clause (`insert_all`). The host runs it
  # and answers S rows, read as `prepare`'s are. `changes` is the number
  # of returned rows. last_insert_rowid does not change. A host that
  # answers I or U has dropped the rows, so this raises instead of
  # returning an empty set.
  def self.exec_returning(sql)
    sql = ActiveRecord::Relation.inline_sql(sql.to_s)
    stmt = prepare(sql)
    cursor = @stmts[stmt]
    lines = reply_lines(invoke(sql))
    kind = lines[0].to_s
    raise lines[1].to_s if kind == "E"
    if kind != "S"
      raise "Db.exec_returning: the host answered " + kind + " without rows for a RETURNING write. " +
        "The host must answer S rows for RETURNING, also inside a host transaction: " + sql
    end
    read_rows(cursor, lines)
    cursor.ran = true
    @changes = cursor.rows.length
    stmt
  end

  def self.step?(stmt)
    materialize(stmt)
    cursor = @stmts[stmt]
    cursor.index = cursor.index + 1
    cursor.index < cursor.rows.length
  end

  # Inverse of the host's cell encoder. "\N" alone is NULL. An empty
  # cell is "". See the S-reply comment above.
  def self.decode_cell(raw)
    return nil if raw.nil? || raw == "\\N"
    out = +""
    i = 0
    while i < raw.length
      c = raw[i, 1]
      if c != "\\"
        out << c
        i += 1
        next
      end
      n = raw[i + 1, 1]
      if n == "\\"
        out << "\\"
      elsif n == "t"
        out << "\t"
      elsif n == "n"
        out << "\n"
      elsif n == "r"
        out << "\r"
      elsif n == "0"
        out << "\0"
      elsif n == "."
        out << "."
      else
        out << (n.nil? ? "\\" : n)
      end
      i += 2
    end
    out
  end

  def self.cell(stmt, i)
    materialize(stmt)
    cursor = @stmts[stmt]
    row = cursor.rows[cursor.index]
    return nil if row.nil?
    decode_cell(row[i])
  end

  def self.column_int(stmt, i)
    text = cell(stmt, i)
    return 0 if text.nil? || text.empty?
    text.to_i
  end

  def self.column_text(stmt, i)
    text = cell(stmt, i)
    text.nil? ? "" : text.to_s
  end

  # NULL is nil. The empty string stays empty, which is what SQLite
  # returns for a text column that is not NULL.
  def self.column_text_opt(stmt, i)
    cell(stmt, i)
  end

  def self.column_int_opt(stmt, i)
    text = cell(stmt, i)
    return nil if text.nil?
    text.to_i
  end

  def self.column_float(stmt, i)
    text = cell(stmt, i)
    return 0.0 if text.nil? || text.empty?
    text.to_f
  end

  def self.column_float_opt(stmt, i)
    text = cell(stmt, i)
    return nil if text.nil?
    text.to_f
  end

  def self.column_bool(stmt, i)
    column_int(stmt, i) != 0
  end

  def self.column_bool_opt(stmt, i)
    text = cell(stmt, i)
    return nil if text.nil?
    text.to_i != 0
  end

  def self.integer_text?(text)
    return false if text.nil? || text.empty?
    i = 0
    i = 1 if text[0, 1] == "-"
    return false if i >= text.length
    while i < text.length
      c = text[i, 1]
      return false if c < "0" || c > "9"
      i += 1
    end
    true
  end

  def self.column_value(stmt, i)
    text = cell(stmt, i)
    return text.to_i if integer_text?(text)
    text
  end

  def self.column_count(stmt)
    materialize(stmt)
    cursor = @stmts[stmt]
    cols = cursor.columns
    return cols.length unless cols.nil?
    return 0 if cursor.rows.empty?
    cursor.rows[0].length
  end

  def self.column_name(stmt, i)
    materialize(stmt)
    cursor = @stmts[stmt]
    cols = cursor.columns
    return decode_cell(cols[i]).to_s if !cols.nil? && i < cols.length
    "c" + i.to_s
  end

  def self.finalize(stmt)
    done = DbStmt.new
    done.ran = true
    @stmts[stmt] = done
    0
  end

  def self.last_insert_rowid
    @last_id
  end

  def self.changes
    @changes
  end

  def self.sql_trace?
    false
  end

  def self.transaction_open?
    boot
    @txn_depth > 0
  end

  def self.open_connection
    0
  end

  def self.in_lease?
    @leased == true
  end

  def self.with_connection
    boot
    @leased = true
    yield
  ensure
    @leased = false
  end
end

def spinel_host_invoke_callback(callback_id)
  Db.invoke_callback(callback_id)
end

HostDb.sp_rh_set_invoke(method(:spinel_host_invoke_callback))
