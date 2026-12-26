// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Who is at the other end of a connection on this computer.
//!
//! usbip-win2 connects from the kernel, so its end belongs to the System
//! process. No program can have a socket there. That keeps programs from
//! asking for the device themselves and hearing the microphone without
//! Windows' permission.
//!
//! After airhand-dock (`usbip_win2/owner.rs`, MIT License, Copyright (c) 2026
//! sqlpxc).

use super::sys::Handle;
use std::net::{SocketAddr, SocketAddrV4, TcpStream};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, NO_ERROR, WAIT_OBJECT_0,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCP_STATE_ESTAB, TCP_TABLE_OWNER_PID_CONNECTIONS,
};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

/// The System process.
const KERNEL: u32 = 4;

/// How many numbers a row of Windows' table has.
const ROW: usize = size_of::<MIB_TCPROW_OWNER_PID>() / 4;

pub fn is_kernel(stream: &TcpStream) -> bool {
    let (Ok(SocketAddr::V4(theirs)), Ok(SocketAddr::V4(ours))) =
        (stream.peer_addr(), stream.local_addr())
    else {
        return false;
    };
    owner(theirs, ours) == Some(KERNEL)
}

/// The process at the end `near` of the connection to `far`.
fn owner(near: SocketAddrV4, far: SocketAddrV4) -> Option<u32> {
    // Connections come and go while the table is read, so a miss is looked
    // up again.
    (0..3).find_map(|_| {
        let mine = |c: &&Connection| c.near == near && c.far == far;
        connections().iter().find(mine).map(|c| c.pid)
    })
}

/// A program of this computer serves a connection at this port. Windows
/// lists the connection of one that was killed for up to 30 ms more.
pub fn is_served(port: u16) -> bool {
    let all = connections();
    all.iter().any(|c| c.near.port() == port && runs(c.pid))
}

fn runs(pid: u32) -> bool {
    // SAFETY: only a number; the handle belongs to the value.
    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.map(Handle) {
        // SAFETY: an open handle.
        Ok(process) => unsafe { WaitForSingleObject(process.0, 0) != WAIT_OBJECT_0 },
        // There is no such process. Any other error may be one that runs, as
        // another user's does.
        Err(e) => e.code() != ERROR_INVALID_PARAMETER.to_hresult(),
    }
}

struct Connection {
    near: SocketAddrV4,
    far: SocketAddrV4,
    pid: u32,
}

/// The established IPv4 connections. Empty when Windows does not say.
fn connections() -> Vec<Connection> {
    let mut size = 0;
    let mut table: Vec<u32> = Vec::new();
    for _ in 0..8 {
        // SAFETY: the buffer holds `size` bytes (none at first), and the
        // call writes no more than that.
        let r = unsafe {
            GetExtendedTcpTable(
                (size > 0).then_some(table.as_mut_ptr().cast()),
                &mut size,
                false,
                u32::from(AF_INET.0),
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if r == NO_ERROR.0 {
            break;
        }
        if r != ERROR_INSUFFICIENT_BUFFER.0 {
            return Vec::new();
        }
        // With room for what is added until the next call.
        size += 64 * ROW as u32 * 4;
        table = vec![0; size as usize / 4 + 1];
    }
    // How many, then the rows: state, address and port here, address and
    // port there, process. Addresses and ports in the network's order.
    let count = table.first().copied().unwrap_or(0) as usize;
    let (rows, _) = table.get(1..).unwrap_or_default().as_chunks::<ROW>();
    let end = |a: u32, p: u32| SocketAddrV4::new(a.to_ne_bytes().into(), u16::from_be(p as u16));
    rows.iter()
        .take(count)
        .filter(|r| r[0] == MIB_TCP_STATE_ESTAB.0 as u32)
        .map(|r| Connection {
            near: end(r[1], r[2]),
            far: end(r[3], r[4]),
            pid: r[5],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_program_is_not_the_kernel() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (served, _) = listener.accept().unwrap();
        let (SocketAddr::V4(near), SocketAddr::V4(far)) =
            (client.local_addr().unwrap(), client.peer_addr().unwrap())
        else {
            panic!("IPv4");
        };
        assert_eq!(owner(near, far), Some(std::process::id()));
        assert!(!is_kernel(&served));
        assert!(is_served(far.port()));
        drop((client, served));
        assert_eq!(owner(far, near), None);
    }

    #[test]
    fn a_program_that_ended_does_not_run() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        let mut other = Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap();
        other.wait().unwrap();
        assert!(!runs(other.id()));
        assert!(runs(std::process::id()));
        assert!(runs(KERNEL));
        assert!(!runs(0));
    }
}
