use super::*;

fn wait() -> Wait<impl Fn() -> bool> {
    Wait {
        until: Instant::now() + Duration::from_secs(5),
        cancelled: || false,
    }
}

fn listener() -> io::Result<(File, String)> {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    Ok((listen(serial)?, name(std::process::id(), serial)))
}

#[test]
fn neither_endpoint_will_trust_a_mismatched_process() -> io::Result<()> {
    let (_server, path) = listener()?;
    assert_eq!(
        connect(&path, 0).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    let (server, path) = listener()?;
    let _client = connect(&path, std::process::id())?;
    assert_eq!(
        wait().accept(&server, 0).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    Ok(())
}

#[test]
fn single_instance_timeouts_and_cancellation_are_fail_closed() -> io::Result<()> {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let server = listen(serial)?;
    assert!(listen(serial).is_err());
    let short = Wait {
        until: Instant::now() + Duration::from_millis(35),
        cancelled: || false,
    };
    let me = std::process::id();
    assert_eq!(
        short.accept(&server, me).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    let stop = Wait {
        until: Instant::now() + Duration::from_secs(1),
        cancelled: || true,
    };
    assert_eq!(
        stop.accept(&server, me).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    let client = connect(&name(me, serial), me)?;
    wait().accept(&server, me)?;
    assert_eq!(
        stop.write(&server, b"x").unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert!(try_read(&client, &mut [0])?.is_none());
    assert!(try_read(&server, &mut [0])?.is_none());
    drop(client);
    assert!(try_read(&server, &mut [0]).is_err());
    Ok(())
}

#[test]
fn large_frames_cross_a_small_buffer_and_the_last_reply_survives_close() -> io::Result<()> {
    let me = std::process::id();
    let (server, path) = listener()?;
    let worker = std::thread::spawn(move || -> io::Result<()> {
        let file = connect(&path, me)?;
        let mut bytes = vec![0; MAX_BYTES];
        wait().read(&file, &mut bytes)?;
        assert!(bytes.iter().enumerate().all(|(i, &b)| b == (i % 203) as u8));
        wait().write(&file, b"R")?;
        wait().read(&file, &mut bytes[..1])?;
        assert_eq!(bytes[0], b'Y');
        wait().write(&file, b"A")
    });
    wait().accept(&server, me)?;
    let bytes: Vec<u8> = (0..MAX_BYTES).map(|i| (i % 203) as u8).collect();
    wait().write(&server, &bytes)?;
    let mut response = [0];
    wait().read(&server, &mut response)?;
    assert_eq!(&response, b"R");
    wait().write(&server, b"Y")?;
    worker.join().unwrap()?;
    wait().read(&server, &mut response)?;
    assert_eq!(&response, b"A");
    assert!(try_read(&server, &mut response).is_err());
    Ok(())
}
