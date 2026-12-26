// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The names people know programs by. What opens a microphone is often a
//! helper nobody has heard of.

use crate::proto::User;

/// What Windows knows of a process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// When it began, as Windows counts. 0: it does not say.
    pub since: u64,
    /// The name of its program file (`Discord.exe`).
    pub file: String,
    /// The name in the Start menu, for one that was installed as a package
    /// (from the Store, say).
    pub app: Option<String>,
    /// What its file says it is, and which product it belongs to.
    pub description: Option<String>,
    pub product: Option<String>,
    pub service: Option<Service>,
}

/// The service a process runs, as Windows' list of services has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Service {
    /// What Windows calls it (`FrameServer`).
    pub id: String,
    /// What people read there (`Windows Camera Frame Server`).
    pub name: String,
}

impl Service {
    /// `of_a_user`: one of those that Windows runs once for each user who is
    /// signed in. Both its names end with a number that is another one every
    /// time (`cbdhsvc_477b9`).
    pub fn new(id: &str, name: &str, of_a_user: bool) -> Service {
        let plain = |s: &str| match s.rsplit_once('_') {
            Some((plain, _)) if of_a_user => plain.to_string(),
            _ => s.to_string(),
        };
        Service {
            id: plain(id),
            name: plain(name),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// HushMic itself, whichever copy or version of it.
    Ours,
    Other(User),
}

/// HushMic is one program file for everything it does. A copy under another
/// name still says which product it is.
const OURS: &str = "hushmic.exe";
const PRODUCT: &str = "HushMic";

/// Browsers without a window that programs run inside themselves. Teams,
/// WhatsApp and many others record through the first of them.
const HELPERS: [&str; 4] = [
    "msedgewebview2.exe",
    "steamwebhelper.exe",
    "cefsharp.browsersubprocess.exe",
    "qtwebengineprocess.exe",
];

/// These start everything: a program is no part of them.
const SHELLS: [&str; 5] = [
    "explorer.exe",
    "svchost.exe",
    "services.exe",
    "sihost.exe",
    "runtimebroker.exe",
];

fn is_one_of(list: &[&str], file: &str) -> bool {
    list.iter().any(|f| f.eq_ignore_ascii_case(file))
}

/// Who `process` belongs to. `ask` finds another process by its number.
pub fn who(process: Process, mut ask: impl FnMut(u32) -> Option<Process>) -> Who {
    let mut host = process.clone();
    // Helpers start helpers, two or three deep.
    for _ in 0..8 {
        if !is_one_of(&HELPERS, &host.file) {
            break;
        }
        // Numbers are used again: a parent that is younger than its child
        // is somebody else.
        let older = |p: &Process| p.since <= host.since || host.since == 0;
        match ask(host.parent).filter(|p| host.parent != 0 && older(p)) {
            Some(parent) if !is_one_of(&SHELLS, &parent.file) => host = parent,
            // The program is gone, or started its helper in a roundabout
            // way.
            _ => break,
        }
    }
    if host.file.eq_ignore_ascii_case(OURS) || host.product.as_deref() == Some(PRODUCT) {
        return Who::Ours;
    }
    Who::Other(User {
        pid: host.pid,
        // All services run in the same program file.
        id: id(host.service.as_ref().map_or(&host.file, |s| &s.id)),
        name: name(host),
    })
}

fn id(file: &str) -> String {
    let file = file.to_lowercase();
    file.strip_suffix(".exe").unwrap_or(&file).to_string()
}

fn name(p: Process) -> Option<String> {
    // The file that runs services says only that.
    let service = p.service.map(|s| s.name);
    let names = [p.app, service, p.description, p.product];
    names.into_iter().flatten().find_map(|n| {
        let n = n.trim();
        (!n.is_empty()).then(|| n.to_string())
    })
}

/// The program file in the identifier Windows gives a sound session
/// (`{0.0.1…}|\Device\HarddiskVolume3\…\Discord.exe%b{…}|1%b5320`): for
/// programs that let nobody look at them, as one that was started as
/// administrator.
pub fn file_of_session(identifier: &str) -> Option<&str> {
    let path = identifier.split('|').nth(1)?;
    let path = path.split("%b").next()?;
    (path.starts_with('\\') && !path.ends_with('\\')).then_some(path)
}

/// `Discord.exe`, of a whole path.
pub fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// One entry for each program, in an order that stays, with those Windows
/// says nothing about at the end.
pub fn tidy(mut users: Vec<User>) -> Vec<User> {
    users.sort_by(|a, b| (a.id.is_empty(), &a.id, a.pid).cmp(&(b.id.is_empty(), &b.id, b.pid)));
    users.dedup_by(|b, a| a.pid == b.pid || (!a.id.is_empty() && a.id == b.id));
    users
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, file: &str, description: &str) -> Process {
        Process {
            pid,
            parent,
            since: u64::from(pid),
            file: file.into(),
            description: Some(description.into()),
            ..Default::default()
        }
    }

    fn find(list: &[Process], pid: u32) -> Who {
        let ask = |pid| list.iter().find(|p| p.pid == pid).cloned();
        who(ask(pid).unwrap(), ask)
    }

    fn user(pid: u32, id: &str, name: &str) -> User {
        User {
            pid,
            id: id.into(),
            name: Some(name.into()),
        }
    }

    #[test]
    fn a_program_is_named_by_its_file() {
        let list = [
            process(10, 1, "Discord.exe", "Discord"),
            process(11, 1, "game.exe", "  "),
            process(12, 1, "Ärger.EXE", "Ärger "),
        ];
        assert_eq!(find(&list, 10), Who::Other(user(10, "discord", "Discord")));
        let nameless = User {
            name: None,
            ..user(11, "game", "")
        };
        assert_eq!(find(&list, 11), Who::Other(nameless));
        let mut product = list[1].clone();
        product.product = Some("The Game".into());
        let named = Who::Other(user(11, "game", "The Game"));
        assert_eq!(who(product, |_| None), named);
        assert_eq!(find(&list, 12), Who::Other(user(12, "ärger", "Ärger")));
    }

    #[test]
    fn a_helper_goes_by_the_program_it_works_for() {
        let view = "Microsoft Edge WebView2";
        let list = [
            process(2, 1, "explorer.exe", "Windows Explorer"),
            process(20, 2, "ms-teams.exe", "Microsoft Teams"),
            process(21, 20, "msedgewebview2.exe", view),
            process(22, 21, "msedgewebview2.exe", view),
            process(30, 2, "msedgewebview2.exe", view),
            process(40, 39, "MSEdgeWebView2.exe", view),
        ];
        let teams = Who::Other(user(20, "ms-teams", "Microsoft Teams"));
        assert_eq!(find(&list, 22), teams);
        assert_eq!(find(&list, 21), teams);
        // Its program is not to be found: started by the shell, or gone.
        let alone = |pid| Who::Other(user(pid, "msedgewebview2", view));
        assert_eq!(find(&list, 30), alone(30));
        assert_eq!(find(&list, 40), alone(40));
        for shell in [
            "svchost.exe",
            "services.exe",
            "sihost.exe",
            "RuntimeBroker.exe",
        ] {
            let mut list = list.clone();
            list[0].file = shell.into();
            assert_eq!(find(&list, 30), alone(30), "{shell}");
        }
        // Windows does not say when the helper began.
        let mut unknown = list.clone();
        unknown[2].since = 0;
        assert_eq!(find(&unknown, 21), teams);
        // The number of its parent belongs to a younger program by now.
        let mut list = list;
        list[1].since = 99;
        assert_eq!(find(&list, 22), alone(21));
    }

    #[test]
    fn packages_and_services_have_their_own_names() {
        let mut p = process(5, 1, "WWAHost.exe", "Microsoft WWA Host");
        p.app = Some("Some Chat".into());
        let who = super::who(p, |_| None);
        assert_eq!(who, Who::Other(user(5, "wwahost", "Some Chat")));
        let mut p = process(6, 1, "svchost.exe", "Host Process for Windows Services");
        let name = "Windows Camera Frame Server";
        p.service = Some(Service::new("FrameServer", name, false));
        let who = super::who(p, |_| None);
        assert_eq!(who, Who::Other(user(6, "frameserver", name)));
        // What a file says it is goes before the product it belongs to.
        let mut p = process(7, 1, "word.exe", "Microsoft Word");
        p.product = Some("Microsoft Office".into());
        let who = super::who(p, |_| None);
        assert_eq!(who, Who::Other(user(7, "word", "Microsoft Word")));
    }

    #[test]
    fn a_service_of_one_user_has_its_name_without_a_number() {
        let names = |id, name, of_a_user| {
            let s = Service::new(id, name, of_a_user);
            (s.id, s.name)
        };
        let plain = |id: &str, name: &str| (id.to_string(), name.to_string());
        let clipboard = names("cbdhsvc_477b9", "Clipboard User Service_477b9", true);
        assert_eq!(clipboard, plain("cbdhsvc", "Clipboard User Service"));
        // Others may be called like that.
        let other = ("My_Service", "Some_Name 2_0");
        assert_eq!(names(other.0, other.1, false), plain(other.0, other.1));
        assert_eq!(names("x", "y", true), plain("x", "y"));
    }

    #[test]
    fn every_hushmic_is_ours() {
        let list = [
            process(7, 1, "HushMic.exe", "HushMic"),
            process(8, 7, "msedgewebview2.exe", "x"),
            process(9, 1, "hushmic-files.exe", "Another"),
        ];
        assert_eq!(find(&list, 7), Who::Ours);
        assert_eq!(find(&list, 8), Who::Ours);
        assert_ne!(find(&list, 9), Who::Ours);
        let mut renamed = process(10, 1, "hushmic-1.2.0-windows-x64.exe", "Noise suppression");
        renamed.product = Some("HushMic".into());
        assert_eq!(who(renamed, |_| None), Who::Ours);
    }

    #[test]
    fn a_circle_of_parents_ends() {
        let list = [
            process(3, 4, "msedgewebview2.exe", "a"),
            process(4, 3, "msedgewebview2.exe", "b"),
        ];
        assert!(matches!(find(&list, 4), Who::Other(_)));
        let zero = process(0, 0, "msedgewebview2.exe", "c");
        assert!(matches!(find(&[zero], 0), Who::Other(_)));
    }

    #[test]
    fn a_session_names_the_file_too() {
        let id = "{0.0.1.00000000}.{df47}|\\Device\\HarddiskVolume5\\test\\recorder.exe\
                  %b{00000000-0000-0000-0000-000000000000}|1%b5320";
        let path = file_of_session(id).unwrap();
        assert_eq!(path, "\\Device\\HarddiskVolume5\\test\\recorder.exe");
        assert_eq!(file_name(path), "recorder.exe");
        let system = "{0.0.1.00000000}.{df47}|#%b{A9EF3FD9}|1%b#";
        for other in [system, "", "a|b", "a|\\x\\%b"] {
            assert_eq!(file_of_session(other), None, "{other}");
        }
    }

    #[test]
    fn a_program_is_listed_once() {
        let nobody = |pid| User {
            pid,
            ..Default::default()
        };
        let list = tidy(vec![
            user(9, "zoom", "Zoom"),
            user(7, "chrome", "Google Chrome"),
            nobody(4),
            user(3, "chrome", "Google Chrome"),
            nobody(5),
            nobody(4),
        ]);
        let pids: Vec<u32> = list.iter().map(|u| u.pid).collect();
        assert_eq!(pids, [3, 9, 4, 5]);
    }
}
