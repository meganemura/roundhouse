//! SQL/1 and SQL/2 share one cell wire. A row is tab-separated and a
//! line is the row end, so a cell cannot contain a raw tab, newline,
//! carriage return, NUL, or a lone dot. NULL is the cell `\N`. An empty
//! cell is the empty string. CRuby sqlite3 returns nil for NULL and `""`
//! for `''`; treating the empty cell as NULL makes a blank string column
//! come back nil. The model emitter also calls the nullable and list
//! escapers that `runtime/ruby/db.rb` defines. A host adapter that omits
//! them does not link.

use std::process::Command;

fn adapter(name: &str) -> String {
    let path = format!("{}/runtime/spinel/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

fn method(src: &str, name: &str) -> String {
    let needle = format!("  def self.{name}(");
    let start = src.find(&needle).unwrap_or_else(|| panic!("missing {name}"));
    let rest = &src[start..];
    let end = rest
        .find("\n  end\n")
        .unwrap_or_else(|| panic!("{name} has no end"));
    rest[..end + "\n  end\n".len()].to_string()
}

fn assert_surface(src: &str, which: &str) {
    for name in [
        "decode_cell",
        "escape_string_opt",
        "escape_int_opt",
        "escape_float_opt",
        "escape_bool_opt",
        "escape_int_list",
        "escape_string_list",
    ] {
        assert!(
            src.contains(&format!("def self.{name}(")),
            "{which} missing {name}"
        );
    }
}

#[test]
fn both_host_adapters_round_trip_null_and_empty_cells() {
    let sql1 = adapter("db_host.rb");
    let sql2 = adapter("db_host_sql2.rb");
    assert_surface(&sql1, "SQL/1");
    assert_surface(&sql2, "SQL/2");
    assert!(
        sql1.contains(r#"raw == "\\N""#) && sql2.contains(r#"raw == "\\N""#),
        "a cell whose text is \\N must be NULL"
    );

    let script = format!(
        "module Db\n{}\n{}\n{}\n{}\nend\n\
         raise 'null' unless Db.decode_cell(\"\\\\N\").nil?\n\
         raise 'empty' unless Db.decode_cell(\"\") == \"\"\n\
         raise 'tab' unless Db.decode_cell(\"a\\\\tb\") == \"a\\tb\"\n\
         raise 'nl' unless Db.decode_cell(\"a\\\\nb\") == \"a\\nb\"\n\
         raise 'cr' unless Db.decode_cell(\"a\\\\rb\") == \"a\\rb\"\n\
         raise 'nul' unless Db.decode_cell(\"a\\\\0b\") == \"a\\0b\"\n\
         raise 'dot' unless Db.decode_cell(\"\\\\.\") == \".\"\n\
         raise 'bs' unless Db.decode_cell(\"\\\\\\\\\") == \"\\\\\"\n\
         raise 'utf' unless Db.decode_cell(\"héllo\") == \"héllo\"\n\
         raise 'opt' unless Db.escape_string_opt(nil) == \"NULL\"\n\
         raise 'list' unless Db.escape_int_list([]) == \"NULL\"\n\
         raise 'ids' unless Db.escape_int_list([2, 3]) == \"2, 3\"\n\
         puts 'ok'\n",
        method(&sql1, "decode_cell"),
        method(&sql1, "escape_string"),
        method(&sql1, "escape_string_opt"),
        method(&sql1, "escape_int_list"),
    );
    let out = Command::new("ruby")
        .arg("-e")
        .arg(&script)
        .output()
        .expect("ruby");
    assert!(
        out.status.success(),
        "cell decode failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
