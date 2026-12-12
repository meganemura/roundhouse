//! Host-backed Db for a Spinel program that cannot link libsqlite3.
//!
//! Set `ROUNDHOUSE_HOST_SQL=1` while emitting `--target spinel` to
//! require `runtime/db_host.rb` instead of `runtime/db.rb`. The host
//! import is `spinel_host.sql`, and the text protocol is SQL/1:
//! `HOST_TX_BEGIN`, `HOST_TX_COMMIT`, and `HOST_TX_ROLLBACK`, with
//! reply tags `S`, `I`, `U`, and `E`. An `S` reply may name its columns
//! on the line after `.`.
//!
//! Set `ROUNDHOUSE_HOST_SQL=2` to emit the SQL/2 callback adapter
//! instead. The outermost `transaction` calls `spinel_host.with_transaction`,
//! `requires_new: true` calls `spinel_host.with_savepoint`, and the module
//! exports `rh_invoke`. A nested `transaction` joins the open frame.
//! SQL/1 is unchanged. The sqlite pool remains the default when the
//! variable is unset.
//!
//! In both modes `runtime/sqlite3_database.rb`, when the tree has it,
//! becomes `runtime/spinel/sqlite3_database_host.rb`. The libsqlite3
//! version reads the FFI module `SQL` from `runtime/db.rb`, which a host
//! build does not load. The stand-in keeps `SQLite3::Database`'s surface
//! and raises `SQLite3::CantOpenException` when a program opens one.

const DB_HOST: &str = include_str!("../../runtime/spinel/db_host.rb");
const DB_HOST_SQL2: &str = include_str!("../../runtime/spinel/db_host_sql2.rb");
const SQLITE3_DATABASE_HOST: &str = include_str!("../../runtime/spinel/sqlite3_database_host.rb");

const SQL2_TRANSACTION: &str = "\
    def self.transaction(isolation: nil, requires_new: nil, joinable: true)\n\
      _ = isolation\n\
      _ = joinable\n\
      if requires_new == true\n\
        return Db.enter_savepoint { yield }\n\
      end\n\
      if Db.host_frame?\n\
        begin\n\
          return yield\n\
        rescue ActiveRecord::Rollback\n\
          return nil\n\
        end\n\
      end\n\
      Db.enter_transaction { yield }\n\
    end\n";

pub fn apply_if_requested(files: &mut Vec<(String, String)>) {
    match host_sql_mode() {
        1 => apply(files),
        2 => apply_sql2(files),
        _ => {}
    }
}

pub fn apply(files: &mut Vec<(String, String)>) {
    for (path, content) in files.iter_mut() {
        if path != "boot.rb" {
            continue;
        }
        let from = "require_relative \"runtime/db\"\n";
        let to = "require_relative \"runtime/db_host\"\n";
        if content.contains(from) {
            *content = content.replace(from, to);
        }
    }
    if !files.iter().any(|(path, _)| path == "runtime/db_host.rb") {
        files.push(("runtime/db_host.rb".to_string(), DB_HOST.to_string()));
    }
    stand_in_sqlite3_database(files);
    skip_database_directory(files);
}

// The host owns the database, and a WASI program has no directory to
// make: SqliteAdapter.configure would raise ENOENT on `storage` before
// the first request.
fn skip_database_directory(files: &mut [(String, String)]) {
    const MKDIR: &str = "    create_parent_directory(database_path)\n";
    if let Some((_, content)) = files
        .iter_mut()
        .find(|(path, _)| path == "runtime/sqlite_adapter.rb")
    {
        *content = content.replacen(MKDIR, "", 1);
    }
}

fn stand_in_sqlite3_database(files: &mut [(String, String)]) {
    if let Some((_, content)) = files
        .iter_mut()
        .find(|(path, _)| path == "runtime/sqlite3_database.rb")
    {
        *content = SQLITE3_DATABASE_HOST.to_string();
    }
}

pub fn apply_sql2(files: &mut Vec<(String, String)>) {
    for (path, content) in files.iter_mut() {
        if path == "boot.rb" {
            let from = "require_relative \"runtime/db\"\n";
            let to = "require_relative \"runtime/db_host\"\n";
            if content.contains(from) {
                *content = content.replace(from, to);
            }
        }
        if path.ends_with("active_record/connection.rb") {
            rewrite_transaction(content);
        }
    }
    if let Some((_, content)) = files.iter_mut().find(|(path, _)| path == "runtime/db_host.rb") {
        *content = DB_HOST_SQL2.to_string();
    } else {
        files.push(("runtime/db_host.rb".to_string(), DB_HOST_SQL2.to_string()));
    }
    stand_in_sqlite3_database(files);
    skip_database_directory(files);
}

fn rewrite_transaction(content: &mut String) {
    // The closing of the parameter list is not part of the anchor:
    // a shared-body wrapper may capture the block with `&block`.
    let start_pat = "    def self.transaction(isolation: nil, requires_new: nil, joinable: true";
    let end_pat = "\n    def with_lock(";
    let Some(start) = content.find(start_pat) else {
        return;
    };
    let Some(rel_end) = content[start..].find(end_pat) else {
        return;
    };
    content.replace_range(start..start + rel_end + 1, SQL2_TRANSACTION);
}

fn host_sql_mode() -> u8 {
    match std::env::var("ROUNDHOUSE_HOST_SQL").ok().as_deref() {
        Some("2") => 2,
        Some("1") | Some("true") => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_the_db_require_and_ships_a_generic_adapter() {
        let mut files = vec![(
            "boot.rb".to_string(),
            "require_relative \"runtime/sqlite_adapter\"\nrequire_relative \"runtime/db\"\n".to_string(),
        )];
        apply(&mut files);
        assert!(files[0].1.contains("require_relative \"runtime/db_host\"\n"));
        assert!(!files[0].1.contains("require_relative \"runtime/db\"\n"));
        let host = files.iter().find(|(path, _)| path == "runtime/db_host.rb").expect("db_host");
        assert!(host.1.contains("SQL/1"));
        assert!(host.1.contains("HOST_TX_BEGIN"));
        assert!(host.1.contains("HOST_TX_COMMIT"));
        assert!(host.1.contains("HOST_TX_ROLLBACK"));
        assert!(!host.1.contains("\"TXBEGIN\""));
        assert!(!host.1.contains("\"TXCOMMIT\""));
        assert!(!host.1.contains("\"TXROLLBACK\""));
        assert!(!host.1.contains("kind == \"W\""));
        assert!(host.1.contains("spinel_host_sql"));
        assert!(host.1.contains("sp_sql_in"));
        assert!(host.1.contains("def self.bind_int"));
        assert!(host.1.contains("def self._txn_depth"));
        assert!(host.1.contains("def self.escape_bool_opt"));
        assert!(host.1.contains("cursor.columns"));
        assert!(host.1.contains("def self.column_name"));
        assert!(!host.1.contains("with_transaction"));
        assert!(!host.1.contains("D1"));
        assert!(!host.1.contains("Cloudflare"));
        assert!(!host.1.contains("batch"));
    }

    #[test]
    fn sql2_uses_callbacks_and_rewrites_transaction() {
        let mut files = vec![
            (
                "boot.rb".to_string(),
                "require_relative \"runtime/db\"\n".to_string(),
            ),
            (
                "runtime/db_host.rb".to_string(),
                "invoke(\"HOST_TX_BEGIN\")\n".to_string(),
            ),
            (
                "runtime/active_record/connection.rb".to_string(),
                "    def self.transaction(isolation: nil, requires_new: nil, joinable: true)\n      Db.exec(\"BEGIN\")\n    end\n    def with_lock(lock = nil)\n    end\n".to_string(),
            ),
        ];
        apply_sql2(&mut files);
        let host = files.iter().find(|(path, _)| path == "runtime/db_host.rb").expect("db_host");
        assert!(host.1.contains("spinel_host_with_transaction"));
        assert!(host.1.contains("spinel_host_with_savepoint"));
        assert!(host.1.contains("export_name(\"rh_invoke\")"));
        assert!(host.1.contains("ActiveRecord::Rollback"));
        assert!(!host.1.contains("invoke(\"HOST_TX_BEGIN\")"));
        assert!(!host.1.contains("invoke(\"HOST_TX_COMMIT\")"));
        assert!(!host.1.contains("invoke(\"HOST_TX_ROLLBACK\")"));
        assert!(host.1.contains("cursor.columns"));
        assert!(!host.1.contains("invoke(\"HOST_TX_BEGIN\")"));
        assert!(files[0].1.contains("runtime/db_host"));
        let connection = files
            .iter()
            .find(|(path, _)| path.ends_with("active_record/connection.rb"))
            .expect("connection");
        assert!(connection.1.contains("Db.enter_transaction"));
        assert!(connection.1.contains("Db.enter_savepoint"));
        assert!(connection.1.contains("Db.host_frame?"));
        assert!(connection.1.contains("def with_lock"));
        assert!(!connection.1.contains("Db.exec(\"BEGIN\")"));
    }

    fn tree_with_sqlite3_database() -> Vec<(String, String)> {
        vec![
            ("boot.rb".to_string(), "require_relative \"runtime/db\"\n".to_string()),
            (
                "runtime/sqlite3_database.rb".to_string(),
                include_str!("../../runtime/spinel/sqlite3_database.rb").to_string(),
            ),
        ]
    }

    fn sqlite3_database(files: &[(String, String)]) -> &str {
        &files
            .iter()
            .find(|(path, _)| path == "runtime/sqlite3_database.rb")
            .expect("runtime/sqlite3_database.rb")
            .1
    }

    #[test]
    fn both_modes_replace_the_libsqlite3_database_with_the_stand_in() {
        let modes: [(&str, fn(&mut Vec<(String, String)>)); 2] =
            [("SQL/1", apply), ("SQL/2", apply_sql2)];
        for (which, apply_mode) in modes {
            let mut files = tree_with_sqlite3_database();
            apply_mode(&mut files);
            let database = sqlite3_database(&files);
            assert_eq!(database, SQLITE3_DATABASE_HOST, "{which}");
            assert!(!database.contains("SQL::"), "{which}: {database}");
            assert!(database.contains("raise SQLite3::CantOpenException"), "{which}");

            let mut without = vec![("boot.rb".to_string(), "require_relative \"runtime/db\"\n".to_string())];
            apply_mode(&mut without);
            assert!(
                !without.iter().any(|(path, _)| path == "runtime/sqlite3_database.rb"),
                "{which} added runtime/sqlite3_database.rb to a tree that had none"
            );
        }
    }

    #[test]
    fn unset_flag_keeps_the_libsqlite3_database() {
        let mut files = tree_with_sqlite3_database();
        apply_if_requested(&mut files);
        assert_eq!(
            sqlite3_database(&files),
            include_str!("../../runtime/spinel/sqlite3_database.rb")
        );
    }

    #[test]
    fn unset_flag_keeps_sqlite() {
        let mut files = vec![("boot.rb".to_string(), "require_relative \"runtime/db\"\n".to_string())];
        apply_if_requested(&mut files);
        assert_eq!(files.len(), 1);
        assert!(files[0].1.contains("runtime/db\""));
    }
}
