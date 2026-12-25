//! Exercise the GUI binary's real redirected handles without showing a window.
#![cfg(windows)]

use new_win::files::{
    FolderPosition, Location, Sort,
    transfer::{Panel, State},
};
use std::{
    fs,
    io::{self, Read, Write},
    process::{Command, Stdio},
};

#[test]
#[ignore = "starts a hidden native Files process"]
fn dropping_the_commit_pipe_retires_the_prepared_window() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("new_win-receiver-{}", std::process::id()));
    fs::create_dir(&root)?;
    let state = State {
        panes: vec![Panel {
            location: Location::new(root.clone()),
            position: FolderPosition::default(),
            draft: Some("Київ".repeat(5000)),
            searching: false,
            hidden: false,
            system: false,
            gallery: true,
            sort: Sort::default(),
        }],
        left: 1,
        active: 0,
        zoomed: false,
        splits: Default::default(),
    };
    let frame = state.pack()?;
    let (input, mut output) = io::pipe()?;
    let mut receiver = Command::new(env!("CARGO_BIN_EXE_new_win"))
        .arg("--receive-tab")
        .stdin(input)
        .stdout(Stdio::piped())
        .spawn()?;
    output.write_all(&(frame.len() as u32).to_le_bytes())?;
    output.write_all(&frame)?;
    let mut ready = [0];
    receiver.stdout.take().unwrap().read_exact(&mut ready)?;
    assert_eq!(&ready, b"R");
    assert!(receiver.try_wait()?.is_none());
    drop(output);
    assert!(receiver.wait()?.success());
    fs::remove_dir(root)
}
