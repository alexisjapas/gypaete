//! What is found in what a merge or a push would add, that should perhaps
//! not leave the computer. It informs, and prevents nothing.

use crate::wire;

/// Asks what the commits of a worktree would add.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LookForLeaks {
    /// The repository: its name, or an absolute path anywhere inside it.
    pub repository: String,
    /// The name of the worktree; empty for the main working tree.
    pub name: String,
    /// To its remote, rather than to the main working tree.
    pub push: bool,
    /// The complete environment of the script of the repository that looks,
    /// if it has one. Empty: the daemon's own.
    pub env: Vec<(String, String)>,
}

/// Who looked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Looked {
    /// From a newer daemon.
    #[default]
    Unknown,
    /// The user turned it off.
    Off,
    /// Nothing on this computer looks for them, but for the words of the
    /// user.
    WithoutScanner,
    WithBetterleaks,
    /// The script of the repository did.
    WithScript,
}

/// What was found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Leaks {
    pub looked: Looked,
    pub found: Vec<Leak>,
    /// How many more were found than are told.
    pub more: u32,
    /// Why not all of it could be looked at. Empty when it was.
    pub trouble: String,
    /// The commit that was looked at.
    pub head: String,
    /// The files of the repository that say what Betterleaks passes over.
    pub rules: Vec<String>,
    /// Files that whoever looked did not read, for what they are, and how
    /// many more.
    pub unread: Vec<String>,
    pub more_unread: u32,
    /// How many of them, in all, somebody could expect to be read. They come
    /// first.
    pub unusual: u32,
    /// How many things only the rules of the repository have passed over.
    pub left_out: u32,
}

/// Something that was found. What it is is never told: only its kind, and
/// where it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Leak {
    /// From the top of the working tree. Empty when it is not known.
    pub path: String,
    /// 0 when it is not known.
    pub line: u32,
    pub kind: String,
    /// The commit that adds it. Empty when it is not known.
    pub commit: String,
}

/// How they are looked for on a computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeakSettings {
    /// They are, in the repositories where it was not turned off.
    pub on: bool,
    /// Where Betterleaks is. Empty when it is not there.
    pub betterleaks: String,
    /// The file of the words of the user, which can be missing.
    pub words_file: String,
    /// How many words it has. They are never told.
    pub words: u32,
}

pub(crate) fn leak_to_wire(leak: &Leak) -> wire::Leak {
    wire::Leak {
        kind: leak.kind.clone(),
        path: leak.path.clone(),
        line: leak.line,
        commit: leak.commit.clone(),
    }
}

pub(crate) fn leak_from_wire(leak: wire::Leak) -> Leak {
    Leak {
        path: leak.path,
        line: leak.line,
        kind: leak.kind,
        commit: leak.commit,
    }
}

pub(crate) fn looked_to_wire(looked: Looked) -> i32 {
    use wire::leaks::Looked as Wire;
    let looked = match looked {
        Looked::Unknown => Wire::Unspecified,
        Looked::Off => Wire::Off,
        Looked::WithoutScanner => Wire::WithoutScanner,
        Looked::WithBetterleaks => Wire::WithBetterleaks,
        Looked::WithScript => Wire::WithScript,
    };
    looked as i32
}

pub(crate) fn looked_from_wire(looked: i32) -> Looked {
    use wire::leaks::Looked as Wire;
    match Wire::try_from(looked) {
        Ok(Wire::Off) => Looked::Off,
        Ok(Wire::WithoutScanner) => Looked::WithoutScanner,
        Ok(Wire::WithBetterleaks) => Looked::WithBetterleaks,
        Ok(Wire::WithScript) => Looked::WithScript,
        Ok(Wire::Unspecified) | Err(_) => Looked::Unknown,
    }
}

pub(crate) fn leaks_to_wire(leaks: &Leaks) -> wire::Leaks {
    wire::Leaks {
        looked: looked_to_wire(leaks.looked),
        found: leaks.found.iter().map(leak_to_wire).collect(),
        more: leaks.more,
        trouble: leaks.trouble.clone(),
        head: leaks.head.clone(),
        rules: leaks.rules.clone(),
        unread: leaks.unread.clone(),
        more_unread: leaks.more_unread,
        unusual: leaks.unusual,
        left_out: leaks.left_out,
    }
}

pub(crate) fn leaks_from_wire(leaks: wire::Leaks) -> Leaks {
    Leaks {
        looked: looked_from_wire(leaks.looked),
        found: leaks.found.into_iter().map(leak_from_wire).collect(),
        more: leaks.more,
        trouble: leaks.trouble,
        head: leaks.head,
        rules: leaks.rules,
        unread: leaks.unread,
        more_unread: leaks.more_unread,
        unusual: leaks.unusual,
        left_out: leaks.left_out,
    }
}

pub(crate) fn settings_to_wire(settings: &LeakSettings) -> wire::LeakSettings {
    wire::LeakSettings {
        on: settings.on,
        betterleaks: settings.betterleaks.clone(),
        words_file: settings.words_file.clone(),
        words: settings.words,
    }
}

pub(crate) fn settings_from_wire(settings: wire::LeakSettings) -> LeakSettings {
    LeakSettings {
        on: settings.on,
        betterleaks: settings.betterleaks,
        words_file: settings.words_file,
        words: settings.words,
    }
}
