use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::Stage;

/// A working tree of its own, removed after.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("gypaete-topics-{}-{next}", std::process::id()));
        fs::create_dir_all(&path).expect("a directory");
        Self(path)
    }

    fn topics(&self) -> Topics {
        Topics::of(&self.0)
    }

    /// A file of the folder, written as somebody would by hand.
    fn put(&self, file: &str, text: impl AsRef<[u8]>) {
        let folder = self.0.join(DIRECTORY);
        fs::create_dir_all(&folder).expect("the folder");
        fs::write(folder.join(file), text).expect("written");
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.name.as_str()).collect()
}

#[test]
fn a_topic_is_written_and_read_back() {
    let tree = Tree::new();
    let topics = tree.topics();
    assert!(topics.list().expect("no folder is no topic").is_empty());
    assert!(matches!(topics.read("page"), Err(TopicsError::Missing(_))));

    let topic = Topic::read("# Page\n\n- Stage: idea\n\nWhy.\n");
    let path = topics.create("page", &topic).expect("created");
    assert_eq!(path, tree.0.join(".gypaete/topics/page.md"));
    assert_eq!(topics.read("page").expect("read"), topic);
    // One that is there is not written over.
    let again = topics.create("page", &Topic::read("# Other"));
    assert!(matches!(again, Err(TopicsError::Exists(_))));

    let mut changed = topic;
    changed.set_stage(Stage::Design);
    let held = topics.hold().expect("held");
    held.write("page", &changed).expect("written");
    assert_eq!(topics.read("page").expect("read"), changed);
    // Nothing is left beside it.
    let files = fs::read_dir(tree.0.join(DIRECTORY)).expect("the folder");
    assert_eq!(files.count(), 1);
}

#[test]
fn a_file_that_cannot_be_read_hides_no_other() {
    let tree = Tree::new();
    tree.put("b.md", "# B\n");
    tree.put("Été 2.md", "# Written by hand\n");
    tree.put("a.md", [0x23, 0x20, 0xff, 0x0a]);
    let most = usize::try_from(MOST_BYTES).expect("a size");
    tree.put("large.md", "x".repeat(most + 1));
    tree.put("largest.md", "x".repeat(most));
    tree.put("README.md", "About this folder.\n");
    tree.put(".b.md", "hidden");
    tree.put("notes.txt", "not a topic");
    fs::create_dir(tree.0.join(DIRECTORY).join("folder.md")).expect("a directory");
    std::os::unix::fs::symlink("/etc/hostname", tree.0.join(DIRECTORY).join("link.md"))
        .expect("a link");

    let entries = tree.topics().list().expect("listed");
    assert_eq!(
        names(&entries),
        ["a", "b", "folder", "large", "largest", "link", "Été 2"]
    );
    let read = |name: &str| {
        let entry = entries.iter().find(|entry| entry.name == name);
        &entry.expect("listed").topic
    };
    assert!(matches!(read("a"), Err(TopicsError::NotText(_))));
    assert!(matches!(read("large"), Err(TopicsError::TooLong(_))));
    assert!(matches!(read("folder"), Err(TopicsError::NotAFile(_))));
    assert!(matches!(read("link"), Err(TopicsError::NotAFile(_))));
    assert!(read("b").is_ok() && read("largest").is_ok() && read("Été 2").is_ok());
}

#[test]
fn a_name_stays_in_the_folder() {
    let topics = Tree::new().topics();
    let topic = Topic::read("# T\n");
    for name in ["", "..", "../up", "a/b", "/etc/x", ".hidden", "a\\b"] {
        assert!(
            matches!(topics.read(name), Err(TopicsError::NotAName(_))),
            "{name}"
        );
        assert!(topics.write(name, &topic).is_err(), "{name}");
    }
    for name in ["", "A", "a b", "é", "-a", "a-", "a.b", "readme"] {
        assert!(
            matches!(topics.create(name, &topic), Err(TopicsError::NotAName(_))),
            "{name}"
        );
    }
}

#[test]
fn a_name_is_made_from_a_title() {
    let name = |title: &str| name_of(title);
    assert_eq!(
        name("The page of a project").as_deref(),
        Some("the-page-of-a-project")
    );
    assert_eq!(
        name("  La page d'accueil : œuvre n° 2 ! ").as_deref(),
        Some("la-page-d-accueil-oeuvre-n-2")
    );
    assert_eq!(name("ÉTÉ Straße").as_deref(), Some("ete-strasse"));
    // The accent apart from its letter.
    assert_eq!(name("e\u{301}te\u{301}").as_deref(), Some("ete"));
    // Cut between two words.
    assert_eq!(
        name("Main branches that follow each other between the computers").as_deref(),
        Some("main-branches-that-follow-each-other-between-the")
    );
    assert_eq!(name(&"a".repeat(80)), Some("a".repeat(48)));
    for none in ["", "!?", "鳥", "README"] {
        assert_eq!(name(none), None, "{none}");
    }
}

#[test]
fn a_branch_is_tied_to_the_topics_that_name_it_or_have_its_name() {
    let tree = Tree::new();
    tree.put(
        "page.md",
        "# Page\n\n- Stage: idea\n- Branch: home, feat/scroll\n",
    );
    tree.put("home.md", "# Home\n");
    tree.put("feat-draw.md", "# Draw\n");
    tree.put("tabs.md", "# Tabs\n\n- Branch: feat/scroll\n");
    tree.put("broken.md", [0xff]);
    let entries = tree.topics().list().expect("listed");
    assert_eq!(on(&entries, "home"), ["home", "page"]);
    assert_eq!(on(&entries, "feat/scroll"), ["page", "tabs"]);
    assert_eq!(on(&entries, "feat/draw"), ["feat-draw"]);
    assert_eq!(on(&entries, "broken"), ["broken"]);
    assert_eq!(on(&entries, "main"), Vec::<&str>::new());
    assert_eq!(on(&entries, ""), Vec::<&str>::new());
}

#[test]
fn a_folder_that_a_link_leads_out_of_the_tree_is_neither_read_nor_changed() {
    let topic = Topic::read("# Page\n\n- Stage: idea\n\nWhy.\n");
    let is_refused = |topics: &Topics| {
        let outside = |error: Option<TopicsError>| matches!(error, Some(TopicsError::Outside(_)));
        assert!(outside(topics.list().err()));
        assert!(outside(topics.read("page").err()));
        assert!(outside(topics.write("page", &Topic::read("# Other")).err()));
        assert!(outside(topics.create("new", &topic).err()));
    };
    for link in [".gypaete", DIRECTORY] {
        let (tree, elsewhere) = (Tree::new(), Tree::new());
        elsewhere.put("page.md", topic.text());
        let link = tree.0.join(link);
        fs::create_dir_all(link.parent().expect("it has one")).expect("a directory");
        let there = elsewhere
            .0
            .join(link.strip_prefix(&tree.0).expect("inside"));
        std::os::unix::fs::symlink(there, &link).expect("a link");
        is_refused(&tree.topics());
        assert_eq!(elsewhere.topics().read("page").expect("read"), topic);
        assert_eq!(elsewhere.topics().names().expect("read"), ["page"]);
        // One that leads nowhere yet would be made elsewhere.
        fs::remove_file(&link).expect("removed");
        std::os::unix::fs::symlink(elsewhere.0.join("later"), &link).expect("a link");
        is_refused(&tree.topics());
    }

    // A link inside of the tree is one of its files as any other.
    let tree = Tree::new();
    fs::create_dir_all(tree.0.join("docs/topics")).expect("a directory");
    fs::create_dir_all(tree.0.join(".gypaete")).expect("a directory");
    std::os::unix::fs::symlink("../docs/topics", tree.0.join(DIRECTORY)).expect("a link");
    tree.topics().create("page", &topic).expect("created");
    assert_eq!(tree.topics().names().expect("read"), ["page"]);
}

#[test]
fn what_is_changed_at_the_same_moment_is_all_kept() {
    let tree = Tree::new();
    tree.put("page.md", "# Page\n\n- Stage: idea\n\nWhy.\n");
    std::thread::scope(|scope| {
        for writer in 0..8 {
            let topics = tree.topics();
            scope.spawn(move || {
                for step in 0..10 {
                    let held = topics.hold().expect("held");
                    let mut topic = held.read("page").expect("read");
                    topic.add_step(&format!("step {step} of {writer}"));
                    held.write("page", &topic).expect("written");
                }
            });
        }
    });
    let topic = tree.topics().read("page").expect("read");
    assert_eq!(topic.steps().len(), 80);
    // Nothing is left there, and nothing is made where there is no folder.
    let files = fs::read_dir(tree.0.join(DIRECTORY)).expect("the folder");
    assert_eq!(files.count(), 1);
    let none = Tree::new();
    drop(none.topics().hold().expect("nothing to hold"));
    assert!(!none.0.join(DIRECTORY).exists());
}
