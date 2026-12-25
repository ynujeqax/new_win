use super::*;
use crate::start::{paths::Query, scope::Mode};
use std::{cell::Cell, io, os::windows::fs::OpenOptionsExt, path::Path};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

fn folder(path: &Path) -> Item {
    Query::parse(path.to_str().unwrap())
        .unwrap()
        .unwrap()
        .resolve()
        .unwrap()
}

fn names<'a>(index: &'a Index, text: &str) -> Vec<&'a Path> {
    let mut hits: Vec<_> = index.matches(text).collect();
    hits.sort_by_key(|m| m.score);
    hits.iter()
        .map(|m| index.get(m.index).unwrap().item.path())
        .collect()
}

fn locations(input: &[(&str, bool)]) -> Vec<Option<String>> {
    use windows::Win32::Storage::FileSystem::FILE_ID_INFO;
    let root = Arc::new(Item::from_listing(
        r"C:\fixture".into(),
        Default::default(),
        true,
    ));
    let mut index = Index::default();
    for (i, &(path, directory)) in input.iter().enumerate() {
        let mut id = FILE_ID_INFO::default();
        id.FileId.Identifier = (i as u128 + 1).to_be_bytes();
        index.add(Candidate {
            root: root.clone(),
            item: Item::from_listing(path.into(), id, directory),
        });
    }
    index.labels = labels::build(&index.entries);
    index
        .entries
        .iter()
        .map(|e| index.location(&e.target).map(str::to_owned))
        .collect()
}

#[test]
fn equivalent_location_labels_get_numbers_without_rewriting_the_parent_names() {
    for pair in [["Ї", "І\u{0308}"], ["A B", "A\u{a0}B"]] {
        let [a, b] = pair.map(|parent| format!(r"C:\{parent}\photo.jpg"));
        let labels = locations(&[(&a, false), (&b, false)]);
        let mut numbers = Vec::new();
        for (label, original) in labels.iter().zip(pair) {
            let text = label.as_deref().unwrap();
            assert!(text.ends_with(original), "{text:?}");
            numbers.push(text.split_whitespace().next().unwrap());
        }
        numbers.sort_unstable();
        assert_eq!(numbers, ["1", "2"]);
    }

    // Two visible spellings of the same filename can coexist in one directory.
    let same_folder = locations(&[
        (r"C:\photos\album-Ї.txt", false),
        ("C:\\photos\\album-І\u{0308}.txt", false),
    ]);
    assert!(same_folder.iter().all(Option::is_some));
    assert_ne!(same_folder[0], same_folder[1]);

    let long = locations(&[
        ("C:\\\u{fb03}\u{fb03}\u{fb03}\u{fb03}\\x", false),
        (r"C:\ffiffiffiffi\x", false),
    ]);
    assert!(
        long.iter()
            .all(|label| label.as_ref().unwrap().contains(" · "))
    );

    // Distinct labels stay unnumbered, even when normalization expands a ligature.
    let labels = locations(&[
        (r"C:\Ї\photo.jpg", false),
        (r"C:\І\photo.jpg", false),
        ("C:\\\u{fb03}\\photo.jpg", false),
    ]);
    assert_eq!(
        labels.iter().map(Option::as_deref).collect::<Vec<_>>(),
        [Some("Ї"), Some("І"), Some("\u{fb03}")]
    );
}

#[test]
fn locations_compare_neighbours_across_types_drives_and_nested_suffixes() {
    let labels = locations(&[
        (r"C:\tree\B\old\photos\звіт.txt", false),
        (r"C:\tree\C\new\photos\звіт.txt", true),
        (r"C:\tree\A\old\photos\ЗВІТ.TXT", false),
        (r"C:\tree\C\new\photos\other.txt", false),
        (r"D:\data\index", false),
        (r"C:\data\index", false),
        (r"C:\data\X\files", false),
        (r"C:\X\files", false),
    ]);
    assert_eq!(
        labels.iter().map(|s| s.as_deref()).collect::<Vec<_>>(),
        [
            Some(r"B\old\photos"),
            Some(r"new\photos"),
            Some(r"A\old\photos"),
            None,
            Some(r"D:\data"),
            Some(r"C:\data"),
            Some(r"data\X"),
            Some(r"C:\X")
        ]
    );
}

#[test]
fn short_locations_stay_distinct_even_when_two_families_share_their_endings() {
    let labels = locations(&[
        (r"C:\Північ документація-01\папка\book", false),
        (r"C:\Північ документація-02\папка\book", false),
        (r"C:\Південь документація-01\папка\book", false),
        (r"C:\Південь документація-02\папка\book", false),
    ]);
    for (label, suffix) in labels.iter().zip(["01", "02", "01", "02"]) {
        assert!(label.as_ref().unwrap().contains(suffix));
    }
    assert!(labels[0].as_ref().unwrap().contains("Півн"));
    assert!(labels[2].as_ref().unwrap().contains("Півд"));
    assert_eq!(labels.iter().collect::<HashSet<_>>().len(), 4, "{labels:?}");
}

#[test]
fn compact_locations_with_identical_fragments_keep_whole_graphemes_and_distinct_labels() {
    let labels = locations(&[
        (r"C:\Album👩‍💻A-archive-01\photos\abc", false),
        (r"C:\Album👩‍💻A-archive-02\photos\abc", false),
        (r"C:\Album👩‍💻B-archive-01\photos\abc", false),
        (r"C:\Album👩‍💻B-archive-02\photos\abc", false),
        (r"C:\four👩‍💻-archive-01\photos\xyz", false),
        (r"C:\four👩‍💻-archive-02\photos\xyz", false),
    ]);
    assert_eq!(labels.iter().collect::<HashSet<_>>().len(), 6);
    for (label, (branch, number)) in
        labels
            .iter()
            .zip([("A", "01"), ("A", "02"), ("B", "01"), ("B", "02")])
    {
        let text = label.as_ref().unwrap();
        assert!(
            text.contains(&format!("👩‍💻{branch}")) && text.contains(number),
            "{text}"
        );
    }
    for label in labels[4..].iter().flatten() {
        assert!(label.starts_with("four👩‍💻…"));
    }
}

#[test]
fn only_explicit_names_distinguish_paths_and_respect_hidden_and_moved_exclusions() -> io::Result<()>
{
    let path = std::env::temp_dir().join(format!("names-tree-{}", std::process::id()));
    fs::create_dir(&path)?;
    let a = path.join("alpha");
    let b = path.join("beta");
    let old = path.join("private");
    let moved = path.join("moved");
    for p in [&a, &b, &old] {
        fs::create_dir(p)?;
    }
    let one = a.join("Звіт.txt");
    let two = b.join("Звіт.txt");
    let prefix = path.join("Звіт.txt.bak");
    let middle = path.join("фото_звіт.txt");
    let hidden = path.join("Звіт.txt.hidden");
    for p in [&one, &two, &prefix, &middle, &old.join("Звіт.txt")] {
        fs::write(p, b"content_only")?;
    }
    fs::File::options()
        .write(true)
        .create_new(true)
        .attributes(FILE_ATTRIBUTE_HIDDEN.0)
        .open(&hidden)?;
    let mut scope = Scope::default();
    assert!(Index::scan(&scope, || false).unwrap().entries.is_empty());
    scope.add(Mode::Include, folder(&path)).unwrap();
    scope.add(Mode::Include, folder(&a)).unwrap();
    scope.add(Mode::Exclude, folder(&old)).unwrap();
    fs::rename(&old, &moved)?;
    fs::create_dir(&old)?;
    fs::write(old.join("Звіт.txt"), b"replacement")?;
    let index = Index::scan(&scope, || false).unwrap();
    assert!(!index.partial());
    assert_eq!(names(&index, " ЗВІТ.txt  "), [&one, &two, &prefix, &middle]);
    assert_eq!(names(&index, "alpha"), [&a]);
    for q in ["content_only", "private", "moved", "hidden", ""] {
        assert!(names(&index, q).is_empty(), "{q}");
    }
    let item = index
        .get(index.matches("звіт.txt").next().unwrap().index)
        .unwrap();
    assert_eq!(item.verify(&scope), Ok(()));
    scope.add(Mode::Exclude, folder(&a)).unwrap();
    assert_eq!(item.verify(&scope), Err(Issue::Excluded));
    for p in [
        one,
        two,
        prefix,
        middle,
        hidden,
        old.join("Звіт.txt"),
        moved.join("Звіт.txt"),
    ] {
        fs::remove_file(p)?;
    }
    for p in [a, b, old, moved, path] {
        fs::remove_dir(p)?;
    }
    Ok(())
}

#[test]
fn cancellation_limits_and_replaced_search_roots_are_distinct() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("names-limits-{}", std::process::id()));
    let backup = path.with_extension("old");
    fs::create_dir(&path)?;
    let file = path.join("alpha.bin");
    let other = path.join("beta.bin");
    fs::write(&file, [])?;
    fs::write(&other, [])?;
    let mut scope = Scope::default();
    scope.add(Mode::Include, folder(&path)).unwrap();
    let n = Cell::new(0);
    assert!(
        Index::scan(&scope, || {
            n.set(n.get() + 1);
            n.get() > 1
        })
        .is_none()
    );
    let partial = Index::collect(&scope, || false, 1, || false).unwrap();
    assert!(partial.partial());
    assert_eq!(names(&partial, "bin").len(), 1);
    let expired = Index::collect(&scope, || false, 10, || true).unwrap();
    assert!(expired.partial() && expired.entries.is_empty());
    let index = Index::scan(&scope, || false).unwrap();
    assert!(!index.partial());
    let item = index
        .get(index.matches("alpha").next().unwrap().index)
        .unwrap();
    assert_eq!(item.verify(&Scope::default()), Err(Issue::Excluded));
    fs::rename(&path, &backup)?;
    fs::create_dir(&path)?;
    fs::rename(backup.join("alpha.bin"), &file)?;
    assert_eq!(item.item.verify(), Ok(()));
    assert_eq!(item.verify(&scope), Err(Issue::Changed));
    let blocked = Index::scan(&scope, || false).unwrap();
    assert!(blocked.partial() && blocked.entries.is_empty());
    fs::remove_file(file)?;
    fs::remove_dir(&path)?;
    fs::remove_file(backup.join("beta.bin"))?;
    fs::remove_dir(backup)
}

#[test]
#[ignore = "requires a Windows volume and permission to create hard links"]
fn live_duplicate_targets_have_one_stable_name() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("names-links-{}", std::process::id()));
    fs::create_dir(&path)?;
    let alias = path.join("second.bin");
    let first = path.join("first.bin");
    fs::write(&alias, b"")?;
    fs::hard_link(&alias, &first)?;
    let mut scope = Scope::default();
    scope.add(Mode::Include, folder(&path)).unwrap();
    let index = Index::scan(&scope, || false).unwrap();
    assert!(!index.partial());
    assert_eq!(names(&index, "bin"), [&first]);
    fs::remove_file(first)?;
    fs::remove_file(alias)?;
    fs::remove_dir(path)
}
