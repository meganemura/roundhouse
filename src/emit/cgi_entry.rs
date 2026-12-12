//! One-request stdin/stdout entry for a Spinel program.
//!
//! `main.rb` ends by listening with `Tep::Server`. A host that runs one
//! request per process (CGI, a WASI command module) has no listen
//! socket. Set `ROUNDHOUSE_CGI=1` while emitting `--target spinel` to
//! replace that tail with a single read of stdin and a single write of
//! the response. The native server is unchanged when the variable is unset.

const CGI_ENTRY: &str = include_str!("../../runtime/spinel/cgi_entry.rb");
const MARKER: &str = "# Unconditional entry";

pub fn apply_if_requested(files: &mut [(String, String)]) {
    if !env_flag("ROUNDHOUSE_CGI") {
        return;
    }
    apply(files);
}

const DISPATCH_METHOD: &str = "    request_obj.env[\"REQUEST_METHOD\"] = verb\n";
const DISPATCH_WITH_SCRIPT: &str = "\
    request_obj.env[\"REQUEST_METHOD\"] = verb\n\
    request_obj.env[\"SCRIPT_NAME\"] = req.script_name.to_s\n\
    request_obj.script_name = req.script_name.to_s\n";
const EMPTY_SCRIPT: &str = "\"SCRIPT_NAME\" => \"\"";
const REQUEST_SCRIPT: &str = "\"SCRIPT_NAME\" => req.script_name.to_s";

const BOOT: &str = "require_relative \"boot\"\n";
// The response is the only thing a CGI program may write to stdout, and
// the entry writes it through STDOUT. Lobsters' heinous_inline_partial
// initializer logs with `Logger.new($stdout)` at boot, and that line
// came out ahead of the Status line, so the host read no status.
const BOOT_ON_STDERR: &str = "$stdout = $stderr unless $roundhouse_cgi_library_only\nrequire_relative \"boot\"\n";

pub fn apply(files: &mut [(String, String)]) {
    for (path, content) in files.iter_mut() {
        if path == "main.rb" {
            send_app_output_to_stderr(content);
            rewrite_dispatch(content);
            splice_tail(content);
        } else if path == "app/route_helpers.rb" {
            mount_route_helpers(content);
        }
    }
}

fn send_app_output_to_stderr(content: &mut String) {
    if !content.contains(BOOT_ON_STDERR) {
        *content = content.replacen(BOOT, BOOT_ON_STDERR, 1);
    }
}

fn rewrite_dispatch(content: &mut String) {
    if content.contains(DISPATCH_METHOD) && !content.contains("request_obj.script_name") {
        *content = content.replacen(DISPATCH_METHOD, DISPATCH_WITH_SCRIPT, 1);
    }
    if content.contains(EMPTY_SCRIPT) {
        *content = content.replace(EMPTY_SCRIPT, REQUEST_SCRIPT);
    }
}

fn splice_tail(content: &mut String) {
    // main.rb used to end with the server start under MARKER. Now it is a
    // library that starts nothing (bin/blog.rb calls Main.start), so the
    // entry goes at its end and the host compiles main.rb as the root.
    if content.contains("def self.start(argv)") && !content.contains(MARKER) {
        if !content.contains("module Cgi\n") {
            if !content.ends_with('\n') {
                content.push('\n');
            }
            content.push_str(CGI_ENTRY);
        }
        return;
    }
    let Some(at) = content.find(MARKER) else {
        return;
    };
    content.truncate(at);
    content.push_str(CGI_ENTRY);
    if !content.ends_with('\n') {
        content.push('\n');
    }
}

/// Route helpers return the path inside the mount. `mount` reads the
/// request `Main.dispatch` just filled, and an empty SCRIPT_NAME leaves
/// the path unchanged. `query_suffix` is not a path.
fn mount_route_helpers(content: &mut String) {
    const MODULE: &str = "module RouteHelpers\n";
    if content.contains("def self.mount(path)") {
        return;
    }
    let Some(at) = content.find(MODULE) else {
        return;
    };
    let method = "\
  def self.mount(path)
    current = ActionController::Current.request
    return path if current.nil?
    prefix = current.script_name.to_s
    return path if prefix.length == 0 || prefix == \"/\"
    prefix = prefix.chomp(\"/\") if prefix.end_with?(\"/\")
    return path if !path.start_with?(\"/\") || path.start_with?(\"//\")
    return path if path == prefix || path.start_with?(prefix + \"/\")
    prefix + path
  end

";
    content.insert_str(at + MODULE.len(), method);
    *content = wrap_path_helpers(content);
}

fn wrap_path_helpers(src: &str) -> String {
    let mut out = String::new();
    let lines: Vec<&str> = src.split_inclusive('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let bare = line.trim_end_matches(['\n', '\r']);
        if let Some(name) = path_helper_name(bare) {
            if name != "mount" {
                out.push_str(line);
                out.push_str("    mount(begin\n");
                i += 1;
                while i < lines.len() {
                    let inner = lines[i].trim_end_matches(['\n', '\r']);
                    if inner == "  end" {
                        out.push_str("    end)\n");
                        out.push_str(lines[i]);
                        i += 1;
                        break;
                    }
                    out.push_str(lines[i]);
                    i += 1;
                }
                continue;
            }
        }
        out.push_str(line);
        i += 1;
    }
    out
}

fn path_helper_name(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("  def self.")?;
    let name = rest.split(['(', ' ', '\n']).next().unwrap_or(rest);
    if name.ends_with("_path") || name.ends_with("_url") || name.starts_with("path_for") {
        Some(name)
    } else {
        None
    }
}

fn env_flag(name: &str) -> bool {
    matches!(std::env::var(name).ok().as_deref(), Some("1") | Some("true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_the_listen_loop_and_leaves_the_preamble() {
        let mut files = vec![(
            "main.rb".to_string(),
            "class MainApp\nend\n# Unconditional entry\nTep::Server::Threaded.new(MainApp.new).run(port, workers, false, unix_listener)\n".to_string(),
        )];
        apply(&mut files);
        assert!(files[0].1.contains("class MainApp"));
        assert!(!files[0].1.contains("Tep::Server::Threaded"));
        assert!(files[0].1.contains("RH/1"));
        assert!(files[0].1.contains("Roundhouse::Cgi.parse_request"));
        assert!(files[0].1.contains("Tep::Request.from_rack"));
        assert!(files[0].1.contains("Roundhouse::Cgi.write_response"));
        assert!(files[0].1.contains("Set-Cookie"));
        assert!(!files[0].1.contains("Connection: close"));
        assert!(files[0].1.contains("Main.dispatch(req, res)"));
        assert!(files[0].1.contains("req.script_name = script"));
    }

    #[test]
    fn script_name_reaches_the_request_and_the_route_helpers() {
        let mut files = vec![
            (
                "main.rb".to_string(),
                "    request_obj.env[\"REQUEST_METHOD\"] = verb\n      env = {\"SCRIPT_NAME\" => \"\", \"PATH_INFO\" => req.path}\n# Unconditional entry\nTep::Server::Threaded.new\n".to_string(),
            ),
            (
                "app/route_helpers.rb".to_string(),
                "module RouteHelpers\n  def self.posts_path\n    \"/posts\"\n  end\n\n  def self.post_path(id)\n    \"/posts/#{id}\"\n  end\n\n  def self.query_suffix(extra)\n    extra\n  end\nend\n".to_string(),
            ),
        ];
        apply(&mut files);
        assert!(files[0].1.contains("request_obj.env[\"SCRIPT_NAME\"] = req.script_name.to_s"));
        assert!(files[0].1.contains("request_obj.script_name = req.script_name.to_s"));
        assert!(files[0].1.contains("\"SCRIPT_NAME\" => req.script_name.to_s"));
        assert!(!files[0].1.contains("\"SCRIPT_NAME\" => \"\""));
        let helpers = &files[1].1;
        assert!(helpers.contains("def self.mount(path)"));
        assert!(helpers.contains("current.script_name"));
        assert!(helpers.contains("def self.posts_path\n    mount(begin\n"));
        assert!(helpers.contains("def self.post_path(id)\n    mount(begin\n"));
        assert!(helpers.contains("def self.query_suffix(extra)\n    extra\n"));
        assert!(!helpers.contains("def self.query_suffix(extra)\n    mount(begin"));
    }

    #[test]
    fn app_output_goes_to_stderr_before_boot() {
        let mut files = vec![(
            "main.rb".to_string(),
            "# entry\nrequire_relative \"boot\"\nrequire_relative \"runtime/cgi_io\"\n# Unconditional entry\nTep::Server::Threaded.new\n".to_string(),
        )];
        apply(&mut files);
        apply(&mut files);
        let main = &files[0].1;
        assert_eq!(main.matches("$stdout = $stderr").count(), 1);
        assert!(main.find("$stdout = $stderr").unwrap() < main.find("require_relative \"boot\"").unwrap());
        assert!(main.contains("Roundhouse::Cgi.write_response(STDOUT"));
    }

    #[test]
    fn unset_flag_keeps_the_server() {
        let original = "# Unconditional entry\nTep::Server::Threaded.new\n";
        let mut files = vec![("main.rb".to_string(), original.to_string())];
        apply_if_requested(&mut files);
        assert_eq!(files[0].1, original);
    }
}
