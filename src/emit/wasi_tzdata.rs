//! The app's time zone, carried inside a wasm32-wasi program.
//!
//! `ActiveSupport.find_zone!` reads TZif bytes from `$TZDIR` or
//! `/usr/share/zoneinfo`. A wasm32-wasi module on Workers has no file
//! system, so `config.time_zone = "Central Time (US & Canada)"` raises
//! `Invalid Timezone` on the first request. With `ROUNDHOUSE_WASI=1`,
//! this pass reads the zone file at emit time, writes its bytes into
//! `runtime/wasi_tzdata.rb`, and makes `find_zone!` read them from there.
//! Only the zone `config_time_zone` names is carried; UTC needs no file.

const FIND_ZONE_FILE_READ: &str = concat!(
    "    unless iana.match?(/\\A[A-Za-z0-9_+\\-]+(\\/[A-Za-z0-9_+\\-]+)*\\z/) && File.file?(path)\n",
    "      raise ArgumentError, \"Invalid Timezone: #{raw}\"\n",
    "    end\n",
    "    b = File.binread(path).bytes\n",
);

const FIND_ZONE_EMBEDDED: &str = concat!(
    "    b = ActiveSupport.wasi_tzif(iana)\n",
    "    raise ArgumentError, \"Invalid Timezone: #{raw}\" if b.empty?\n",
);

/// The TZif footer (the POSIX rule after the last transition) is read
/// from the file a second time; on wasm32-wasi it comes from `b`.
const FOOTER_FILE_READ: &str = "      rule = parse_tz_rule(File.binread(path)[footer_at..].to_s.strip)\n";

const FOOTER_EMBEDDED: &str = concat!(
    "      footer = +\"\"\n",
    "      j = footer_at\n",
    "      while j < b.length\n",
    "        footer << b[j].chr\n",
    "        j = j + 1\n",
    "      end\n",
    "      rule = parse_tz_rule(footer.strip)\n",
);

pub fn apply_if_requested(files: &mut Vec<(String, String)>) {
    if !matches!(std::env::var("ROUNDHOUSE_WASI").ok().as_deref(), Some("1") | Some("true")) {
        return;
    }
    let dir = std::env::var("TZDIR").unwrap_or_else(|_| "/usr/share/zoneinfo".to_string());
    apply(files, &|iana| std::fs::read(format!("{dir}/{iana}")).ok());
}

fn apply(files: &mut Vec<(String, String)>, read_zone: &dyn Fn(&str) -> Option<Vec<u8>>) {
    let Some(ext) = files.iter().position(|(p, _)| p == "runtime/active_support_ext.rb") else { return };
    if !files[ext].1.contains(FIND_ZONE_FILE_READ) {
        return;
    }
    let zone = files
        .iter()
        .find(|(p, _)| p == "config/application.rb")
        .and_then(|(_, c)| config_time_zone(c));
    let zones: Vec<(String, Vec<u8>)> = zone
        .map(|raw| iana_name(&files[ext].1, &raw).unwrap_or(raw))
        .filter(|iana| is_zone_path(iana))
        .and_then(|iana| read_zone(&iana).map(|bytes| (iana, bytes)))
        .into_iter()
        .collect();
    files[ext].1 = files[ext].1.replace(FIND_ZONE_FILE_READ, FIND_ZONE_EMBEDDED).replace(FOOTER_FILE_READ, FOOTER_EMBEDDED);
    files.push(("runtime/wasi_tzdata.rb".to_string(), tzdata_source(&zones)));
    if let Some((_, boot)) = files.iter_mut().find(|(p, _)| p == "boot.rb") {
        let needle = "require_relative \"runtime/active_support_ext\"\n";
        if let Some(at) = boot.find(needle) {
            boot.insert_str(at + needle.len(), "require_relative \"runtime/wasi_tzdata\"\n");
        }
    }
}

/// The string `def config_time_zone` returns, as ingest wrote it.
fn config_time_zone(application: &str) -> Option<String> {
    let after = application.split("def config_time_zone\n").nth(1)?;
    let line = after.lines().next()?.trim();
    let inner = line.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.contains('\\') && !inner.contains("#{")).then(|| inner.to_string())
}

/// `ZONE_NAMES["Central Time (US & Canada)"]`, read from the runtime's
/// own table so the two cannot disagree.
fn iana_name(ext: &str, raw: &str) -> Option<String> {
    let key = format!("{raw:?} => \"");
    let after = ext.split(key.as_str()).nth(1)?;
    Some(after.split('"').next()?.to_string())
}

/// The same shape `find_zone!` accepts, so no path leaves the zone directory.
fn is_zone_path(iana: &str) -> bool {
    !iana.is_empty()
        && iana.split('/').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
        })
}

fn tzdata_source(zones: &[(String, Vec<u8>)]) -> String {
    let mut out = String::from(
        "# frozen_string_literal: true\n\
         # TZif bytes for the app's time zone, read at emit time. A\n\
         # wasm32-wasi program has no /usr/share/zoneinfo to read from.\n\
         module ActiveSupport\n  def self.wasi_tzif(iana)\n    case iana\n",
    );
    if zones.is_empty() {
        // Prism refuses a `case` with an `else` and no `when` (an app
        // that names no time zone). The empty answer stays an Array of
        // Integer, so the readers keep their type; a bare `[]` would
        // leave the element type open.
        out.truncate(out.len() - "    case iana\n".len());
        out.push_str("    _ = iana\n    none = [0]\n    none.clear\n    none\n  end\nend\n");
        return out;
    }
    for (iana, bytes) in zones {
        out.push_str(&format!("    when {iana:?}\n      ["));
        let list: Vec<String> = bytes.iter().map(|b| b.to_string()).collect();
        out.push_str(&list.join(", "));
        out.push_str("]\n");
    }
    out.push_str("    else\n      []\n    end\n  end\nend\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Vec<(String, String)> {
        vec![
            (
                "runtime/active_support_ext.rb".to_string(),
                format!(
                    "  ZONE_NAMES = {{\n    \"Central Time (US & Canada)\" => \"America/Chicago\",\n  }}\n  def self.find_zone!(zone)\n{FIND_ZONE_FILE_READ}{FOOTER_FILE_READ}    b\n  end\n"
                ),
            ),
            (
                "config/application.rb".to_string(),
                "    def config_time_zone\n      \"Central Time (US & Canada)\"\n    end\n".to_string(),
            ),
            (
                "boot.rb".to_string(),
                "require_relative \"runtime/active_support_ext\"\nrequire_relative \"runtime/x\"\n".to_string(),
            ),
        ]
    }

    #[test]
    fn carries_the_configured_zone_and_reads_it_from_the_program() {
        let mut files = tree();
        let asked = std::cell::RefCell::new(Vec::new());
        apply(&mut files, &|iana| {
            asked.borrow_mut().push(iana.to_string());
            Some(vec![84, 90, 105, 102])
        });
        assert_eq!(asked.borrow().as_slice(), ["America/Chicago"]);
        assert!(!files[0].1.contains("File.binread"));
        assert!(files[0].1.contains("rule = parse_tz_rule(footer.strip)"));
        assert!(files[0].1.contains("ActiveSupport.wasi_tzif(iana)"));
        assert!(files[2].1.contains(
            "require_relative \"runtime/active_support_ext\"\nrequire_relative \"runtime/wasi_tzdata\"\n"
        ));
        let data = &files.iter().find(|(p, _)| p == "runtime/wasi_tzdata.rb").unwrap().1;
        assert!(data.contains("when \"America/Chicago\"\n      [84, 90, 105, 102]\n"));
    }

    #[test]
    fn a_missing_zone_file_still_swaps_the_reader() {
        let mut files = tree();
        apply(&mut files, &|_| None);
        let data = &files.iter().find(|(p, _)| p == "runtime/wasi_tzdata.rb").unwrap().1;
        assert!(!data.contains("when"));
        assert!(!data.contains("case"), "Prism refuses a case with no when");
        assert!(files[0].1.contains("raise ArgumentError, \"Invalid Timezone: #{raw}\" if b.empty?"));
    }

    #[test]
    fn both_reads_match_the_shipped_runtime() {
        let ext = include_str!("../../runtime/ruby/active_support_ext.rb");
        assert!(ext.contains(FIND_ZONE_FILE_READ));
        assert!(ext.contains(FOOTER_FILE_READ));
    }

    #[test]
    fn a_zone_name_outside_the_zone_directory_is_not_read() {
        assert!(is_zone_path("America/Chicago"));
        assert!(is_zone_path("Etc/GMT+5"));
        assert!(!is_zone_path("../etc/passwd"));
        assert!(!is_zone_path("/etc/passwd"));
    }
}
