//! Turbo Stream broadcasts go to the host in a wasm32-wasi program.
//!
//! With `ROUNDHOUSE_WASI=1` the program serves one request and ends, so
//! it holds no WebSocket, and the CGI entry leaves `Broadcasts` on its
//! no-op transport: a `broadcast_replace_to` reached nobody. This pass
//! ships `runtime/host_cable.rb`, which sets a transport that sends each
//! broadcast to the host import `spinel_host.broadcast`. The host keeps
//! the subscribers' sockets and speaks the Action Cable protocol to them.

const HOST_CABLE: &str = include_str!("../../runtime/spinel/wasi/host_cable.rb");

const AFTER_BROADCASTS: &str = "require_relative \"runtime/broadcasts\"\n";
const REQUIRE: &str = "require_relative \"runtime/host_cable\"\n";

pub fn apply_if_requested(files: &mut Vec<(String, String)>) {
    if !matches!(std::env::var("ROUNDHOUSE_WASI").ok().as_deref(), Some("1") | Some("true")) {
        return;
    }
    apply(files);
}

pub fn apply(files: &mut Vec<(String, String)>) {
    let has_broadcasts = files.iter().any(|(path, _)| path == "runtime/broadcasts.rb");
    if !has_broadcasts {
        return;
    }
    for (path, content) in files.iter_mut() {
        if path == "boot.rb" && content.contains(AFTER_BROADCASTS) && !content.contains(REQUIRE) {
            *content = content.replacen(AFTER_BROADCASTS, &format!("{AFTER_BROADCASTS}{REQUIRE}"), 1);
        }
    }
    if !files.iter().any(|(path, _)| path == "runtime/host_cable.rb") {
        files.push(("runtime/host_cable.rb".to_string(), HOST_CABLE.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Vec<(String, String)> {
        vec![
            ("boot.rb".to_string(), format!("require_relative \"runtime/json_builder\"\n{AFTER_BROADCASTS}")),
            ("runtime/broadcasts.rb".to_string(), String::new()),
        ]
    }

    #[test]
    fn broadcasts_go_to_the_host() {
        let mut files = tree();
        apply(&mut files);
        let boot = &files[0].1;
        assert!(boot.find(REQUIRE).unwrap() > boot.find(AFTER_BROADCASTS).unwrap());
        let shipped = &files.iter().find(|(p, _)| p == "runtime/host_cable.rb").unwrap().1;
        assert!(shipped.contains("import_name(\"broadcast\")"));
        assert!(shipped.contains("Broadcasts.set_transport(HostCable::Transport.new)"));
        apply(&mut files);
        assert_eq!(files[0].1.matches(REQUIRE).count(), 1, "a second pass adds nothing");
    }

    #[test]
    fn a_tree_without_broadcasts_is_left_alone() {
        let mut files = tree();
        files.pop();
        let before = files.clone();
        apply(&mut files);
        assert_eq!(files, before);
    }
}
