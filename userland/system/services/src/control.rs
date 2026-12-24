//! What `service` asks the manager for, over a local socket: one line, `COMMAND NAME`. The answer
//! is a line `ok` or `error` and then text, until the connection ends.

use crate::file::is_name;

/// No request is longer.
pub const MAX_LINE: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    List,
    Status,
    Log,
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

pub fn parse(line: &str) -> Option<(Do, &str)> {
    let (word, name) = line.split_once(' ').unwrap_or((line, ""));
    let what = match word {
        "list" => return name.is_empty().then_some((Do::List, "")),
        "status" => Do::Status,
        "log" => Do::Log,
        "start" => Do::Start,
        "stop" => Do::Stop,
        "restart" => Do::Restart,
        "enable" => Do::Enable,
        "disable" => Do::Disable,
        _ => return None,
    };
    is_name(name).then_some((what, name))
}

/// Whether `uid` may do it to a service of the user `owner` that `control` may switch. What a service
/// writes may tell of its clients, so its log is not for everybody.
pub fn allowed(what: Do, uid: u32, owner: Option<u32>, control: Option<u32>) -> bool {
    match what {
        Do::List | Do::Status => true,
        Do::Log => uid == abi::user::ROOT || Some(uid) == owner,
        Do::Start | Do::Stop | Do::Restart | Do::Enable | Do::Disable => uid == abi::user::ROOT || Some(uid) == control,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests() {
        assert_eq!(parse("list"), Some((Do::List, "")));
        assert_eq!(parse("stop httpd"), Some((Do::Stop, "httpd")));
        for bad in ["", " ", "list x", "stop", "stop ", "stop a b", "stop ../x", "STOP a", "run /bin/x", "start a\0", "start  a"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_root_changes_something() {
        for what in [Do::Start, Do::Stop, Do::Restart, Do::Enable, Do::Disable] {
            // Not even the user that the service runs as.
            assert!(allowed(what, 0, Some(990), None) && !allowed(what, 990, Some(990), None) && !allowed(what, 1000, None, None));
            // Except one that its file names; not another one, and that is no matter of the owner.
            assert!(allowed(what, 1000, Some(0), Some(1000)) && !allowed(what, 1001, Some(0), Some(1000)) && !allowed(what, 990, Some(990), Some(1000)));
            assert!(allowed(what, 0, Some(0), Some(1000)));
        }
        assert!(allowed(Do::List, 1000, None, None) && allowed(Do::Status, 1000, Some(0), None));
        assert!(allowed(Do::Log, 0, None, None) && allowed(Do::Log, 990, Some(990), None));
        assert!(!allowed(Do::Log, 1000, Some(990), None) && !allowed(Do::Log, 1000, None, None) && !allowed(Do::Log, 1000, Some(0), Some(1000)));
    }
}
