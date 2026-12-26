//! People signed in to this computer.
use super::events;
use std::{
    io,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::FILETIME, NetworkManagement::NetManagement::*, System::RemoteDesktop::*},
    core::{HSTRING, PWSTR},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: u32,
    pub user: String,
    /// On this screen or over a remote connection right now.
    pub active: bool,
    /// Whether its screen is on another computer, if it has one.
    pub remote: Option<bool>,
    /// Tells this session from a later one with the same number.
    since: Option<i64>,
}

impl Session {
    /// Without the time of its sign-in no later check can recognise it.
    pub fn known(&self) -> bool {
        self.since.is_some()
    }

    /// The moment of its sign-in in seconds since 1970.
    pub fn signed_in(&self) -> Option<f64> {
        let ticks = self.since?;
        Some(events::seconds(FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        }))
    }

    /// The same one, whatever its state is now.
    pub fn is(&self, other: &Self) -> bool {
        (self.id, &self.user, self.since) == (other.id, &other.user, other.since)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Programs go on without a screen.
    Disconnect,
    /// Closes every program of the session.
    SignOut,
}

fn since(id: u32) -> Option<i64> {
    let mut raw = PWSTR::null();
    let mut bytes = 0;
    unsafe {
        WTSQuerySessionInformationW(None, id, WTSSessionInfo, &mut raw, &mut bytes).ok()?;
        let whole = bytes as usize >= size_of::<WTSINFOW>();
        let time = whole.then(|| raw.0.cast::<WTSINFOW>().read_unaligned().LogonTime);
        WTSFreeMemory(raw.0.cast());
        time.filter(|&time| time != 0)
    }
}

fn user(id: u32) -> Option<String> {
    let mut raw = PWSTR::null();
    let mut bytes = 0;
    unsafe {
        WTSQuerySessionInformationW(None, id, WTSUserName, &mut raw, &mut bytes).ok()?;
        let name = raw.to_string().ok();
        WTSFreeMemory(raw.0.cast());
        name.filter(|n| !n.is_empty())
    }
}

/// Whether this user of the computer may change it. None for users that only
/// another computer knows.
pub fn administrator(user: &str) -> Option<bool> {
    // The page of the users asks every second, and hardly anybody gets or loses
    // the rights.
    static KNOWN: Mutex<Vec<(String, Instant, Option<bool>)>> = Mutex::new(Vec::new());
    const AGAIN: Duration = Duration::from_secs(20);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|(_, at, _)| at.elapsed() < AGAIN);
    if let Some((_, _, rights)) = known.iter().find(|k| k.0 == user) {
        return *rights;
    }
    let rights = rights(user);
    known.push((user.into(), Instant::now(), rights));
    rights
}

fn rights(user: &str) -> Option<bool> {
    let mut found = std::ptr::null_mut();
    let name = HSTRING::from(user);
    unsafe {
        if NetUserGetInfo(None, &name, 1, &mut found) != 0 || found.is_null() {
            return None;
        }
        let rights = found.cast::<USER_INFO_1>().read_unaligned().usri1_priv;
        NetApiBufferFree(Some(found.cast_const().cast()));
        Some(rights == USER_PRIV_ADMIN)
    }
}

/// A session without a screen has a station without a name.
unsafe fn screen(station: PWSTR) -> Option<bool> {
    let name = unsafe { station.to_string() }.ok()?;
    (!name.is_empty()).then(|| !name.eq_ignore_ascii_case("console"))
}

/// Sessions of Windows itself have no user and are left out.
pub fn list() -> io::Result<Vec<Session>> {
    let mut first = std::ptr::null_mut();
    let mut count = 0;
    unsafe {
        WTSEnumerateSessionsW(None, 0, 1, &mut first, &mut count)?;
        let sessions = std::slice::from_raw_parts(first, count as usize)
            .iter()
            .filter_map(|s| {
                Some(Session {
                    id: s.SessionId,
                    user: user(s.SessionId)?,
                    active: s.State == WTSActive,
                    remote: screen(s.pWinStationName),
                    since: since(s.SessionId),
                })
            })
            .collect();
        WTSFreeMemory(first.cast());
        Ok(sessions)
    }
}

fn still_there(session: &Session, now: &[Session]) -> bool {
    session.known() && now.iter().any(|s| s.is(session))
}

/// Asks Windows to end the session and does not wait for its programs. A session
/// that is not surely the same one is not found. One that has already ended is
/// what the user wanted.
pub fn end(session: &Session, how: End) -> io::Result<()> {
    let now = list()?;
    if session.known() && now.iter().all(|s| s.id != session.id) {
        return Ok(());
    }
    if !still_there(session, &now) {
        return Err(io::ErrorKind::NotFound.into());
    }
    if cfg!(any(test, feature = "test-profile")) {
        return Ok(());
    }
    unsafe {
        match how {
            End::Disconnect => WTSDisconnectSession(None, session.id, false)?,
            End::SignOut => WTSLogoffSession(None, session.id, false)?,
        }
    }
    Ok(())
}

/// The session that owns a process.
pub fn of_process(pid: u32) -> Option<u32> {
    let mut id = 0;
    unsafe { ProcessIdToSessionId(pid, &mut id) }.ok()?;
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_of_this_test_has_a_user() {
        let own = of_process(std::process::id()).unwrap();
        let sessions = list().unwrap();
        // A build service runs in a session without a user.
        if own != 0 {
            let session = sessions.iter().find(|s| s.id == own).unwrap();
            assert!(
                session
                    .user
                    .eq_ignore_ascii_case(&std::env::var("USERNAME").unwrap())
            );
            let started = session.signed_in().unwrap();
            let now = std::time::SystemTime::now();
            let now = now.duration_since(std::time::UNIX_EPOCH).unwrap();
            assert!((1.7e9..now.as_secs_f64()).contains(&started), "{started}");
        }
        assert_eq!(administrator("no such user \u{1}"), None);
        for session in &sessions {
            let known = [(); 2].map(|()| administrator(&session.user));
            assert_eq!(known, [rights(&session.user); 2]);
        }
        assert!(of_process(u32::MAX).is_none());
    }

    #[test]
    fn a_later_session_with_the_same_number_is_another_one() {
        let first = Session {
            id: 2,
            user: "a".into(),
            active: true,
            remote: Some(false),
            since: Some(10),
        };
        let with = |change: fn(&mut Session)| {
            let mut other = first.clone();
            change(&mut other);
            still_there(&first, &[other])
        };
        assert!(with(|s| s.active = false));
        assert!(!with(|s| s.since = Some(11)));
        assert!(!with(|s| s.user = "b".into()));
        assert!(!still_there(&first, &[]));
        // Two missing times are not a match.
        let unknown = Session {
            since: None,
            ..first.clone()
        };
        assert!(!still_there(&unknown, std::slice::from_ref(&unknown)));
        for mut session in list().unwrap() {
            session.since = None;
            let refused = end(&session, End::Disconnect).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::NotFound);
        }
        let gone = Session {
            id: u32::MAX,
            ..first
        };
        assert!(end(&gone, End::SignOut).is_ok());
        let unsure = Session {
            since: None,
            ..gone
        };
        assert!(end(&unsure, End::SignOut).is_err());
    }
}
