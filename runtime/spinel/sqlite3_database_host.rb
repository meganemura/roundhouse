# frozen_string_literal: true
# `SQLite3::Database` for a ROUNDHOUSE_HOST_SQL program. Such a program
# reaches its database through a host import and links no libsqlite3,
# so there is no local SQLite to open. src/emit/host_sql.rs puts this
# file in place of runtime/spinel/sqlite3_database.rb, which is written
# over the libsqlite3 FFI module `SQL` that the host build does not have.
#
# The public surface is the same, so a caller still compiles. Opening a
# database raises SQLite3::CantOpenException with a message that names
# the cause. Nothing answers an empty result in place of real rows.
module SQLite3
  class Exception < StandardError
  end

  class CantOpenException < SQLite3::Exception
  end

  class SQLException < SQLite3::Exception
  end

  class BusyException < SQLite3::Exception
  end

  class Database
    def self.unavailable(path)
      "SQLite3::Database needs libsqlite3, which a ROUNDHOUSE_HOST_SQL program does not link: cannot open " + path.to_s
    end

    def initialize(path, readonly: false)
      @readonly = readonly
      @closed = true
      @path = path.to_s
      raise SQLite3::CantOpenException, SQLite3::Database.unavailable(@path)
    end

    def self.open(path, readonly: false)
      SQLite3::Database.new(path, readonly: readonly)
    end

    def readonly?
      @readonly
    end

    def closed?
      @closed
    end

    def close
      @closed = true
      nil
    end

    def busy_timeout=(milliseconds)
      milliseconds
    end

    def busy_handler_timeout=(milliseconds)
      milliseconds
    end

    # A row is an Array of column values (Integer, Float, String, nil),
    # as the libsqlite3 version answers.
    def execute(sql, bind_vars = [])
      _ = bind_vars
      raise SQLite3::CantOpenException, SQLite3::Database.unavailable(@path) + " (" + sql.to_s + ")"
    end

    def get_first_row(sql, *bind_vars)
      execute(sql, bind_vars).first
    end

    def get_first_value(sql, *bind_vars)
      first = execute(sql, bind_vars).first
      first.nil? ? nil : first[0]
    end
  end
end
