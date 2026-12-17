//! Bluetooth の送受信: ペア済みのプリンタを BlueZ から探し、RFCOMM で繋ぐ。
//!
//! PT-P710BT は SDP で Serial Port(SPP)をチャネル 2 に出している(2026-12-17 に `sdptool browse` で確認)。
//! チャネル 1 は Apple のアクセサリ用(iAP)で、Brother のコマンドには答えない。

use std::io::{Read, Write};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::protocol::Status;

/// 既定の RFCOMM チャネル(PT-P710BT の SPP)。
pub const DEFAULT_CHANNEL: u8 = 2;
/// 名前がこれで始まるペア済み機器を、プリンタとして選ぶ。
pub const NAME_PREFIX: &str = "PT-P710BT";

/// `bluetoothctl devices Paired` の出力から、プリンタのアドレスと名前を拾う。
pub fn parse_paired(output: &str) -> Vec<(String, String)> {
    output
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("Device ")?;
            let (addr, name) = rest.split_once(' ')?;
            name.starts_with(NAME_PREFIX)
                .then(|| (addr.to_string(), name.to_string()))
        })
        .collect()
}

/// ペア済みのプリンタを 1 台に決める。
pub fn find_printer() -> Result<(String, String)> {
    let out = Command::new("bluetoothctl")
        .args(["devices", "Paired"])
        .output()
        .context("cannot run bluetoothctl (is BlueZ installed?)")?;
    let found = parse_paired(&String::from_utf8_lossy(&out.stdout));
    match found.as_slice() {
        [] => bail!(
            "no paired {NAME_PREFIX} found; pair it once with bluetoothctl first (see docs/label-printer.md)"
        ),
        [one] => Ok(one.clone()),
        many => bail!(
            "{} paired {NAME_PREFIX} printers found; pick one with --address: {}",
            many.len(),
            many.iter().map(|(a, n)| format!("{n} ({a})")).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// `AA:BB:CC:DD:EE:FF` を、カーネルの `bdaddr_t` の並び(逆順)にする。
pub fn parse_bdaddr(addr: &str) -> Result<[u8; 6]> {
    let parts: Vec<&str> = addr.split(':').collect();
    if parts.len() != 6 {
        bail!("not a Bluetooth address: {addr}");
    }
    let mut out = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        out[5 - i] = u8::from_str_radix(p, 16)
            .with_context(|| format!("not a Bluetooth address: {addr}"))?;
    }
    Ok(out)
}

/// 繋がった RFCOMM の通信路。
pub struct Link {
    stream: std::fs::File,
}

impl Link {
    #[cfg(target_os = "linux")]
    pub fn connect(addr: &str, channel: u8, timeout: Duration) -> Result<Self> {
        use std::os::fd::{FromRawFd, OwnedFd};

        const BTPROTO_RFCOMM: libc::c_int = 3;

        // <bluetooth/rfcomm.h> の struct sockaddr_rc。
        #[repr(C)]
        struct SockaddrRc {
            family: libc::sa_family_t,
            bdaddr: [u8; 6],
            channel: u8,
        }

        let bdaddr = parse_bdaddr(addr)?;
        // SAFETY: 引数はすべて定数で、戻り値を検査してから所有権を OwnedFd に渡す。
        let fd = unsafe {
            libc::socket(
                libc::AF_BLUETOOTH,
                libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
                BTPROTO_RFCOMM,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error())
                .context("cannot create a Bluetooth socket");
        }
        // SAFETY: fd は直前に作った、ほかに持ち主のない記述子。
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        let tv = libc::timeval {
            tv_sec: timeout.as_secs() as libc::time_t,
            tv_usec: timeout.subsec_micros() as libc::suseconds_t,
        };
        for opt in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
            // SAFETY: tv は生きている timeval で、長さはその大きさ。
            let rc = unsafe {
                libc::setsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    opt,
                    (&tv as *const libc::timeval).cast(),
                    std::mem::size_of::<libc::timeval>() as libc::socklen_t,
                )
            };
            if rc != 0 {
                return Err(std::io::Error::last_os_error())
                    .context("cannot set the socket timeout");
            }
        }
        let sa = SockaddrRc {
            family: libc::AF_BLUETOOTH as libc::sa_family_t,
            bdaddr,
            channel,
        };
        // SAFETY: sa は生きている sockaddr_rc で、長さはその大きさ。
        let rc = unsafe {
            libc::connect(
                fd,
                (&sa as *const SockaddrRc).cast(),
                std::mem::size_of::<SockaddrRc>() as libc::socklen_t,
            )
        };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            return Err(err).with_context(|| {
                format!(
                    "cannot connect to {addr} channel {channel}. Is the printer on (it powers off when idle) and not connected to a phone?"
                )
            });
        }
        Ok(Self {
            stream: std::fs::File::from(owned),
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn connect(_addr: &str, _channel: u8, _timeout: Duration) -> Result<Self> {
        bail!("printing over Bluetooth is supported on Linux only (--dry-run still works)")
    }

    pub fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.stream
            .write_all(bytes)
            .context("failed to send to the printer")?;
        self.stream.flush().context("failed to send to the printer")
    }

    /// 32 バイトの状態を 1 つ読む。
    /// 32 バイトの状態を 1 つ読む。待ち時間(接続時の timeout)のうちに 1 バイトも来なければ `None`。
    pub fn poll_status(&mut self) -> Result<Option<Status>> {
        let mut buf = [0u8; 32];
        let mut got = 0;
        while got < buf.len() {
            match self.stream.read(&mut buf[got..]) {
                Ok(0) => bail!("printer closed the connection after {got} bytes"),
                Ok(n) => got += n,
                Err(e)
                    if got == 0
                        && matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                {
                    return Ok(None)
                }
                Err(e) => return Err(e).context("failed to read from the printer"),
            }
        }
        Status::parse(&buf).map(Some)
    }

    pub fn read_status(&mut self) -> Result<Status> {
        let mut buf = [0u8; 32];
        let mut got = 0;
        while got < buf.len() {
            let n = self
                .stream
                .read(&mut buf[got..])
                .context("timed out waiting for the printer")?;
            if n == 0 {
                bail!("printer closed the connection after {got} bytes");
            }
            got += n;
        }
        Status::parse(&buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_paired_picks_only_the_printer() {
        let out =
            "Device 74:68:59:27:B4:46 Beosound Explore\nDevice 00:11:22:33:44:55 PT-P710BT1234\n";
        assert_eq!(
            parse_paired(out),
            vec![("00:11:22:33:44:55".to_string(), "PT-P710BT1234".to_string())]
        );
    }

    #[test]
    fn parse_bdaddr_reverses_bytes() {
        assert_eq!(
            parse_bdaddr("00:11:22:33:44:55").unwrap(),
            [0x55, 0x44, 0x33, 0x22, 0x11, 0x00]
        );
        assert!(parse_bdaddr("00:11:22").is_err());
        assert!(parse_bdaddr("zz:11:22:33:44:55").is_err());
    }
}
