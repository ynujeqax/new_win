use super::*;

fn panel(path: &Path) -> Panel {
    Panel {
        location: Location::new(path.to_owned()),
        position: FolderPosition::default(),
        draft: None,
        searching: false,
        hidden: false,
        system: false,
        gallery: false,
        sort: Sort::default(),
    }
}

fn single(path: &Path) -> State {
    State {
        panes: vec![panel(path)],
        active: 0,
        left: 1,
        zoomed: false,
        splits: Splits::default(),
    }
}

#[test]
fn gallery_bits_belong_only_to_present_panes_and_are_absent_in_old_frames() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("new_win-views-{}", std::process::id()));
    fs::create_dir(&path)?;
    let mut state = single(&path);
    state.panes.push(panel(&path));
    let old = state.pack()?;
    assert!(old.starts_with(VERSION));
    assert!(State::decode(&old)?.0.panes.iter().all(|p| !p.gallery));
    state.panes[1].gallery = true;
    let bytes = state.pack()?;
    assert!(bytes.starts_with(GALLERY_VERSION));
    let copy = State::unpack(&bytes, || false)?;
    assert!(!copy.panes[0].gallery && copy.panes[1].gallery);
    assert_eq!(copy.pack()?, bytes);
    for mask in [0, 4, 5, 255] {
        let mut bad = bytes.clone();
        bad[14] = mask;
        assert!(State::decode(&bad).is_err());
    }
    for end in 0..bytes.len() {
        assert!(State::decode(&bytes[..end]).is_err());
    }
    let mut downgraded = bytes;
    downgraded[3] = 6;
    assert!(State::decode(&downgraded).is_err());
    fs::remove_dir(path)
}

#[test]
fn transferred_history_keeps_scroll_without_a_selection_only_in_the_same_folder() -> io::Result<()>
{
    let root = std::env::temp_dir().join(format!("new_win-scroll-{}", std::process::id()));
    let folder = root.join("previous");
    fs::create_dir(&root)?;
    fs::create_dir(&folder)?;
    for name in ["a", "b"] {
        fs::write(folder.join(name), b"")?;
    }
    let rows = RowPosition {
        first: Some("b".into()),
        offset: 1,
        ..Default::default()
    };
    let mut cases = Vec::new();
    for filtering in [false, true] {
        let mut state = single(&folder);
        let loc = &mut state.panes[0].location;
        loc.listing = Arc::new(Listing::read(&folder, || false)?);
        let mut pos = FolderPosition::default();
        if filtering {
            pos.filter = "missing".into();
            pos.before_filter = Some(Box::new(rows.clone()));
        } else {
            pos.rows = rows.clone();
        }
        loc.commit_with_position(
            Move::Open,
            root.clone(),
            Listing::read(&root, || false)?,
            pos.clone(),
        )
        .unwrap();
        cases.push((state.pack()?, pos));
    }
    let back = |frame: &[u8]| -> io::Result<FolderPosition> {
        let mut copy = State::unpack(frame, || false)?;
        let restored = copy.panes[0]
            .location
            .commit_with_position(
                Move::Back,
                folder.clone(),
                Listing::read(&folder, || false)?,
                FolderPosition::default(),
            )
            .unwrap();
        Ok(restored)
    };
    let same = [back(&cases[0].0)?, back(&cases[1].0)?];
    fs::rename(&folder, root.join("moved"))?;
    fs::create_dir(&folder)?;
    fs::write(folder.join("b"), b"")?;
    let replaced = [back(&cases[0].0)?, back(&cases[1].0)?];
    fs::remove_dir_all(&root)?;
    for (index, (_, pos)) in cases.into_iter().enumerate() {
        assert_eq!(same[index], pos);
        assert_eq!(replaced[index].rows, RowPosition::default());
        assert_eq!(replaced[index].before_filter, None);
        assert_eq!(replaced[index].filter, pos.filter);
    }
    Ok(())
}

#[test]
fn transferred_history_does_not_reselect_in_a_replaced_folder() -> io::Result<()> {
    let root =
        std::env::temp_dir().join(format!("new_win-history-identity-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    let history = root.join("previous");
    std::fs::create_dir(&history)?;
    std::fs::write(history.join("same.txt"), b"original")?;
    let mut state = single(&history);
    let loc = &mut state.panes[0].location;
    loc.listing = Arc::new(Listing::read(&history, || false)?);
    let mut previous = FolderPosition::default();
    previous.rows.selected = Some("same.txt".into());
    loc.commit_with_position(
        Move::Open,
        root.clone(),
        Listing::read(&root, || false)?,
        previous,
    )
    .unwrap();
    let frame = state.pack()?;
    std::fs::rename(&history, root.join("moved"))?;
    std::fs::create_dir(&history)?;
    std::fs::write(history.join("same.txt"), b"replacement")?;
    let mut copy = State::unpack(&frame, || false)?;
    let pos = copy.panes[0]
        .location
        .commit_with_position(
            Move::Back,
            history.clone(),
            Listing::read(&history, || false)?,
            FolderPosition::default(),
        )
        .unwrap();
    std::fs::remove_dir_all(root)?;
    assert_eq!(pos.rows.selected, None);
    Ok(())
}

#[test]
fn legacy_history_without_a_directory_id_keeps_the_query_but_drops_stale_rows() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("new_win-legacy-history-{}", std::process::id()));
    fs::create_dir(&root)?;
    let previous = root.join("previous");
    fs::create_dir(&previous)?;
    fs::write(previous.join("same.txt"), b"original")?;
    let mut state = single(&root);
    let rows = RowPosition {
        selected: Some("same.txt".into()),
        ..Default::default()
    };
    // Formats 1–5 did not carry the directory ID for history entries.
    state.panes[0].location.back.push_back(Visit {
        target: Destination::Folder(previous.clone()),
        position: FolderPosition {
            rows: rows.clone(),
            filter: "same".into(),
            ..Default::default()
        },
        origin: FolderOrigin::Unread,
    });
    let v1 = state.pack()?;
    assert!(v1.starts_with(VERSION));
    state.panes[0]
        .location
        .back
        .back_mut()
        .unwrap()
        .position
        .before_filter = Some(Box::new(rows));
    let v5 = state.pack()?;
    assert!(v5.starts_with(FILTER_VERSION));
    fs::rename(&previous, root.join("moved"))?;
    fs::create_dir(&previous)?;
    fs::write(previous.join("same.txt"), b"replacement")?;
    let mut restored = Vec::new();
    for frame in [v1, v5] {
        let mut copy = State::unpack(&frame, || false)?;
        let pos = copy.panes[0]
            .location
            .commit_with_position(
                Move::Back,
                previous.clone(),
                Listing::read(&previous, || false)?,
                FolderPosition::default(),
            )
            .unwrap();
        restored.push(pos);
    }
    fs::remove_dir_all(root)?;
    for pos in restored {
        assert_eq!(pos.filter, "same");
        assert_eq!(pos.rows.selected, None);
        assert!(pos.before_filter.is_none());
    }
    Ok(())
}

#[test]
fn grouped_rows_round_trip_without_blurring_text_or_anchors() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("new_win-group-transfer-{}", std::process::id()));
    fs::create_dir(&root)?;
    let mut state = single(&root);
    let group = Arc::new(RowGroup {
        names: vec!["Фото.png".into(), OsString::from_wide(&[0xd800, 65])],
        focus: Some("other".into()),
        mark: Some("Фото.png".into()),
    });
    let pane = &mut state.panes[0];
    pane.position.rows.group = Some(group.clone());
    pane.position.filter = "о".into();
    pane.position.before_filter = Some(Box::new(pane.position.rows.clone()));
    let visit = Visit {
        target: Destination::Folder(root.join("previous")),
        origin: FolderOrigin::Local([87; 24]),
        position: pane.position.clone(),
    };
    pane.location.back.push_back(visit.clone());
    pane.location.forward.push(visit);
    let data = state.pack()?;
    assert!(data.starts_with(SELECTION_VERSION));
    let restored = State::unpack(&data, || false)?;
    assert_eq!(restored.pack()?, data);
    assert_eq!(restored.panes[0].position, state.panes[0].position);
    for visit in restored.panes[0]
        .location
        .back
        .iter()
        .chain(&restored.panes[0].location.forward)
    {
        assert_eq!(visit.origin, FolderOrigin::Local([87; 24]));
        assert_eq!(visit.position.rows.group, Some(group.clone()));
    }
    for end in 0..data.len() {
        assert!(State::decode(&data[..end]).is_err());
    }
    let mut bad = data.clone();
    bad[3] = 5;
    assert!(State::decode(&bad).is_err());
    let mut bad = data;
    let tag = bad.len() - 25;
    bad[tag] = 3;
    assert!(State::decode(&bad).is_err());
    fs::remove_dir(root)
}

#[test]
fn invalid_or_oversized_groups_are_rejected_as_a_whole() -> io::Result<()> {
    let root = std::env::temp_dir();
    let mut state = single(&root);
    let group = |names| {
        Some(Arc::new(RowGroup {
            names,
            focus: None,
            mark: None,
        }))
    };
    for names in [
        vec![],
        vec!["a".into()],
        vec!["a".into(), "a".into()],
        vec!["a".into(), "../b".into()],
        vec!["a".into(), "b:x".into()],
        vec!["a".into(), OsString::new()],
    ] {
        state.panes[0].position.rows.group = group(names);
        assert!(state.pack().is_err());
    }
    state.panes[0].position.rows.group = group(vec!["X".into(), "Y".into()]);
    let bytes = state.pack()?;
    let encoded = [2, 0, 0, 0, 1, 0, b'X', 0, 1, 0, b'Y', 0];
    let pos = bytes
        .windows(encoded.len())
        .position(|s| s == encoded)
        .unwrap();
    for n in [1u32, MAX_GROUP as u32 + 1, u32::MAX] {
        let mut bad = bytes.clone();
        bad[pos..pos + 4].copy_from_slice(&n.to_le_bytes());
        assert!(State::decode(&bad).is_err());
    }
    for b in [b'X', b'/', b':', 0] {
        let mut bad = bytes.clone();
        bad[pos + 10] = b;
        assert!(State::decode(&bad).is_err());
    }
    state.panes[0].position.rows.selected = Some("X".into());
    assert!(state.pack().is_err());
    state.panes[0].position.rows.selected = None;
    state.panes[0].position.rows.group = group(
        (0..5000)
            .map(|i| format!("{i}-{}", "x".repeat(220)).into())
            .collect(),
    );
    assert!(state.pack().is_err());
    state.panes[0].position.rows.group = group(vec!["X".into(), "Y".into()]);
    state.panes[0].location = Location::home();
    assert!(state.pack().is_err());
    Ok(())
}

#[test]
fn filter_origins_are_bounded_and_never_export_collection_keys() -> io::Result<()> {
    let mut state = single(&std::env::temp_dir());
    let pane = &mut state.panes[0];
    pane.location = Location::home();
    pane.position.filter = "orbit".into();
    pane.position.before_filter = Some(Box::new(RowPosition {
        offset: 35,
        home_focus: Some("private".into()),
        ..Default::default()
    }));
    let bytes = state.pack()?;
    assert!(bytes.starts_with(FILTER_VERSION));
    let copy = State::unpack(&bytes, || false)?;
    let original = copy.panes[0].position.before_filter.as_ref().unwrap();
    assert_eq!(original.offset, 35);
    assert_eq!(original.home_focus, None);
    assert_eq!(copy.pack()?, bytes);
    for n in 0..bytes.len() {
        assert!(State::decode(&bytes[..n]).is_err());
    }
    let mut bad = bytes.clone();
    bad[3] = 4;
    assert!(State::decode(&bad).is_err());
    // A page can never own a directory type filter or a non-boolean flag.
    let kind = bytes.len() - (2 + 8 + 6 + 2);
    for (at, value) in [(kind, 1), (kind, 255), (kind + 1, 2)] {
        let mut bad = bytes.clone();
        bad[at] = value;
        assert!(State::decode(&bad).is_err());
    }
    let mut bad = bytes;
    bad.push(0);
    assert!(State::decode(&bad).is_err());
    state.panes[0].position.filter = " ".into();
    assert!(state.pack().is_err());
    state.panes[0].position.filter = "orbit".into();
    state.panes[0]
        .position
        .before_filter
        .as_mut()
        .unwrap()
        .first = Some("private".into());
    assert!(state.pack().is_err());
    Ok(())
}

#[test]
fn folder_kind_tags_round_trip_and_unknown_tags_fail() -> io::Result<()> {
    let mut state = single(&std::env::temp_dir());
    for (tag, kind) in KindFilter::OPTIONS.into_iter().enumerate() {
        state.panes[0].position.kind = kind;
        let mut bytes = state.pack()?;
        assert_eq!(State::decode(&bytes)?.0.panes[0].position.kind, kind);
        if kind == KindFilter::All {
            assert!(bytes.starts_with(VERSION));
            continue;
        }
        assert!(bytes.starts_with(FILTER_VERSION));
        let at = bytes.len() - 10;
        assert_eq!(bytes[at], tag as u8);
        bytes[at] = KindFilter::OPTIONS.len() as u8;
        assert!(State::decode(&bytes).is_err());
    }
    Ok(())
}

#[test]
fn all_panes_keep_both_stacks_exact_names_and_empty_drafts() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("new_win-tabs-{}", std::process::id()));
    fs::create_dir(&path)?;
    let mut state = State {
        panes: Vec::new(),
        left: 2,
        active: 2,
        zoomed: true,
        splits: Splits([17000, 25000, 48000]),
    };
    for (index, column) in [
        Column::Name,
        Column::Created,
        Column::Size,
        Column::Modified,
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = panel(&path);
        p.draft = [None, Some(""), Some("C:\\Ще не готово"), Some("🙂")][index].map(String::from);
        p.sort = Sort {
            column,
            descending: index > 0,
        };
        p.hidden = index % 2 == 0;
        p.system = index == 2;
        p.searching = index == 1;
        p.position = FolderPosition {
            filter: format!("Тест {index}"),
            rows: RowPosition {
                selected: Some(OsString::from_wide(&[0xd800, b'x' as u16])),
                group: None,
                first: Some("🧰.txt".into()),
                offset: 100_000 + index,
                home_focus: None,
            },
            ..Default::default()
        };
        for n in 0..HISTORY_LIMIT {
            let v = Visit {
                target: Destination::Folder(path.join(format!("history-{n}"))),
                position: p.position.clone(),
                origin: FolderOrigin::Unread,
            };
            if n < 2 {
                p.location.forward.push(v);
            } else {
                p.location.back.push_back(v);
            }
        }
        state.panes.push(p);
    }
    let bytes = state.pack()?;
    let file = path.join("new.txt");
    fs::write(&file, "new")?;
    let mut restored = State::unpack(&bytes, || false)?;
    assert_eq!(
        (
            restored.panes.len(),
            restored.left,
            restored.active,
            restored.zoomed
        ),
        (4, 2, 2, true)
    );
    assert_eq!(restored.pack()?, bytes);
    assert_eq!(restored.splits, state.splits);
    assert!(Arc::ptr_eq(
        &restored.panes[0].location.listing,
        &restored.panes[3].location.listing,
    ));
    for (from, to) in state.panes.iter().zip(&mut restored.panes) {
        assert_eq!(to.location.listing.entries.len(), 1);
        assert_eq!(to.location.listing.entries[0].name, "new.txt");
        assert_eq!(from.position, to.position);
        assert_eq!(from.sort, to.sort);
        assert_eq!(from.draft, to.draft);
        assert_eq!(from.hidden, to.hidden);
        assert_eq!(from.system, to.system);
        assert_eq!(from.searching, to.searching);
        assert_eq!(
            to.location.forward(),
            Some(path.join("history-1").as_path())
        );
        assert_eq!(to.location.back(), Some(path.join("history-127").as_path()));
        assert_eq!(
            to.location.commit_with_position(
                Move::Back,
                path.join("history-127"),
                Listing::default(),
                FolderPosition::default()
            ),
            Some(from.position.clone())
        );
    }
    fs::remove_file(file)?;
    fs::remove_dir(path)
}

#[test]
fn favorites_roundtrip_uses_no_paths_or_collection_data_in_either_history_stack() -> io::Result<()>
{
    let mut state = single(Path::new(r"C:\ignored"));
    let p = &mut state.panes[0];
    p.location = Location::home();
    let pos = |offset| FolderPosition {
        filter: format!("query {offset}"),
        rows: RowPosition {
            offset,
            ..Default::default()
        },
        ..Default::default()
    };
    p.location
        .visit_page(Move::Open, Page::Favorites, pos(1))
        .unwrap();
    p.position = pos(2);
    let bytes = state.pack()?;
    assert!(bytes.starts_with(FAVORITES_VERSION));
    assert_eq!(bytes[14], 2);
    assert_eq!(State::decode(&bytes)?.1, [None]);
    state.panes[0].position.rows.home_focus = Some("private selection".into());
    assert_eq!(state.pack()?, bytes);
    assert!(State::unpack(&bytes, || true).is_err());
    for n in 0..bytes.len() {
        assert!(State::decode(&bytes[..n]).is_err());
    }
    for tag in [3, 4, 255] {
        let mut invalid = bytes.clone();
        invalid[14] = tag;
        assert!(State::decode(&invalid).is_err());
    }
    let mut wrong_version = bytes.clone();
    wrong_version[3] = 3;
    assert!(State::decode(&wrong_version).is_err());
    let mut restored = State::unpack(&bytes, || false)?;
    assert_eq!(restored.pack()?, bytes);
    let p = &mut restored.panes[0];
    assert_eq!(p.location.page(), Some(Page::Favorites));
    assert_eq!(p.position, pos(2));
    p.position = p
        .location
        .visit_home(Move::Back, p.position.clone())
        .unwrap();
    assert_eq!(p.position, pos(1));
    let forward = restored.pack()?;
    assert!(forward.starts_with(FAVORITES_VERSION));
    let mut second = State::unpack(&forward, || false)?;
    let p = &mut second.panes[0];
    assert_eq!(p.location.next_page(Move::Forward), Some(Page::Favorites));
    assert_eq!(
        p.location
            .visit_page(Move::Forward, Page::Favorites, p.position.clone()),
        Some(pos(2))
    );
    p.location.visit_home(Move::Open, pos(3)).unwrap();
    let back = second.pack()?;
    assert!(back.starts_with(FAVORITES_VERSION));
    let mut third = State::unpack(&back, || false)?;
    assert_eq!(
        third.panes[0]
            .location
            .visit_page(Move::Back, Page::Favorites, pos(4)),
        Some(pos(3))
    );
    Ok(())
}

#[test]
fn home_frame_never_visits_the_filesystem_or_encodes_a_row_as_a_path() -> io::Result<()> {
    let mut state = single(Path::new(r"C:\ignored"));
    let p = &mut state.panes[0];
    p.location = Location::home();
    p.position.filter = "Головна".into();
    p.position.rows.offset = 25;
    let bytes = state.pack()?;
    assert!(bytes.starts_with(PAGE_VERSION));
    let (decoded, ids) = State::decode(&bytes)?;
    assert_eq!(ids, [None]);
    assert!(decoded.panes[0].location.folder().is_none());
    let restored = State::unpack(&bytes, || false)?;
    assert_eq!(restored.panes[0].position, state.panes[0].position);
    assert_eq!(restored.pack()?, bytes);
    assert!(State::unpack(&bytes, || true).is_err());
    state.panes[0].position.rows.home_focus = Some("local only".into());
    assert_eq!(state.pack()?, bytes);
    for n in 0..bytes.len() {
        assert!(State::decode(&bytes[..n]).is_err());
    }
    for tag in [0, 2, 255] {
        let mut bad = bytes.clone();
        bad[14] = tag;
        assert!(State::decode(&bad).is_err());
    }
    state.panes[0].position.rows.selected = Some("wrong".into());
    assert!(state.pack().is_err());
    Ok(())
}

#[test]
fn favorites_in_another_pane_do_not_bypass_checks_for_an_active_folder() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("new_win-fav-tabs-{}", std::process::id()));
    fs::create_dir(&path)?;
    let mut state = single(&path);
    let mut favorites = panel(&path);
    favorites.location = Location::for_page(Page::Favorites);
    favorites.position.filter = "Звіт".into();
    state.panes.push(favorites);
    state.splits = Splits([18000, 32768, 32768]);
    let data = state.pack()?;
    let (decoded, ids) = State::decode(&data)?;
    assert!(ids[0].is_some() && ids[1].is_none());
    assert_eq!(decoded.panes[1].location.page(), Some(Page::Favorites));
    assert_eq!(State::unpack(&data, || false)?.pack()?, data);
    fs::remove_dir(path)?;
    assert!(State::unpack(&data, || false).is_err());
    Ok(())
}

#[test]
fn mixed_history_keeps_distinct_home_entries_while_folders_are_checked() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("new_win-mixed-{}", std::process::id()));
    fs::create_dir(&path)?;
    let mut state = single(&path);
    let mut page = panel(&path);
    page.location = Location::home();
    let first = FolderPosition {
        filter: "one".into(),
        ..Default::default()
    };
    let mut second = first.clone();
    second.filter = "two".into();
    let loc = &mut state.panes[0].location;
    *loc = Location::home();
    loc.commit_with_position(Move::Open, path.clone(), Listing::default(), first.clone())
        .unwrap();
    loc.visit_home(Move::Open, FolderPosition::default())
        .unwrap();
    loc.commit_with_position(Move::Back, path.clone(), Listing::default(), second.clone())
        .unwrap();
    state.panes.push(page);
    state.splits = Splits([20000, 32768, 32768]);
    let bytes = state.pack()?;
    let mut restored = State::unpack(&bytes, || false)?;
    assert_eq!(restored.pack()?, bytes);
    assert_eq!(restored.splits, state.splits);
    let loc = &mut restored.panes[0].location;
    assert_eq!(loc.folder(), Some(path.as_path()));
    assert_eq!(
        loc.clone()
            .visit_home(Move::Back, FolderPosition::default()),
        Some(first)
    );
    assert_eq!(
        loc.visit_home(Move::Forward, FolderPosition::default()),
        Some(second)
    );
    fs::remove_dir(&path)?;
    assert!(State::unpack(&bytes, || false).is_err());
    Ok(())
}

#[test]
fn sized_frames_reject_missing_excess_and_hidden_dividers() -> io::Result<()> {
    let path = std::env::temp_dir();
    let mut state = single(&path);
    state.panes.push(panel(&path));
    let original = state.pack()?;
    assert!(original.starts_with(VERSION));
    assert_eq!(State::decode(&original)?.0.splits, Splits::default());

    state.splits = Splits([29000, 32768, 32768]);
    let bytes = state.pack()?;
    assert!(bytes.starts_with(SIZED_VERSION));
    assert_eq!(bytes.len(), original.len() + 6);
    assert_eq!(State::decode(&bytes)?.0.splits, state.splits);
    for n in 0..bytes.len() {
        assert!(State::decode(&bytes[..n]).is_err());
    }
    for (offset, value) in [(8, 0u16), (10, 1), (12, 65535)] {
        let mut bad = bytes.clone();
        bad[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        assert!(State::decode(&bad).is_err());
    }
    let mut bad = bytes;
    bad.push(0);
    assert!(State::decode(&bad).is_err());
    state.panes.pop();
    assert!(state.pack().is_err());
    Ok(())
}

#[test]
fn invalid_layout_fields_lengths_and_trailing_data_are_rejected() -> io::Result<()> {
    for count in 0..=5 {
        for left in 0..=3 {
            let ok = [(1, 1), (2, 1), (3, 1), (3, 2), (4, 2)].contains(&(count, left));
            assert_eq!(layout(count, left, 0, false).is_ok(), ok);
            assert!(layout(count, left, count, false).is_err());
        }
    }
    for path in [
        r"C:drive",
        r"..\relative",
        r"\\server\data",
        r"\\.\NUL",
        r"C:\a\..\b",
        r"C:\a:s",
    ] {
        assert!(disk_path(Path::new(path)).is_err());
    }
    let bytes = single(&std::env::temp_dir()).pack()?;
    for n in 0..bytes.len() {
        assert!(State::decode(&bytes[..n]).is_err());
    }
    let mut bad = bytes.clone();
    bad.push(0);
    assert!(State::decode(&bad).is_err());
    let len = bytes.len();
    for (at, value) in [
        (3, 0),
        (4, 5),
        (5, 2),
        (6, 1),
        (7, 1),
        (7, 2),
        (33, 255),
        (34, 0),
        (len - 7, 5),
        (len - 6, 2),
        (len - 1, 129),
    ] {
        let mut bad = bytes.clone();
        bad[at] = value;
        assert!(State::decode(&bad).is_err(), "at {at}");
    }
    assert!(State::decode(&vec![0; MAX_BYTES + 1]).is_err());
    let mut p = single(&std::env::temp_dir());
    p.panes[0].draft = Some("x\0y".into());
    assert!(p.pack().is_err());
    p.panes[0].draft = Some("😀".repeat(MAX_UNITS / 2 + 1));
    assert!(p.pack().is_err());
    let mut writer = Writer(vec![0; MAX_BYTES - 3]);
    assert!(writer.string(OsStr::new("a")).is_err());
    Ok(())
}

#[test]
fn sender_rejects_empty_paths_and_non_leaf_row_names_like_the_receiver() {
    let mut state = single(&std::env::temp_dir());
    for name in ["", "..", r"nested\a", "a/b", "c:stream"] {
        state.panes[0].position.rows.selected = Some(name.into());
        assert!(state.pack().is_err(), "accepted {name:?}");
    }
    state.panes[0].position.rows.selected = None;
    state.panes[0].position.filter = "z".into();
    state.panes[0].position.before_filter = Some(Box::new(RowPosition {
        first: Some("a/b".into()),
        ..Default::default()
    }));
    assert!(state.pack().is_err());
}

#[test]
fn replacing_a_loaded_folder_before_packing_must_not_send_its_replacement() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("nw-source-{}", std::process::id()));
    let path = root.join("open");
    let moved = root.join("moved");
    fs::create_dir(&root)?;
    fs::create_dir(&path)?;
    fs::write(path.join("same.txt"), b"first")?;
    let mut state = single(&path);
    let refresh = |state: &mut State| -> io::Result<()> {
        let listing = Listing::read(&path, || false)?;
        assert!(
            state.panes[0]
                .location
                .commit(Move::Refresh, path.clone(), listing)
        );
        Ok(())
    };
    refresh(&mut state)?;
    state.panes[0].position.rows.selected = Some("same.txt".into());
    let earlier = state.pack()?;
    fs::rename(&path, &moved)?;
    fs::create_dir(&path)?;
    fs::write(path.join("same.txt"), b"replacement")?;
    let replaced = state.pack();
    refresh(&mut state)?;
    let current = state.pack()?;
    fs::remove_file(path.join("same.txt"))?;
    fs::remove_file(moved.join("same.txt"))?;
    fs::remove_dir(path)?;
    fs::remove_dir(moved)?;
    fs::remove_dir(root)?;
    assert_ne!(current, earlier);
    assert!(
        replaced.is_err(),
        "accepted a new folder before the first refresh"
    );
    Ok(())
}

#[test]
fn changed_second_folder_or_cancellation_rejects_the_entire_tab() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("new_win-handoff-{}", std::process::id()));
    let old = path.join("old");
    let second = path.join("second");
    fs::create_dir(&path)?;
    fs::create_dir(&second)?;
    let mut state = single(&path);
    state.panes.push(panel(&second));
    let bytes = state.pack()?;
    assert_eq!(
        State::unpack(&bytes, || true).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    fs::rename(&second, &old)?;
    fs::create_dir(&second)?;
    assert_eq!(
        State::unpack(&bytes, || false).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    fs::remove_dir(&second)?;
    fs::remove_dir(&old)?;
    fs::remove_dir(path)
}
