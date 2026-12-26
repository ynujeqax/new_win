//! Current connections and the processes that own them. Addresses are shown,
//! never looked up on the network and never stored.
use std::{
    collections::HashMap,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
};
use windows::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR},
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET, AF_INET6},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Listening,
    Connecting,
    Established,
    Closing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Connection {
    pub pid: u32,
    pub local: SocketAddr,
    /// None for UDP and for a listening port.
    pub remote: Option<SocketAddr>,
    /// None for UDP, which has no connections.
    pub state: Option<State>,
}

fn state(raw: u32) -> State {
    match MIB_TCP_STATE(raw as i32) {
        MIB_TCP_STATE_LISTEN => State::Listening,
        MIB_TCP_STATE_ESTAB => State::Established,
        MIB_TCP_STATE_SYN_SENT | MIB_TCP_STATE_SYN_RCVD => State::Connecting,
        _ => State::Closing,
    }
}

/// Ports arrive in network order in the low half.
fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

fn v4(address: u32, raw_port: u32) -> SocketAddr {
    let address = Ipv4Addr::from(address.to_ne_bytes());
    SocketAddr::new(IpAddr::V4(address), port(raw_port))
}

fn v6(address: [u8; 16], raw_port: u32) -> SocketAddr {
    SocketAddr::new(IpAddr::V6(Ipv6Addr::from(address)), port(raw_port))
}

fn table(read: impl Fn(Option<*mut core::ffi::c_void>, &mut u32) -> u32) -> io::Result<Vec<u64>> {
    let mut size = 0;
    let mut buffer: Vec<u64> = Vec::new();
    // The table can grow between the calls.
    for _ in 0..8 {
        let target = (!buffer.is_empty()).then(|| buffer.as_mut_ptr().cast());
        let code = read(target, &mut size);
        if code == NO_ERROR.0 && !buffer.is_empty() {
            return Ok(buffer);
        }
        if code != NO_ERROR.0 && code != ERROR_INSUFFICIENT_BUFFER.0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        buffer = vec![0; (size as usize + 1024).div_ceil(8)];
        size = (buffer.len() * 8) as u32;
    }
    Err(io::ErrorKind::WouldBlock.into())
}

/// A table is a count followed by rows with four-byte alignment.
fn rows<T: Copy>(buffer: &[u64]) -> Vec<T> {
    const { assert!(align_of::<T>() == 4) };
    let first = buffer.as_ptr().cast::<u32>();
    let count = unsafe { *first } as usize;
    let room = (size_of_val(buffer) - 4) / size_of::<T>();
    unsafe { std::slice::from_raw_parts(first.add(1).cast::<T>(), count.min(room)) }.to_vec()
}

pub fn list() -> io::Result<Vec<Connection>> {
    let tcp = |family: u16| {
        table(|out, size| unsafe {
            GetExtendedTcpTable(out, size, false, family.into(), TCP_TABLE_OWNER_PID_ALL, 0)
        })
    };
    let udp = |family: u16| {
        table(|out, size| unsafe {
            GetExtendedUdpTable(out, size, false, family.into(), UDP_TABLE_OWNER_PID, 0)
        })
    };
    let mut all = Vec::new();
    let mut add_tcp = |pid, local, remote, raw| {
        let state = state(raw);
        all.push(Connection {
            pid,
            local,
            remote: (state != State::Listening).then_some(remote),
            state: Some(state),
        });
    };
    for r in rows::<MIB_TCPROW_OWNER_PID>(&tcp(AF_INET.0)?) {
        add_tcp(
            r.dwOwningPid,
            v4(r.dwLocalAddr, r.dwLocalPort),
            v4(r.dwRemoteAddr, r.dwRemotePort),
            r.dwState,
        );
    }
    for r in rows::<MIB_TCP6ROW_OWNER_PID>(&tcp(AF_INET6.0)?) {
        add_tcp(
            r.dwOwningPid,
            v6(r.ucLocalAddr, r.dwLocalPort),
            v6(r.ucRemoteAddr, r.dwRemotePort),
            r.dwState,
        );
    }
    let open = |pid, local| Connection {
        pid,
        local,
        remote: None,
        state: None,
    };
    for r in rows::<MIB_UDPROW_OWNER_PID>(&udp(AF_INET.0)?) {
        all.push(open(r.dwOwningPid, v4(r.dwLocalAddr, r.dwLocalPort)));
    }
    for r in rows::<MIB_UDP6ROW_OWNER_PID>(&udp(AF_INET6.0)?) {
        all.push(open(r.dwOwningPid, v6(r.ucLocalAddr, r.dwLocalPort)));
    }
    Ok(all)
}

/// The ports of every process: its own, and the one that it talks to.
pub type Ports = HashMap<u32, Vec<(u16, Option<u16>)>>;

pub fn ports() -> io::Result<Ports> {
    let mut ports = Ports::new();
    for c in list()? {
        let pair = (c.local.port(), c.remote.map(|to| to.port()));
        ports.entry(c.pid).or_default().push(pair);
    }
    Ok(ports)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream, UdpSocket};

    #[test]
    fn own_loopback_sockets_appear_with_their_ports() -> io::Result<()> {
        let pid = std::process::id();
        for host in ["127.0.0.1:0", "[::1]:0"] {
            // A computer can have IPv6 switched off.
            let Ok(listener) = TcpListener::bind(host) else {
                continue;
            };
            let server = listener.local_addr()?;
            let client = TcpStream::connect(server)?;
            let udp = UdpSocket::bind(host)?;
            let own: Vec<_> = list()?.into_iter().filter(|c| c.pid == pid).collect();
            assert!(
                own.iter()
                    .any(|c| c.local == server && c.state == Some(State::Listening))
            );
            assert!(own.iter().any(|c| {
                c.local == client.local_addr().unwrap()
                    && c.remote == Some(server)
                    && c.state == Some(State::Established)
            }));
            assert!(
                own.iter()
                    .any(|c| c.local == udp.local_addr().unwrap() && c.state.is_none())
            );
        }
        Ok(())
    }
}
