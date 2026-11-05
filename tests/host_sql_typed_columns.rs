//! The lowering reads a model column through a reader keyed by the
//! column's kind and nullability (`column_int_opt`, `column_bool`, ...).
//! The host SQL adapters must define each reader the lowering's Db
//! contract registers, or Spinel stops on the first model that reads that
//! kind. A host cell is a String, or nil for SQL NULL. These tests run
//! each adapter's own reader text under CRuby against preset cells.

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

fn contract_readers() -> BTreeSet<String> {
    let src = source("src/lower/view_to_library/mod.rs");
    let mut names: BTreeSet<String> = src
        .split("Symbol::from(\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|name| name.starts_with("column_"))
        .map(str::to_string)
        .collect();
    names.insert("column_float".to_string());
    names
}

#[test]
fn both_host_adapters_define_every_contract_reader() {
    let names = contract_readers();
    for expected in [
        "column_bool",
        "column_bool_opt",
        "column_count",
        "column_float",
        "column_float_opt",
        "column_int",
        "column_int_opt",
        "column_name",
        "column_text",
        "column_text_opt",
        "column_value",
    ] {
        assert!(
            names.contains(expected),
            "the Db contract no longer registers {expected}"
        );
    }
    for (file, which) in ADAPTERS {
        let src = source(&format!("runtime/spinel/{file}"));
        let missing: Vec<&String> = names
            .iter()
            .filter(|name| !src.contains(&format!("  def self.{name}(")))
            .collect();
        assert!(missing.is_empty(), "{which} missing {missing:?}");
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
