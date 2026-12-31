//! The programs that can be named on a screen, and their tasks. This is all
//! that can ever be said of a command: a program that is not here is "a
//! command", and a task that is not here is left out.
//!
//! Only names that everybody knows go here: never that of a company, of a
//! project or of a person.

/// A program, and what it can be said to be asked for when that is its first
/// argument.
pub(super) type Program = (&'static str, &'static [&'static str]);

const OF_NODE: &[&str] = &[
    "add", "audit", "build", "ci", "dev", "exec", "init", "install", "lint", "outdated", "publish",
    "remove", "run", "start", "test", "update",
];

const OF_CONTAINERS: &[&str] = &[
    "build", "compose", "exec", "images", "inspect", "logs", "ps", "pull", "push", "rm", "run",
    "start", "stop",
];

const OF_MAKE: &[&str] = &[
    "all", "build", "check", "clean", "fmt", "format", "install", "lint", "run", "test",
];

const OF_FORGES: &[&str] = &[
    "api", "auth", "browse", "issue", "mr", "pr", "release", "repo", "run", "workflow",
];

const OF_PIP: &[&str] = &["check", "freeze", "install", "list", "show", "uninstall"];

const OF_GRADLE: &[&str] = &["assemble", "build", "check", "clean", "run", "test"];

pub(super) const PROGRAMS: &[Program] = &[
    // Builds and languages.
    (
        "cargo",
        &[
            "add", "audit", "bench", "build", "check", "clean", "clippy", "deny", "doc", "fetch",
            "fix", "fmt", "install", "metadata", "nextest", "publish", "run", "search", "test",
            "tree", "update",
        ],
    ),
    ("rustc", &[]),
    ("rustfmt", &[]),
    (
        "rustup",
        &["component", "show", "target", "toolchain", "update"],
    ),
    ("make", OF_MAKE),
    ("just", OF_MAKE),
    ("cmake", &[]),
    ("ninja", &[]),
    ("meson", &["compile", "install", "setup", "test"]),
    ("bazel", &["build", "query", "run", "test"]),
    ("gcc", &[]),
    ("g++", &[]),
    ("clang", &[]),
    ("gdb", &[]),
    (
        "go",
        &[
            "build", "fmt", "generate", "get", "install", "mod", "run", "test", "vet",
        ],
    ),
    ("gofmt", &[]),
    ("java", &[]),
    ("javac", &[]),
    (
        "mvn",
        &["clean", "compile", "install", "package", "test", "verify"],
    ),
    ("gradle", OF_GRADLE),
    ("gradlew", OF_GRADLE),
    (
        "dotnet",
        &[
            "add", "build", "format", "publish", "restore", "run", "test",
        ],
    ),
    ("python", &[]),
    ("python3", &[]),
    ("pip", OF_PIP),
    ("pip3", OF_PIP),
    (
        "uv",
        &[
            "add", "build", "lock", "pip", "remove", "run", "sync", "tool", "venv",
        ],
    ),
    (
        "poetry",
        &[
            "add", "build", "check", "install", "lock", "remove", "run", "update",
        ],
    ),
    ("pytest", &[]),
    ("mypy", &[]),
    ("ruff", &["check", "format"]),
    ("black", &[]),
    ("ruby", &[]),
    ("bundle", &["exec", "install", "update"]),
    ("php", &[]),
    ("perl", &[]),
    ("lua", &[]),
    ("node", &[]),
    ("npm", OF_NODE),
    ("npx", &[]),
    ("pnpm", OF_NODE),
    ("yarn", OF_NODE),
    ("bun", OF_NODE),
    ("deno", &["check", "fmt", "lint", "run", "task", "test"]),
    ("tsc", &[]),
    ("eslint", &[]),
    ("prettier", &[]),
    ("vite", &["build", "dev", "preview"]),
    ("vitest", &["run", "watch"]),
    ("jest", &[]),
    ("godot", &[]),
    // Versions of files.
    (
        "git",
        &[
            "add",
            "bisect",
            "blame",
            "branch",
            "checkout",
            "cherry-pick",
            "clean",
            "clone",
            "commit",
            "config",
            "diff",
            "fetch",
            "grep",
            "init",
            "log",
            "ls-files",
            "merge",
            "mv",
            "pull",
            "push",
            "rebase",
            "reflog",
            "remote",
            "reset",
            "restore",
            "rev-parse",
            "revert",
            "rm",
            "show",
            "stash",
            "status",
            "submodule",
            "switch",
            "tag",
            "worktree",
        ],
    ),
    ("gh", OF_FORGES),
    ("glab", OF_FORGES),
    // Systems.
    (
        "nix",
        &[
            "build", "develop", "eval", "flake", "fmt", "log", "run", "search", "shell", "store",
        ],
    ),
    ("nix-build", &[]),
    ("nix-shell", &[]),
    ("direnv", &["allow", "exec", "reload", "status"]),
    (
        "apt",
        &[
            "install", "list", "remove", "search", "show", "update", "upgrade",
        ],
    ),
    ("brew", &["install", "list", "search", "update", "upgrade"]),
    ("docker", OF_CONTAINERS),
    ("podman", OF_CONTAINERS),
    (
        "kubectl",
        &["apply", "delete", "describe", "exec", "get", "logs"],
    ),
    ("terraform", &["apply", "fmt", "init", "plan", "validate"]),
    ("systemctl", &["restart", "start", "status", "stop"]),
    ("journalctl", &[]),
    (
        "gypaete",
        &[
            "ask", "follow", "list", "project", "propose", "ready", "tell", "topic", "worktree",
        ],
    ),
    // Files and text.
    ("awk", &[]),
    ("bat", &[]),
    ("cat", &[]),
    ("chmod", &[]),
    ("cmp", &[]),
    ("cp", &[]),
    ("cut", &[]),
    ("date", &[]),
    ("df", &[]),
    ("diff", &[]),
    ("du", &[]),
    ("echo", &[]),
    ("fd", &[]),
    ("file", &[]),
    ("find", &[]),
    ("grep", &[]),
    ("head", &[]),
    ("jq", &[]),
    ("ln", &[]),
    ("ls", &[]),
    ("mkdir", &[]),
    ("mktemp", &[]),
    ("mv", &[]),
    ("patch", &[]),
    ("printf", &[]),
    ("pwd", &[]),
    ("realpath", &[]),
    ("rg", &[]),
    ("rm", &[]),
    ("rmdir", &[]),
    ("sed", &[]),
    ("sort", &[]),
    ("stat", &[]),
    ("tail", &[]),
    ("tar", &[]),
    ("tee", &[]),
    ("touch", &[]),
    ("tr", &[]),
    ("tree", &[]),
    ("uniq", &[]),
    ("unzip", &[]),
    ("wc", &[]),
    ("which", &[]),
    ("xargs", &[]),
    ("yq", &[]),
    ("zip", &[]),
    // Processes, the network and data.
    ("curl", &[]),
    ("ffmpeg", &[]),
    ("kill", &[]),
    ("lsof", &[]),
    ("mysql", &[]),
    ("pgrep", &[]),
    ("ping", &[]),
    ("pkill", &[]),
    ("ps", &[]),
    ("psql", &[]),
    ("rsync", &[]),
    ("scp", &[]),
    ("shellcheck", &[]),
    ("sleep", &[]),
    ("sqlite3", &[]),
    ("ssh", &[]),
    ("strace", &[]),
    ("sudo", &[]),
    ("wget", &[]),
    // Shells.
    ("bash", &[]),
    ("sh", &[]),
    ("zsh", &[]),
];
