use super::{AiRoomError, Result, SerialPort, SerialStream, Session};
use inotify::{EventMask, Inotify, WatchMask};
use std::fmt::Write;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use tokio::io::unix::AsyncFd;
use tokio::io::{split, AsyncReadExt, AsyncWriteExt};
use tokio::time::{timeout, Duration};

pub(super) struct VirtualPort {
    master: SerialStream,
    slave: SerialStream,
    watch: AsyncFd<Inotify>,
}

pub(super) fn create() -> Result<(String, VirtualPort)> {
    let (master, slave) = SerialStream::pair()
        .map_err(|e| AiRoomError::Serial(format!("Cannot create virtual serial port: {e}")))?;
    let name = slave
        .name()
        .ok_or_else(|| AiRoomError::Serial("Missing PTY name".into()))?;
    for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
            return Err(io::Error::last_os_error().into());
        }
    }
    // POLLHUP misses close/reopen pairs between polls. Watch the external client only.
    let watch = Inotify::init()?;
    watch
        .watches()
        .add(&name, WatchMask::OPEN | WatchMask::CLOSE)?;
    // The watch owns the same nonblocking descriptor until deregistration.
    let watch = unsafe { AsyncFd::register(watch) }.map_err(io::Error::from)?;
    Ok((
        name,
        VirtualPort {
            master,
            slave,
            watch,
        },
    ))
}

async fn client_changed(
    master: RawFd,
    watch: &mut AsyncFd<Inotify>,
    slave: &SerialStream,
) -> io::Result<bool> {
    let mut buf = [0; 512];
    loop {
        // Check queued events even when serial I/O is ready before the reactor wakes up.
        match watch.get_mut().read_events(&mut buf) {
            Ok(events) => {
                let mut attached = false;
                for event in events {
                    if event
                        .mask
                        .intersects(EventMask::IGNORED | EventMask::Q_OVERFLOW)
                    {
                        return Err(io::Error::other("Lost virtual port client events"));
                    }
                    attached = event.mask.contains(EventMask::OPEN);
                    if !attached {
                        // Only the slave can discard unread RX without losing outgoing TX.
                        slave.clear(tokio_serial::ClearBuffer::Input)?;
                    }
                    // A new opener must not read the old queue before we process CLOSE.
                    let lock = libc::c_int::from(attached);
                    if unsafe { libc::ioctl(master, libc::TIOCSPTLCK, &lock) } == -1 {
                        return Err(io::Error::last_os_error());
                    }
                }
                return Ok(attached);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                watch.readable_mut().await?.clear_ready();
            }
            Err(e) => return Err(e),
        }
    }
}

fn record(session: &Session, direction: &str, bytes: &[u8]) {
    let mut hex = String::with_capacity(bytes.len() * 3);
    for b in bytes {
        if !hex.is_empty() {
            hex.push(' ');
        }
        write!(hex, "{b:02X}").unwrap();
    }
    let text = std::str::from_utf8(bytes).ok().filter(|s| {
        s.chars()
            .all(|c| !c.is_control() || matches!(c, '\r' | '\n' | '\t'))
            && !s.trim().is_empty()
    });
    match text {
        Some(text) => session.log(direction, text.into(), Some(hex)),
        None => session.log(direction, format!("[HEX] {hex}"), None),
    }
}

pub(super) async fn forward(
    device: SerialStream,
    port: VirtualPort,
    session: &Session,
) -> io::Result<()> {
    let VirtualPort {
        master,
        slave,
        mut watch,
    } = port;
    let master_fd = master.as_raw_fd();
    let (mut from_client, mut to_client) = split(master);
    let (mut from_device, mut to_device) = split(device);
    let tx = async {
        let mut buf = [0; 4096];
        loop {
            let n = from_client.read(&mut buf).await?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            // Keep successful partial writes visible even if the next write stalls.
            let mut pending = &buf[..n];
            while !pending.is_empty() {
                let written = timeout(Duration::from_secs(10), to_device.write(pending)).await??;
                if written == 0 {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                record(session, "tx", &pending[..written]);
                pending = &pending[written..];
            }
        }
    };
    let rx = async {
        let mut buf = [0; 4096];
        let mut attached = false;
        loop {
            let n = tokio::select! {
                biased;
                state = client_changed(master_fd, &mut watch, &slave) => {
                    attached = state?;
                    continue;
                }
                result = from_device.read(&mut buf) => result?,
            };
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            record(session, "rx", &buf[..n]);
            if attached {
                // Cancel even a partially blocked write when its recipient closes.
                tokio::select! {
                    biased;
                    state = client_changed(master_fd, &mut watch, &slave) => attached = state?,
                    result = timeout(Duration::from_secs(10), to_client.write_all(&buf[..n])) => result??,
                }
            }
        }
    };
    tokio::select! { result = tx => result, result = rx => result }
}
