//! The network adapters of virtual machines on this computer (VirtualBox, Hyper-V, VMware,
//! Parallels) that lead nowhere else. ICE gathers a candidate on each of them like on any
//! other adapter, and every candidate goes to the other side as one more command through the
//! TeamSpeak server, though no publisher or viewer can reach these addresses.
//!
//! libwebrtc can't be told to leave an adapter out, so the candidates are dropped before they
//! are sent. It still tries its STUN servers from these adapters, which it reports as a
//! failed send per server (`diagnostics` keeps those out of the log); not gathering on them at all would take a change to the WebRTC fork.
//!
//! Only an adapter with no gateway counts: a Hyper-V switch bridged to the network card
//! carries the computer's own connection, and its candidates stay.
// Linux neither watches nor shares.
#![cfg_attr(
    not(any(target_os = "macos", target_os = "windows", target_os = "ios")),
    allow(dead_code)
)]

use std::{
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// How long a list of adapters is used before it is read again, so a virtual machine started
/// meanwhile is caught without asking Windows on every connection.
const FRESH: Duration = Duration::from_secs(60);

/// The addresses of this computer's virtual machine adapters that have no gateway.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VirtualAdapters(Vec<IpAddr>);

impl VirtualAdapters {
    /// The current list, read again once it is a minute old.
    pub fn current() -> Arc<Self> {
        static LAST: Mutex<Option<(Instant, Arc<VirtualAdapters>)>> = Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((read, adapters)) = last.as_ref()
            && read.elapsed() < FRESH
        {
            return adapters.clone();
        }
        let adapters = Arc::new(Self::read());
        if !adapters.0.is_empty() {
            tracing::debug!(
                target: "flexspeak::stream",
                addresses = adapters.0.len(),
                "virtual machine adapters are left out of connection candidates"
            );
        }
        *last = Some((Instant::now(), adapters.clone()));
        adapters
    }

    #[cfg(target_os = "windows")]
    fn read() -> Self {
        Self(windows::virtual_addresses())
    }

    #[cfg(not(target_os = "windows"))]
    fn read() -> Self {
        Self::default()
    }

    /// Whether `candidate`, as libwebrtc writes one ("candidate:1 1 udp 2122260223
    /// 192.168.56.1 51515 typ host …"), is a host candidate on one of these adapters.
    pub fn hosts(&self, candidate: &str) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let mut fields = candidate.split_ascii_whitespace();
        let Some(address) = fields.nth(4) else {
            return false;
        };
        let host = fields
            .skip_while(|field| *field != "typ")
            .nth(1)
            .is_some_and(|kind| kind == "host");
        host && address
            .parse::<IpAddr>()
            .is_ok_and(|address| self.0.contains(&address))
    }
}

/// Whether an adapter's description names a virtual machine product.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn virtual_machine(description: &str) -> bool {
    let description = description.to_ascii_lowercase();
    ["virtualbox", "hyper-v", "vmware", "parallels"]
        .iter()
        .any(|product| description.contains(product))
}

#[cfg(target_os = "windows")]
mod windows {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use windows_sys::Win32::{
        Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR},
        NetworkManagement::IpHelper::{
            GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
            GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
        },
        Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6},
    };

    /// Every address of a virtual machine adapter without a gateway. Empty if Windows can't
    /// list the adapters: then nothing is left out.
    pub(super) fn virtual_addresses() -> Vec<IpAddr> {
        let flags = GAA_FLAG_INCLUDE_GATEWAYS
            | GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER;
        // u64s keep the buffer aligned for the structures Windows writes into it.
        let mut buffer = vec![0u64; 2048];
        loop {
            let mut size = (buffer.len() * 8) as u32;
            // SAFETY: the buffer holds `size` bytes, aligned for IP_ADAPTER_ADDRESSES_LH.
            let result = unsafe {
                GetAdaptersAddresses(
                    u32::from(AF_UNSPEC),
                    flags,
                    std::ptr::null(),
                    buffer.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            match result {
                NO_ERROR => break,
                ERROR_BUFFER_OVERFLOW if (size as usize) <= 1 << 22 => {
                    buffer = vec![0u64; (size as usize).div_ceil(8)];
                }
                _ => return Vec::new(),
            }
        }
        let mut found = Vec::new();
        let mut adapter = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: Windows links the adapters, their addresses and their gateways into the
        // buffer, which lives until the end of this function; each pointer is null or valid.
        unsafe {
            while let Some(current) = adapter.as_ref() {
                adapter = current.Next;
                if !current.FirstGatewayAddress.is_null()
                    || !super::virtual_machine(&wide(current.Description))
                {
                    continue;
                }
                let mut unicast = current.FirstUnicastAddress;
                while let Some(address) = unicast.as_ref() {
                    unicast = address.Next;
                    if let Some(ip) = ip(address.Address.lpSockaddr) {
                        found.push(ip);
                    }
                }
            }
        }
        found
    }

    /// A null-terminated UTF-16 string from Windows.
    ///
    /// # Safety
    /// `text` is null or points to a null-terminated UTF-16 string.
    unsafe fn wide(text: *const u16) -> String {
        if text.is_null() {
            return String::new();
        }
        let mut length = 0;
        // SAFETY: the caller promises a terminator, so every unit up to it can be read.
        unsafe {
            while *text.add(length) != 0 {
                length += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
        }
    }

    /// The IP address in a socket address from Windows.
    ///
    /// # Safety
    /// `address` is null or points to a socket address of the family it names.
    unsafe fn ip(address: *const SOCKADDR) -> Option<IpAddr> {
        // SAFETY: the caller promises a valid socket address; its family says which it is.
        unsafe {
            let family = address.as_ref()?.sa_family;
            if family == AF_INET {
                let v4 = &*address.cast::<SOCKADDR_IN>();
                let octets = v4.sin_addr.S_un.S_addr.to_ne_bytes();
                Some(IpAddr::V4(Ipv4Addr::from(octets)))
            } else if family == AF_INET6 {
                let v6 = &*address.cast::<SOCKADDR_IN6>();
                Some(IpAddr::V6(Ipv6Addr::from(v6.sin6_addr.u.Byte)))
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_host_candidates_on_virtual_adapters_are_left_out() {
        let adapters = VirtualAdapters(vec![
            "192.168.56.1".parse().unwrap(),
            "fe80::1".parse().unwrap(),
        ]);
        for left_out in [
            "candidate:1 1 udp 2122260223 192.168.56.1 51515 typ host generation 0",
            "candidate:2 1 tcp 1518280447 192.168.56.1 9 typ host tcptype active",
            "candidate:3 1 udp 2122262783 fe80::1 51516 typ host generation 0",
        ] {
            assert!(adapters.hosts(left_out), "{left_out}");
        }
        for kept in [
            "candidate:4 1 udp 2122260223 192.168.178.20 51517 typ host generation 0",
            // Anything but a host candidate is kept, whatever its addresses.
            "candidate:5 1 udp 1686052607 192.168.56.1 51518 typ srflx raddr 10.0.0.2 rport 1",
            "candidate:6 1 udp 41885439 34.40.54.1 3478 typ relay raddr 192.168.56.1 rport 2",
            "candidate:7 1 udp 2122260223 laptop.local 51519 typ host",
            "garbage",
            "",
        ] {
            assert!(!adapters.hosts(kept), "{kept}");
        }
        assert!(
            !VirtualAdapters::default()
                .hosts("candidate:1 1 udp 2122260223 192.168.56.1 51515 typ host generation 0")
        );
    }

    #[test]
    fn virtual_machine_adapters_are_told_by_their_description() {
        for description in [
            "VirtualBox Host-Only Ethernet Adapter",
            "Hyper-V Virtual Ethernet Adapter",
            "VMware Virtual Ethernet Adapter for VMnet8",
            "Parallels Ethernet Adapter",
        ] {
            assert!(virtual_machine(description), "{description}");
        }
        for description in [
            "Realtek Gaming 2.5GbE Family Controller",
            "Intel(R) Wi-Fi 6E AX211 160MHz",
            "WAN Miniport (IP)",
        ] {
            assert!(!virtual_machine(description), "{description}");
        }
    }

    /// Lists this computer's virtual machine adapters, for checking by hand against
    /// `Get-NetAdapter` and `Get-NetIPConfiguration`.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "Reads this computer's network adapters"]
    fn lists_this_computers_virtual_adapters() {
        let adapters = VirtualAdapters::read();
        println!("{adapters:?}");
    }
}
