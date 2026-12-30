use std::collections::HashSet;

use super::*;
use crate::notes::{VaultTreeKind, VaultTreeRow};

struct Vault(PathBuf);

impl Vault {
    fn new(files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("orbit-move-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let vault = Self(dunce::canonicalize(root).unwrap());
        for (path, text) in files {
            vault.write(path, text);
        }
        vault
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap_or_else(|err| panic!("{path}: {err}"))
    }

    fn index(&self) -> VaultIndex {
        VaultIndex::scan(std::slice::from_ref(&self.0))
    }

    fn change(&self, item: &str, folder: &str) -> Option<VaultMove> {
        VaultMove::into_folder(&self.0, &self.0.join(item), &on_disk(&self.0, folder))
    }

    /// Moves `item` and fixes the links, as the app does. Returns the notes rewritten.
    fn run(&self, item: &str, folder: &str) -> Vec<String> {
        let index = self.index();
        let change = self.change(item, folder).unwrap();
        change.run().unwrap();
        let fixed = LinkFixer::new(&index, &change).apply(None);
        assert_eq!(fixed.failed, Vec::<PathBuf>::new());
        let mut changed: Vec<String> = fixed
            .changed
            .iter()
            .map(|path| relative(&self.0, path).unwrap())
            .collect();
        changed.sort();
        changed
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Moves `item` to `folder` and says how the text of `note` ends up.
fn after(files: &[(&str, &str)], item: &str, folder: &str, note: &str) -> String {
    let vault = Vault::new(files);
    vault.run(item, folder);
    vault.read(note)
}

#[test]
fn an_item_goes_into_another_folder_of_its_vault_only() {
    let vault = Vault::new(&[("A/B/x.md", ""), ("C/y.md", "")]);
    let to = |item, folder| vault.change(item, folder).map(|change| change.to);
    assert_eq!(to("A/B/x.md", "C").as_deref(), Some("C/x.md"));
    assert_eq!(to("A/B", "").as_deref(), Some("B"));
    assert_eq!(to("A/B/x.md", "A/B"), None, "already there");
    assert_eq!(to("A", "A"), None, "into itself");
    assert_eq!(to("A", "A/B"), None, "into what is inside it");
    let other = Vault::new(&[("z.md", "")]);
    let across = VaultMove::into_folder(&vault.0, &vault.0.join("C/y.md"), &other.0);
    assert_eq!(across, None, "another vault");
    assert_eq!(VaultMove::into_folder(&vault.0, &vault.0, &other.0), None);
}

#[test]
fn a_move_never_writes_over_what_is_there() {
    let vault = Vault::new(&[("a.md", "one"), ("B/a.md", "two"), ("C/B/c.md", "")]);
    for (item, folder) in [("a.md", "B"), ("B", "C")] {
        let err = vault.change(item, folder).unwrap().run().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }
    assert_eq!(vault.read("a.md"), "one");
    assert_eq!(vault.read("B/a.md"), "two");
    assert!(rename_to_new(&vault.0.join("C/B"), &vault.0.join("B")).is_err());
}

#[test]
fn a_folder_goes_with_everything_in_it() {
    let vault = Vault::new(&[
        ("A/x.md", "x"),
        ("A/img/p.png", "p"),
        ("A/.hidden", "h"),
        ("B/y.md", ""),
    ]);
    vault.run("A", "B");
    assert_eq!(vault.read("B/A/x.md"), "x");
    assert_eq!(vault.read("B/A/img/p.png"), "p");
    assert_eq!(vault.read("B/A/.hidden"), "h");
    assert!(!vault.0.join("A").exists());
}

#[test]
fn a_link_by_name_stays_as_it_is() {
    let vault = Vault::new(&[
        ("Plan.md", ""),
        ("Home.md", "[[Plan]] [[plan#Goals|goals]]"),
        ("P/x.md", ""),
    ]);
    assert!(vault.run("Plan.md", "P").is_empty());
}

#[test]
fn a_link_by_path_follows_the_note() {
    let text = "---\nrelated: \"[[Old/Plan]]\"\n---\n[[Old/Plan]] ![[Old/Plan.md#Goals|the goals]] | [[Old/Plan\\|bar]] |\r\n`[[Old/Plan]]`\n```\n[[Old/Plan]]\n```\n[[Other]]";
    let files = [("Old/Plan.md", ""), ("Home.md", text), ("New/x.md", "")];
    assert_eq!(
        after(&files, "Old/Plan.md", "New", "Home.md"),
        "---\nrelated: \"[[New/Plan]]\"\n---\n[[New/Plan]] ![[New/Plan.md#Goals|the goals]] | [[New/Plan\\|bar]] |\r\n`[[Old/Plan]]`\n```\n[[Old/Plan]]\n```\n[[Other]]"
    );
    assert_eq!(
        after(&files, "Old", "New", "Home.md")
            .matches("New/Old/Plan")
            .count(),
        4
    );
    assert_eq!(
        after(&files, "Old/Plan.md", "", "Home.md")
            .matches("[[Plan")
            .count(),
        4
    );
}

#[test]
fn a_name_two_notes_share_goes_on_meaning_the_same_one() {
    // `[[Plan]]` is the one with the shortest path.
    let files = [
        ("A/Plan.md", "a"),
        ("Long/Plan.md", "long"),
        ("Home.md", "[[Plan]]"),
        ("Deep/Er/x.md", ""),
    ];
    assert_eq!(
        after(&files, "A/Plan.md", "Deep/Er", "Home.md"),
        "[[Deep/Er/Plan]]"
    );
    assert_eq!(after(&files, "Long/Plan.md", "", "Home.md"), "[[A/Plan]]");
}

#[test]
fn markdown_links_follow_the_note_and_the_files() {
    let files = [
        (
            "Work/Plan.md",
            "[a](Notes.md) [b](../Home.md#Top) ![c](img/my%20pic.png \"title\") [d](<img/my pic.png>) [e](https://x.com/a.md) [f](#here) [g](../../out.rs) [h](missing.md) `[i](Notes.md)`",
        ),
        ("Work/Notes.md", "[p](Plan.md) [q](./Plan.md)"),
        ("Work/img/my pic.png", ""),
        ("Home.md", "[p](Work/Plan.md) [r](/Work/Plan.md) [n](Plan.md)"),
        ("Old stuff/2025/x.md", ""),
    ];
    let vault = Vault::new(&files);
    let changed = vault.run("Work/Plan.md", "Old stuff/2025");
    assert_eq!(
        changed,
        ["Home.md", "Old stuff/2025/Plan.md", "Work/Notes.md"]
    );
    assert_eq!(
        vault.read("Old stuff/2025/Plan.md"),
        "[a](../../Work/Notes.md) [b](../../Home.md#Top) ![c](../../Work/img/my%20pic.png \"title\") [d](<../../Work/img/my pic.png>) [e](https://x.com/a.md) [f](#here) [g](../../out.rs) [h](missing.md) `[i](Notes.md)`"
    );
    assert_eq!(
        vault.read("Work/Notes.md"),
        "[p](../Old%20stuff/2025/Plan.md) [q](../Old%20stuff/2025/Plan.md)"
    );
    assert_eq!(
        vault.read("Home.md"),
        "[p](Old%20stuff/2025/Plan.md) [r](/Old%20stuff/2025/Plan.md) [n](Plan.md)"
    );
}

#[test]
fn a_folder_that_moves_keeps_the_links_inside_it() {
    let files = [
        (
            "W/a.md",
            "[b](b.md) [c](sub/c.md) [h](../Home.md) ![[W/img/x.png]]",
        ),
        ("W/b.md", "[[a]]"),
        ("W/sub/c.md", "[a](../a.md)"),
        ("W/img/x.png", ""),
        ("Home.md", "![](W/img/x.png) [w](W/)"),
        ("Z/z.md", ""),
    ];
    let vault = Vault::new(&files);
    assert_eq!(vault.run("W", "Z"), ["Home.md", "Z/W/a.md"]);
    assert_eq!(
        vault.read("Z/W/a.md"),
        "[b](b.md) [c](sub/c.md) [h](../../Home.md) ![[Z/W/img/x.png]]"
    );
    assert_eq!(vault.read("Home.md"), "![](Z/W/img/x.png) [w](Z/W/)");
}

#[test]
fn a_file_outside_the_vault_is_still_reached() {
    let vault = Vault::new(&[
        ("V/a.md", "[code](../src/main.rs)"),
        ("V/In/x.md", ""),
        ("src/main.rs", ""),
    ]);
    let root = vault.0.join("V");
    let index = VaultIndex::scan(std::slice::from_ref(&root));
    let change = VaultMove::into_folder(&root, &root.join("a.md"), &root.join("In")).unwrap();
    change.run().unwrap();
    LinkFixer::new(&index, &change).apply(None);
    assert_eq!(vault.read("V/In/a.md"), "[code](../../src/main.rs)");
}

#[test]
fn moving_back_brings_the_links_back() {
    let files = [
        ("A/Plan.md", "[h](../Home.md) [[B/Other]] é"),
        ("B/Other.md", "[[A/Plan]] [p](../A/Plan.md)"),
        ("Home.md", "[a%C3%A9](A/Plan.md) [[A/Plan|x]]"),
    ];
    let vault = Vault::new(&files);
    vault.run("A", "B");
    vault.run("B/A", "");
    for (path, text) in files {
        assert_eq!(vault.read(path), text, "{path}");
    }
}

#[test]
fn the_open_note_is_left_to_the_editor() {
    let vault = Vault::new(&[("A/x.md", ""), ("Home.md", "[[A/x]]"), ("B/y.md", "")]);
    let index = vault.index();
    let change = vault.change("A/x.md", "B").unwrap();
    change.run().unwrap();
    let fixer = LinkFixer::new(&index, &change);
    let home = vault.0.join("Home.md");
    assert!(fixer.apply(Some(&home)).changed.is_empty());
    assert_eq!(vault.read("Home.md"), "[[A/x]]");
    let unsaved = fixer.fix(&home, "more text\n[[A/x]]");
    assert_eq!(unsaved.as_deref(), Some("more text\n[[B/x]]"));
}

#[test]
fn a_link_from_another_vault_follows_the_note() {
    let one = Vault::new(&[("A/x.md", ""), ("B/y.md", "")]);
    let two = Vault::new(&[("n.md", "[[A/x]] [[C/w]]"), ("C/w.md", "")]);
    let index = VaultIndex::scan(&[one.0.clone(), two.0.clone()]);
    let change = one.change("A/x.md", "B").unwrap();
    change.run().unwrap();
    LinkFixer::new(&index, &change).apply(None);
    assert_eq!(two.read("n.md"), "[[B/x]] [[C/w]]");
}

#[test]
fn the_index_follows_a_move_without_reading_the_vault() {
    let vault = Vault::new(&[
        ("A/x.md", "# X\n[[Home]] [[y]]"),
        ("B/y.md", "# Y"),
        ("Home.md", "[[A/x]]"),
    ]);
    let all: HashSet<PathBuf> = ["A", "B", "B/A"].iter().map(|f| vault.0.join(f)).collect();
    let rows = |index: &VaultIndex| index.tree_rows(None, &all);
    for (item, folder) in [("A/x.md", "B"), ("B", "A"), ("A/B", ""), ("B/x.md", "A")] {
        let mut index = vault.index();
        let change = vault.change(item, folder).unwrap();
        change.run().unwrap();
        index.follow_move(&change);
        let read = vault.index();
        assert_eq!(rows(&index), rows(&read), "{item} to {folder}");
        assert_eq!(index.notes(), read.notes());
        let home = vault.0.join("Home.md");
        assert_eq!(index.backlinks_for(&home), read.backlinks_for(&home));
    }
}

#[test]
fn a_folder_without_files_stays_in_the_tree() {
    let vault = Vault::new(&[("A/x.md", ""), ("Home.md", ""), ("Files/only.png", "")]);
    fs::create_dir_all(vault.0.join("Empty/Inner")).unwrap();
    fs::create_dir_all(vault.0.join(".git/refs")).unwrap();
    let folders = || -> Vec<String> {
        let open = [vault.0.join("Empty")].into();
        let rows: Vec<VaultTreeRow> = vault.index().tree_rows(None, &open);
        rows.into_iter()
            .filter(|row| row.kind == VaultTreeKind::Folder)
            .map(|row| row.relative_path)
            .collect()
    };
    assert_eq!(folders(), ["A", "Empty", "Empty/Inner"]);
    vault.run("A/x.md", "Empty/Inner");
    assert_eq!(folders(), ["A", "Empty", "Empty/Inner"]);
}
