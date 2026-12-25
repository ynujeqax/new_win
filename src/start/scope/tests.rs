use super::*;
use std::{fs, io};

fn query(path: &Path) -> Query {
    Query::parse(path.to_str().unwrap()).unwrap().unwrap()
}

fn resolve(path: &Path) -> Item {
    query(path).resolve().unwrap()
}

#[test]
fn exclusions_match_boundaries_and_actual_ancestors_after_rename() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("scope-rule-{}", std::process::id()));
    let private = root.join("Особисте");
    let similar = root.join("Особисте2");
    let nested = private.join("Папка");
    let moved = root.join("moved");
    fs::create_dir(&root)?;
    fs::create_dir(&private)?;
    fs::create_dir(&nested)?;
    fs::create_dir(&similar)?;
    let name = "звіт 1.txt";
    fs::write(nested.join(name), b"original")?;
    let mut scope = Scope::default();
    assert_eq!(scope.roots().count(), 0);
    let file = resolve(&nested.join(name));
    assert_eq!(
        scope.add(Mode::Include, file.clone()),
        Err(Conflict::NotDirectory)
    );
    scope.add(Mode::Include, resolve(&root)).unwrap();
    scope.add(Mode::Include, resolve(&nested)).unwrap();
    assert_eq!(scope.verify(&file), Ok(()));
    scope.add(Mode::Exclude, resolve(&private)).unwrap();
    assert_eq!(scope.roots().count(), 1);
    assert_eq!(
        scope.add(Mode::Include, resolve(&nested)),
        Err(Conflict::Excluded)
    );
    assert_eq!(scope.verify(&file), Err(Issue::Excluded));
    assert_eq!(
        scope.resolve(query(&root.join("ОСОБИСТЕ").join("missing"))),
        Err(Issue::Excluded)
    );
    assert!(scope.resolve(query(&similar)).unwrap().is_directory());
    let saved = store::encode(&scope);
    fs::rename(&private, &moved)?;
    fs::create_dir(&private)?;
    let mut reopened = store::decode(saved.as_bytes())?;
    assert_eq!(scope, reopened);
    assert_eq!(reopened.resolve(query(&private)), Err(Issue::Excluded));
    assert_eq!(reopened.resolve(query(&moved)), Err(Issue::Excluded));
    assert_eq!(
        reopened.resolve(query(&moved.join("Папка").join(name))),
        Err(Issue::Excluded)
    );
    assert_eq!(
        reopened.resolve(query(&moved.join("absent"))),
        Err(Issue::Excluded)
    );
    let rule = reopened.rules()[1].clone();
    assert!(reopened.remove(&rule));
    assert!(!reopened.remove(&rule));
    assert_eq!(reopened.roots().count(), 1);
    assert_eq!(
        reopened
            .resolve(query(&moved.join("Папка").join(name)))
            .unwrap()
            .id(),
        file.id()
    );
    fs::remove_file(moved.join("Папка").join(name))?;
    fs::remove_dir(moved.join("Папка"))?;
    fs::remove_dir(moved)?;
    fs::remove_dir(private)?;
    fs::remove_dir(similar)?;
    fs::remove_dir(root)
}

#[test]
fn scope_rejects_duplicate_and_inconsistent_records_and_preserves_limits() {
    let mut data = Scope::default();
    let rule = |i: usize| {
        Item::from_request(Path::new(&format!(r"C:\Test {i}")), &format!("d{i:048x}")).unwrap()
    };
    for i in 0..Scope::LIMIT {
        data.add(Mode::Include, rule(i)).unwrap();
    }
    let before = data.clone();
    assert_eq!(
        data.add(Mode::Include, rule(1)),
        Err(Conflict::AlreadyListed)
    );
    assert_eq!(data.add(Mode::Exclude, rule(99)), Err(Conflict::Full));
    assert_eq!(data, before);
    data.add(Mode::Exclude, rule(1)).unwrap();
    let text = store::encode(&data);
    assert_eq!(store::decode(text.as_bytes()).unwrap(), data);
    for invalid in [
        String::new(),
        text.trim_end().into(),
        text.replace(".v1", ".v2"),
        text.replace("+\t", "?\t"),
        text.replace("\td", "\tf"),
        text.replace("C:\\Test 2", "..\\Test 2"),
        format!("{text}{}\n", text.lines().nth(1).unwrap()),
        text.replace("Test 3\n", "Test 3\textra\n"),
    ] {
        assert!(store::decode(invalid.as_bytes()).is_err());
    }
    assert!(store::decode(&[0xff]).is_err());
}

#[test]
#[ignore = "requires the Windows user DPAPI profile"]
fn live_protected_locations_reopen_and_reject_conflicting_updates() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("scope-privacy-{}", std::process::id()));
    fs::create_dir(&root)?;
    let private = root.join("Тест & приватне");
    fs::create_dir(&private)?;
    let store = Store(root.clone());
    let empty = store.load()?;
    assert!(empty.rules().is_empty());
    let mut edit = empty.clone();
    edit.add(Mode::Exclude, resolve(&private)).unwrap();
    store.save(&empty, &edit)?;
    assert_eq!(Store(root.clone()).load()?, edit);
    let path = root.join("locations.v1");
    let bytes = fs::read(&path)?;
    let name = private.to_str().unwrap().as_bytes();
    assert!(!bytes.windows(name.len()).any(|s| s == name));
    assert_eq!(
        store.save(&empty, &empty).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(fs::read(&path)?, bytes);
    let long = format!(r"C:\{}tail", "segment\\".repeat(70));
    let window_only = Item::from_window_request(Path::new(&long), &format!("d{:048x}", 7)).unwrap();
    let mut invalid = edit.clone();
    invalid.add(Mode::Include, window_only).unwrap();
    assert_eq!(
        store.save(&edit, &invalid).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(Store(root.clone()).load()?, edit);

    assert_eq!(fs::read(&path)?, bytes);
    store.save(&edit, &empty)?;
    assert_eq!(store.load()?, empty);
    fs::write(&path, b"broken")?;
    assert!(store.load().is_err());
    assert!(store.save(&empty, &edit).is_err());
    assert_eq!(fs::read(&path)?, b"broken");
    fs::remove_file(path)?;
    fs::remove_file(root.join("locations.lock"))?;
    fs::remove_dir(private)?;
    fs::remove_dir(root)
}
