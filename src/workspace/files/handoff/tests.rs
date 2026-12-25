mod live;

use super::*;
use std::fs;

fn setup() -> Result<(Window, Files)> {
    let mut win = Window::isolated(Surface::Files)?;
    win.resize_hidden(1200, 800)?;
    let mut files = Files::new(&mut win, "A".into(), vec![])?;
    let pane = files.pane_mut();
    pane.begin_read();
    let read = pane.pending.take().unwrap();
    assert!(pane.commit(read, Move::Refresh, "A".into(), Listing::default()));
    files.tabs.push(Tab::new(files.pane().duplicate()));
    files.show_tab(&win);
    Ok((win, files))
}

fn pending(files: &mut Files, index: usize) -> (Token, Offer, io::PipeReader) {
    let token = Token::default();
    files.handoff = Some(Pending {
        index,
        token: token.clone(),
        deadline: Instant::now() + TIMEOUT,
        awaiting: None,
    });
    let (reader, commit) = io::pipe().unwrap();
    let snapshot = files.tabs[index].snapshot();
    (
        token,
        Offer {
            snapshot,
            commit: Commit::Child(commit),
        },
        reader,
    )
}

#[test]
fn expired_cancelled_and_broken_offers_cannot_consume_a_tab() -> Result<()> {
    let (win, mut files) = setup()?;
    let (old, offer, mut peer) = pending(&mut files, 0);
    assert!(files.key(&win, VK_ESCAPE, LIST));
    assert!(cancelled(&old));
    let (new, accepted, mut receiver) = pending(&mut files, 0);
    files.prepared(&win, old, Ok(offer));
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    assert!(files.handoff.is_some());
    assert_eq!(files.tabs.len(), 2);
    files.handoff_timer(&win);
    assert!(files.handoff.is_some());
    files.handoff.as_mut().unwrap().deadline = Instant::now();
    files.handoff_timer(&win);
    assert!(files.handoff.is_none());
    files.prepared(&win, new, Ok(accepted));
    assert_eq!(receiver.read(&mut [0]).unwrap(), 0);
    assert_eq!(files.tabs.len(), 2);
    let (token, offer, peer) = pending(&mut files, 0);
    drop(peer);
    files.prepared(&win, token, Ok(offer));
    assert_eq!(files.tabs.len(), 2);
    assert_eq!(files.active, 0);
    assert!(win.value(STATUS).contains("Could not move"));
    let (token, _, _) = pending(&mut files, 0);
    files.prepared(&win, token, Err(io::ErrorKind::InvalidData.into()));
    assert_eq!(files.tabs.len(), 2);
    Ok(())
}

#[test]
fn later_edits_cancel_the_move_and_a_successful_retry_preserves_the_neighbour() -> Result<()> {
    let (win, mut files) = setup()?;
    let (token, offer, mut peer) = pending(&mut files, 0);
    win.text(ADDRESS, "unfinished");
    files.event(&win, Event::Change(ADDRESS))?;
    files.prepared(&win, token, Ok(offer));
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    assert_eq!(files.tabs.len(), 2);
    assert_eq!(files.pane().address(), "unfinished");
    let (token, offer, peer) = pending(&mut files, 0);
    let other = files.tabs[1].pane_mut().begin_read();
    assert!(!files.can_detach(1) && files.can_detach(0));
    files.prepared(&win, token, Ok(offer));
    expect(peer, SHOW).unwrap();
    assert_eq!(files.tabs.len(), 1);
    assert_eq!(files.active, 0);
    assert!(files.pane().pending.as_ref().unwrap().matches(&other));
    assert!(!cancelled(&other));
    Ok(())
}

#[test]
fn background_move_keeps_the_current_native_edit_and_pending_reply() -> Result<()> {
    let (win, mut files) = setup()?;
    files.active = 1;
    files.show_tab(&win);
    let read = files.pane_mut().begin_read();
    win.text(ADDRESS, "draft");
    files.event(&win, Event::Change(ADDRESS))?;
    let (token, offer, peer) = pending(&mut files, 0);
    files.prepared(&win, token, Ok(offer));
    expect(peer, SHOW).unwrap();
    assert_eq!((files.active, files.tabs.len()), (0, 1));
    assert_eq!(win.value(ADDRESS), "draft");
    assert_eq!(files.pane().address(), "draft");
    assert!(!cancelled(&read));
    Ok(())
}

#[test]
fn restored_grid_follows_names_and_never_selects_the_replacement_row() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("new_win-grid-{}", std::process::id()));
    fs::create_dir(&path)?;
    for name in ["aa", "bb", "cc"] {
        fs::write(path.join(name), "x")?;
    }
    let mut pane = Pane::new(path.clone(), "Folder");
    pane.begin_read();
    let read = pane.pending.take().unwrap();
    assert!(pane.commit(
        read,
        Move::Refresh,
        path.clone(),
        Listing::read(&path, || false)?
    ));
    pane.top = 1;
    pane.select_one(Some(2));
    let mut tab = Tab::new(pane);
    tab.split();
    tab.split();
    tab.active = 2;
    tab.split();
    tab.active = 3;
    tab.zoomed = true;
    let equal = tab.snapshot();
    tab.splits
        .resize(new_win::files::split::Divider::Columns, 1010, 428);
    assert!(!tab.unchanged(&equal));
    tab.panes[1].draft = Some("зміна".into());
    tab.panes[2].filter = "bb".into();
    tab.panes[2].searching = true;
    tab.panes[2].rebuild();
    tab.panes[2].select_one(Some(0));
    let state = tab.snapshot();
    assert!(tab.unchanged(&state));
    let bytes = state.pack()?;
    fs::remove_file(path.join("aa"))?;
    fs::rename(path.join("cc"), path.join("zz"))?;
    let restored = Tab::restore(State::unpack(&bytes, || false)?, "Папка");
    assert_eq!(restored.active, 3);
    assert!(restored.zoomed);
    assert_eq!(restored.splits, tab.splits);
    assert_eq!(restored.visual_order(), [0, 2, 1, 3]);
    assert!(restored.panes.iter().all(|pane| pane.loaded));
    assert_eq!(restored.pane().top, 0);
    assert!(restored.pane().selected().is_none());
    assert_eq!(restored.panes[1].address(), "зміна");
    assert!(restored.panes[2].searching);
    assert_eq!(restored.panes[2].entry().unwrap().name, "bb");
    for name in ["bb", "zz"] {
        fs::remove_file(path.join(name))?;
    }
    fs::remove_dir(path)
}

#[test]
fn malformed_frames_and_unexpected_decisions_do_not_count_as_acceptance() {
    assert!(read_frame(&[0; 4][..]).is_err());
    assert!(read_frame(&u32::MAX.to_le_bytes()[..]).is_err());
    assert!(read_frame(&[2, 0, 0, 0, 1][..]).is_err());
    assert!(expect(&b"Y"[..], READY).is_err());
    assert!(expect(&b"R"[..], SHOW).is_err());
    assert!(expect(io::empty(), SHOW).is_err());
}
