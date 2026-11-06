//! The lowering types every Db call against the class methods that
//! `insert_db_stub` in `src/lower/view_to_library/mod.rs` registers. The
//! host SQL adapters must define each of them, or Spinel stops on the
//! first call site that reaches a missing one. A host cell is a String,
//! or nil for SQL NULL. The behaviour tests run each adapter's own Ruby
//! under CRuby, against preset cells or a stubbed host reply.

use std::collections::BTreeSet;
use std::process::Command;

const ADAPTERS: [(&str, &str); 2] = [("db_host.rb", "SQL/1"), ("db_host_sql2.rb", "SQL/2")];

const READERS: [&str; 8] = [
    "column_int",
    "column_int_opt",
    "column_float",
    "column_float_opt",
    "column_bool",
    "column_bool_opt",
    "column_text",
    "column_text_opt",
];

fn source(rel: &str) -> String {
    let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

fn method(src: &str, name: &str, which: &str) -> String {
    let needle = format!("  def self.{name}(");
    let start = src
        .find(&needle)
        .unwrap_or_else(|| panic!("{which} missing {name}"));
    let rest = &src[start..];
    let end = rest
        .find("\n  end\n")
        .unwrap_or_else(|| panic!("{which} {name} has no end"));
    rest[..end + "\n  end\n".len()].to_string()
}

// Every name passed to `db_info.class_methods.insert`. A name is a
// literal (`Symbol::from("exec")`) or the variable of the `for (name, ..)
// in [("query_cache_begin", ..), ..]` loop just above the insert.
fn contract_methods() -> BTreeSet<String> {
    let src = source("src/lower/view_to_library/mod.rs");
    let marker = "db_info.class_methods.insert(";
    let mut names = BTreeSet::new();
    let mut from = 0;
    while let Some(at) = src[from..].find(marker) {
        let pos = from + at;
        let arg = src[pos + marker.len()..]
            .trim_start()
            .strip_prefix("Symbol::from(")
            .expect("a Db method name is a Symbol");
        if let Some(lit) = arg.strip_prefix('"') {
            names.insert(lit[..lit.find('"').unwrap()].to_string());
        } else {
            let head = &src[..pos];
            let loop_start = head.rfind("for (").expect("a loop over Db method names");
            for tuple in head[loop_start..].split("(\"").skip(1) {
                names.insert(tuple[..tuple.find('"').unwrap()].to_string());
            }
        }
        from = pos + marker.len();
    }
    names.insert("column_float".to_string());
    names
}

fn defines(src: &str, name: &str) -> bool {
    src.contains(&format!("  def self.{name}("))
        || src.contains(&format!("  def self.{name}\n"))
}

#[test]
fn both_host_adapters_define_every_contract_method() {
    let names = contract_methods();
    for expected in [
        "_txn_depth=",
        "adapter_name",
        "changes",
        "column_bool",
        "column_count",
        "column_float_opt",
        "column_int_opt",
        "column_value",
        "exec",
        "exec_returning",
        "finalize",
        "prepare",
        "query_cache_enabled?",
        "step?",
        "transaction_open?",
    ] {
        assert!(
            names.contains(expected),
            "the Db contract no longer registers {expected}"
        );
    }
    for (file, which) in ADAPTERS {
        let src = source(&format!("runtime/spinel/{file}"));
        let missing: Vec<&String> = names.iter().filter(|name| !defines(&src, name)).collect();
        assert!(missing.is_empty(), "{which} missing {missing:?}");
    }
}

// Loads the whole adapter under CRuby. The FFI declarations become
// no-ops and `Db.invoke` answers the given host replies in order.
fn run_adapter(file: &str, replies: &[&str], body: &str) -> std::process::Output {
    let path = format!("{}/runtime/spinel/{file}", env!("CARGO_MANIFEST_DIR"));
    let relation = format!("{}/runtime/ruby/active_record/relation.rb", env!("CARGO_MANIFEST_DIR"));
    let script = format!(
        r##"class Module
  def ffi_source(*) = nil
  def ffi_func(*) = nil
  def ffi_callback(*) = nil
end
module HostDb
  def self.sp_rh_set_invoke(*) = nil
end
module ActiveRecord
end
load {relation:?}
load {path:?}
module Db
  SENT = []
  REPLIES = {replies:?}
  def self.invoke(sql)
    boot
    SENT << sql
    REPLIES.shift or raise "no host reply left for #{{sql}}"
  end
end
def check(label, got, want)
  raise "#{{label}}: got #{{got.inspect}}, want #{{want.inspect}}" unless got.eql?(want)
end
{body}
puts "ok"
"##
    );
    Command::new("ruby").arg("-e").arg(&script).output().expect("ruby")
}

#[test]
fn both_host_adapters_return_the_rows_of_a_write() {
    let replies = ["I\n41\n", "S\n7\tx\n8\t\\N\n.\nid\tname\n"];
    let body = r##"sql = "INSERT INTO t (name) VALUES ('x'), (NULL) RETURNING id, name"
Db.exec("INSERT INTO t (name) VALUES ('w')")
before = Db.last_insert_rowid
check("prior rowid", before, 41)
Db::SENT.clear
stmt = Db.exec_returning(sql)
check("sent once", Db::SENT, [sql])
check("changes", Db.changes, 2)
check("last_insert_rowid", Db.last_insert_rowid, before)
check("width", Db.column_count(stmt), 2)
check("names", [Db.column_name(stmt, 0), Db.column_name(stmt, 1)], ["id", "name"])
rows = []
while Db.step?(stmt)
  rows << [Db.column_value(stmt, 0), Db.column_text_opt(stmt, 1)]
end
check("rows", rows, [[7, "x"], [8, nil]])
check("not sent again", Db::SENT.length, 1)
Db.finalize(stmt)
"##;
    for (file, which) in ADAPTERS {
        let out = run_adapter(file, &replies, body);
        assert!(
            out.status.success(),
            "{which} exec_returning failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// The relation marks each bound value with \x01 and \x02 so a native
/// adapter can lift it into a placeholder. The host gets SQL text, and
/// D1 refuses the marks as tokens, so each adapter writes them inline.
#[test]
fn both_host_adapters_send_bind_marks_inline() {
    let body = r##"marked = "SELECT v FROM k WHERE (k.key = \x01'a''b'\x02) AND n = \x013\x02 LIMIT 1"
stmt = Db.prepare(marked)
Db.step?(stmt)
Db.exec("DELETE FROM k WHERE id = \x017\x02")
check("sent", Db::SENT, ["SELECT v FROM k WHERE (k.key = 'a''b') AND n = 3 LIMIT 1", "DELETE FROM k WHERE id = 7"])
"##;
    for (file, which) in ADAPTERS {
        let out = run_adapter(file, &["S\n.\nv\n", "U\n1\n"], body);
        assert!(
            out.status.success(),
            "{which} sent a bind mark to the host:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn both_host_adapters_refuse_a_returning_write_without_rows() {
    let body = r##"begin
  Db.exec_returning("INSERT INTO t (name) VALUES ('x') RETURNING id")
  raise "no error"
rescue RuntimeError => e
  check("message", e.message.include?("RETURNING"), true)
  check("names the reply", e.message.include?("answered U"), true)
end
"##;
    for (file, which) in ADAPTERS {
        let out = run_adapter(file, &["U\n1\n"], body);
        assert!(
            out.status.success(),
            "{which} accepted a write reply:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn both_host_adapters_read_typed_and_nullable_cells() {
    for (file, which) in ADAPTERS {
        let src = source(&format!("runtime/spinel/{file}"));
        let readers: String = READERS
            .iter()
            .map(|name| method(&src, name, which))
            .collect();
        let script = format!(
            r##"module Db
  CELLS = [nil, "1", "0", "2.5", "-7", ""]
  def self.cell(stmt, i)
    CELLS[i]
  end
{readers}end
def check(label, got, want)
  raise "#{{label}}: got #{{got.inspect}}, want #{{want.inspect}}" unless got.eql?(want)
end
check("int_opt NULL", Db.column_int_opt(0, 0), nil)
check("float_opt NULL", Db.column_float_opt(0, 0), nil)
check("bool_opt NULL", Db.column_bool_opt(0, 0), nil)
check("text_opt NULL", Db.column_text_opt(0, 0), nil)
check("int NULL", Db.column_int(0, 0), 0)
check("float NULL", Db.column_float(0, 0), 0.0)
check("bool NULL", Db.column_bool(0, 0), false)
check("text NULL", Db.column_text(0, 0), "")
check("float empty", Db.column_float(0, 5), 0.0)
check("bool 1", Db.column_bool(0, 1), true)
check("bool 0", Db.column_bool(0, 2), false)
check("bool_opt 1", Db.column_bool_opt(0, 1), true)
check("bool_opt 0", Db.column_bool_opt(0, 2), false)
check("float 2.5", Db.column_float(0, 3), 2.5)
check("float_opt 2.5", Db.column_float_opt(0, 3), 2.5)
check("int -7", Db.column_int(0, 4), -7)
check("int_opt -7", Db.column_int_opt(0, 4), -7)
puts "ok"
"##
        );
        let out = Command::new("ruby")
            .arg("-e")
            .arg(&script)
            .output()
            .expect("ruby");
        assert!(
            out.status.success(),
            "{which} typed column read failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// A NUL ends SQL text, so a packed binary value goes to the host as
/// a BLOB literal, as `runtime/spinel/db.rb` writes it for libsqlite3.
#[test]
fn both_host_adapters_write_packed_bytes_as_a_blob() {
    let body = r##"check("nul", Db.escape_string("\x00\x00\x01"), "X'000001'")
check("text", Db.escape_string("it's"), "'it''s'")
"##;
    for (file, which) in ADAPTERS {
        let out = run_adapter(file, &[], body);
        assert!(
            out.status.success(),
            "{which} quoted packed bytes as text:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
