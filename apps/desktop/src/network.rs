//! The computer's own side of a voice connection: noticing that its way to the server changed,
//! and marking the voice packets for the Wi-Fi.
//!
//! The server knows a client by the address its packets come from. Another network, a VPN going
//! up or down, or a night's sleep ends a connection without either side being told, and it would
//! take the library half a minute without answers to call it lost.
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant, SystemTime},
};

/// How often the way to the server is looked at.
const CHECK: Duration = Duration::from_millis(500);
/// The server answers a ping every second, so this long without an answer means that nothing
/// gets through.
const SILENCE: Duration = Duration::from_secs(2);
/// How long a new address must hold: while Windows switches networks, it can change twice.
const SETTLE: Duration = Duration::from_millis(500);
/// An answer this long after the address changed can't have been under way before.
const WORKS: Duration = Duration::from_secs(1);
/// A check this late means the computer slept.
const ASLEEP: Duration = Duration::from_secs(5);

/// The address packets to `server` leave from, or `None` while there is no way there. It only
/// asks the system for the route; nothing is sent. Without a server, the way to the internet
/// counts, through an address that is set aside for documentation.
pub fn local_address(server: Option<SocketAddr>) -> Option<IpAddr> {
    let server = server.unwrap_or(SocketAddr::from(([192, 0, 2, 1], 9)));
    let any: IpAddr = if server.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    let socket = UdpSocket::bind((any, 0)).ok()?;
    socket.connect(server).ok()?;
    let local = socket.local_addr().ok()?.ip();
    (!local.is_unspecified()).then_some(local)
}

/// Why a connection is worth making anew before it counts as lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Packets to the server now leave from another address, and it stopped answering.
    Address,
    /// The computer slept, and the server hasn't answered since.
    Woke,
}

/// Watches the way to one server.
#[derive(Default)]
pub struct Watch {
    /// Where packets to the server left from when it last answered, or when the wait for the
    /// next attempt began.
    local: Option<IpAddr>,
    /// Another address since then, and when it showed up.
    other: Option<(IpAddr, Instant)>,
    checked: Option<Instant>,
    /// The last call on both clocks: some systems stop the first one while they sleep.
    called: Option<(Instant, SystemTime)>,
    woke: Option<Instant>,
}

impl Watch {
    /// A connection was made or lost: compare with this address from now on.
    pub fn begin(&mut self, local: Option<IpAddr>) {
        self.local = local;
        self.other = None;
        self.woke = None;
    }

    /// Whether to connect anew. `silence` is how long ago the server last answered; `local` is
    /// [`local_address`], asked twice a second.
    pub fn connected(
        &mut self,
        now: Instant,
        wall: SystemTime,
        silence: Duration,
        local: impl FnOnce() -> Option<IpAddr>,
    ) -> Option<Change> {
        if self.slept(now, wall) {
            self.woke = Some(now);
        }
        if let Some(woke) = self.woke {
            let awake = now.saturating_duration_since(woke);
            if silence < awake {
                self.woke = None;
            } else if awake >= SILENCE {
                self.woke = None;
                return Some(Change::Woke);
            }
        }
        if !self.due(now) {
            return None;
        }
        let held = self.held(local(), now)?;
        // Still answered: the server doesn't mind, or the way there never changed for it.
        if silence + WORKS < held {
            self.local = self.other.take().map(|(address, _)| address);
        } else if held >= SETTLE && silence >= SILENCE {
            return Some(Change::Address);
        }
        None
    }

    /// Whether the next attempt is worth making now instead of after its wait: there is a way
    /// to the server again, or another one.
    pub fn waiting(
        &mut self,
        now: Instant,
        wall: SystemTime,
        local: impl FnOnce() -> Option<IpAddr>,
    ) -> bool {
        if self.slept(now, wall) {
            return true;
        }
        if !self.due(now) {
            return false;
        }
        let address = local();
        if address.is_none() {
            self.local = None;
        }
        let settled = self.held(address, now).is_some_and(|held| held >= SETTLE);
        if settled {
            self.local = self.other.take().map(|(address, _)| address);
        }
        settled
    }

    /// How long the way there has started at another address than the known one.
    fn held(&mut self, address: Option<IpAddr>, now: Instant) -> Option<Duration> {
        let Some(address) = address.filter(|address| Some(*address) != self.local) else {
            self.other = None;
            return None;
        };
        let since = match self.other {
            Some((other, since)) if other == address => since,
            _ => now,
        };
        self.other = Some((address, since));
        Some(now.saturating_duration_since(since))
    }

    fn due(&mut self, now: Instant) -> bool {
        let due = self
            .checked
            .is_none_or(|at| now.saturating_duration_since(at) >= CHECK);
        if due {
            self.checked = Some(now);
        }
        due
    }

    fn slept(&mut self, now: Instant, wall: SystemTime) -> bool {
        let last = self.called.replace((now, wall));
        last.is_some_and(|(at, on_the_wall)| {
            now.saturating_duration_since(at) >= ASLEEP
                || wall
                    .duration_since(on_the_wall)
                    .is_ok_and(|gap| gap >= ASLEEP)
        })
    }
}

/// Puts the packets this socket sends to the server into the Wi-Fi's class for voice, so they
/// go ahead of an upload in the queue to the access point. Windows takes this only through its
/// qWAVE service. What it returns holds the mark for as long as the socket lives; a computer
/// without the service sends voice as before.
#[cfg(windows)]
pub fn mark_voice(
    socket: &tokio::net::UdpSocket,
    server: SocketAddr,
) -> Option<Box<dyn std::any::Any + Send + Sync>> {
    use std::os::windows::io::AsRawSocket;
    if server.ip().is_loopback() {
        return None;
    }
    let socket = socket.as_raw_socket() as usize;
    let mark = std::sync::Arc::new(qwave::Mark::default());
    let marking = mark.clone();
    // The first use starts the service, which can take a moment the connection needn't wait for.
    std::thread::Builder::new()
        .name("voice-mark".into())
        .spawn(move || marking.set(socket, server))
        .ok()?;
    Some(Box::new(qwave::Marked(mark)))
}

#[cfg(windows)]
mod qwave {
    use std::{
        ffi::c_void,
        net::SocketAddr,
        sync::{Arc, Mutex, PoisonError},
    };
    use windows_sys::Win32::{
        Networking::WinSock::{
            AF_INET, AF_INET6, IN_ADDR, IN_ADDR_0, IN6_ADDR, IN6_ADDR_0, SOCKADDR, SOCKADDR_IN,
            SOCKADDR_IN6, SOCKADDR_IN6_0,
        },
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    };

    // From qos2.h
    const VOICE: i32 = 4;
    /// Only the mark is wanted, not the service's own measuring of the line.
    const NON_ADAPTIVE: u32 = 2;
    type CreateHandle = unsafe extern "system" fn(*const [u16; 2], *mut *mut c_void) -> i32;
    type AddSocketToFlow =
        unsafe extern "system" fn(*mut c_void, usize, *const SOCKADDR, i32, u32, *mut u32) -> i32;
    type CloseHandle = unsafe extern "system" fn(*mut c_void) -> i32;

    struct Library {
        create: CreateHandle,
        add: AddSocketToFlow,
        close: CloseHandle,
    }

    /// The library, or `None` where Windows comes without it, as some servers do.
    fn library() -> Option<&'static Library> {
        static LIBRARY: std::sync::OnceLock<Option<Library>> = std::sync::OnceLock::new();
        LIBRARY
            .get_or_init(|| {
                let name: Vec<u16> = "qwave.dll".encode_utf16().chain([0]).collect();
                // Safety: a NUL-terminated name that outlives the call, found in System32 only.
                // The library is never unloaded, so its functions stay valid, and their types
                // are the ones in qos2.h.
                unsafe {
                    let module = LoadLibraryExW(
                        name.as_ptr(),
                        std::ptr::null_mut(),
                        LOAD_LIBRARY_SEARCH_SYSTEM32,
                    );
                    if module.is_null() {
                        return None;
                    }
                    type Function = unsafe extern "system" fn() -> isize;
                    Some(Library {
                        create: std::mem::transmute::<Function, CreateHandle>(GetProcAddress(
                            module,
                            c"QOSCreateHandle".as_ptr().cast(),
                        )?),
                        add: std::mem::transmute::<Function, AddSocketToFlow>(GetProcAddress(
                            module,
                            c"QOSAddSocketToFlow".as_ptr().cast(),
                        )?),
                        close: std::mem::transmute::<Function, CloseHandle>(GetProcAddress(
                            module,
                            c"QOSCloseHandle".as_ptr().cast(),
                        )?),
                    })
                }
            })
            .as_ref()
    }

    #[derive(Default)]
    enum State {
        #[default]
        Unset,
        /// The service's handle, as a number so it can change threads.
        Set(usize),
        /// The socket is gone, and its number may already belong to another one.
        Gone,
    }

    #[derive(Default)]
    pub struct Mark(Mutex<State>);

    impl Mark {
        pub fn set(&self, socket: usize, server: SocketAddr) {
            let Some(library) = library() else {
                tracing::debug!("Voice packets stay unmarked: no qWAVE");
                return;
            };
            let mut handle = std::ptr::null_mut();
            // Safety: version 1.0 and a place for the handle.
            if unsafe { (library.create)(&[1, 0], &mut handle) } == 0 {
                let error = std::io::Error::last_os_error();
                tracing::debug!(%error, "Voice packets stay unmarked: no qWAVE service");
                return;
            }
            // Held from here on, so the socket can't close in between.
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let marked = !matches!(*state, State::Gone) && add(library, handle, socket, server);
            if marked {
                *state = State::Set(handle as usize);
            } else {
                // Safety: the handle made above, not used again.
                unsafe { (library.close)(handle) };
            }
            tracing::debug!(marked, "Marked voice packets");
        }

        fn clear(&self) {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if let State::Set(handle) = std::mem::replace(&mut *state, State::Gone)
                && let Some(library) = library()
            {
                // Safety: a handle from `create`, closed once. This ends the socket's flow.
                unsafe { (library.close)(handle as *mut c_void) };
            }
        }
    }

    fn add(library: &Library, handle: *mut c_void, socket: usize, server: SocketAddr) -> bool {
        let mut flow = 0;
        let mut add = |address: *const SOCKADDR| {
            // Safety: a live handle and socket, and an address of the family it names.
            unsafe { (library.add)(handle, socket, address, VOICE, NON_ADAPTIVE, &mut flow) != 0 }
        };
        match server {
            SocketAddr::V4(server) => {
                let address = SOCKADDR_IN {
                    sin_family: AF_INET,
                    sin_port: server.port().to_be(),
                    sin_addr: IN_ADDR {
                        S_un: IN_ADDR_0 {
                            S_addr: u32::from_ne_bytes(server.ip().octets()),
                        },
                    },
                    sin_zero: [0; 8],
                };
                add((&raw const address).cast())
            }
            SocketAddr::V6(server) => {
                let address = SOCKADDR_IN6 {
                    sin6_family: AF_INET6,
                    sin6_port: server.port().to_be(),
                    sin6_flowinfo: server.flowinfo(),
                    sin6_addr: IN6_ADDR {
                        u: IN6_ADDR_0 {
                            Byte: server.ip().octets(),
                        },
                    },
                    Anonymous: SOCKADDR_IN6_0 {
                        sin6_scope_id: server.scope_id(),
                    },
                };
                add((&raw const address).cast())
            }
        }
    }

    /// Takes the mark back before its socket closes.
    pub struct Marked(pub Arc<Mark>);
    impl Drop for Marked {
        fn drop(&mut self) {
            self.0.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two networks, and a clock that both runs of a test read.
    const HOME: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));
    const PHONE: IpAddr = IpAddr::V4(Ipv4Addr::new(172, 20, 10, 2));

    struct Clock {
        start: Instant,
        wall: SystemTime,
        ms: u64,
    }
    impl Clock {
        fn new() -> Self {
            Self {
                start: Instant::now(),
                wall: SystemTime::now(),
                ms: 0,
            }
        }
        fn now(&self) -> (Instant, SystemTime) {
            let passed = Duration::from_millis(self.ms);
            (self.start + passed, self.wall + passed)
        }
    }

    /// Runs a connected watch for `ms`, at the session's tick. The server's last answer came at
    /// `answered` (a time on the clock), or keeps coming with `None`. Returns when it asked for
    /// a new connection, and why.
    fn run(
        watch: &mut Watch,
        clock: &mut Clock,
        ms: u64,
        answered: Option<u64>,
        local: Option<IpAddr>,
    ) -> Option<(u64, Change)> {
        let until = clock.ms + ms;
        while clock.ms < until {
            clock.ms += 10;
            let (now, wall) = clock.now();
            let silence = answered.map_or(clock.ms % 1000, |at| clock.ms - at);
            let silence = Duration::from_millis(silence);
            if let Some(change) = watch.connected(now, wall, silence, || local) {
                return Some((clock.ms, change));
            }
        }
        None
    }

    #[test]
    fn another_network_is_noticed_in_seconds() {
        let (mut watch, mut clock) = (Watch::default(), Clock::new());
        watch.begin(Some(HOME));
        assert_eq!(run(&mut watch, &mut clock, 60_000, None, Some(HOME)), None);
        let (at, change) = run(&mut watch, &mut clock, 60_000, Some(60_000), Some(PHONE)).unwrap();
        assert_eq!(change, Change::Address);
        assert!((62_000..=62_600).contains(&at), "after {at} ms");
    }

    #[test]
    fn a_call_that_goes_on_is_left_alone() {
        let (mut watch, mut clock) = (Watch::default(), Clock::new());
        watch.begin(Some(HOME));
        // A VPN comes up and the server keeps answering.
        assert_eq!(run(&mut watch, &mut clock, 10_000, None, Some(PHONE)), None);
        // From then on that is the way there: a server that goes quiet is waited for as usual.
        assert_eq!(
            run(&mut watch, &mut clock, 29_000, Some(10_000), Some(PHONE)),
            None
        );
        // So it is with a quiet server and the same network.
        let mut watch = Watch::default();
        watch.begin(Some(HOME));
        assert_eq!(
            run(&mut watch, &mut clock, 29_000, Some(39_000), Some(HOME)),
            None
        );
        // With no network at all there is nothing to connect with.
        assert_eq!(
            run(&mut watch, &mut clock, 29_000, Some(68_000), None),
            None
        );
    }

    #[test]
    fn an_address_that_does_not_hold_is_ignored() {
        let (mut watch, mut clock) = (Watch::default(), Clock::new());
        watch.begin(Some(HOME));
        for local in [Some(PHONE), None, Some(HOME), Some(PHONE), Some(HOME)] {
            assert_eq!(run(&mut watch, &mut clock, 490, Some(0), local), None);
        }
    }

    #[test]
    fn waking_up_reconnects_unless_the_server_still_answers() {
        for (instant_runs, answers) in [(true, false), (false, false), (true, true)] {
            let (mut watch, mut clock) = (Watch::default(), Clock::new());
            watch.begin(Some(HOME));
            assert_eq!(run(&mut watch, &mut clock, 1000, None, Some(HOME)), None);
            // Some systems stop the first clock for the night.
            let night = Duration::from_secs(8 * 3600);
            clock.wall += night;
            if instant_runs {
                clock.start += night;
            }
            let answered = (!answers).then_some(1000);
            let found = run(&mut watch, &mut clock, 10_000, answered, Some(HOME));
            if answers {
                assert_eq!(found, None);
            } else {
                let (at, change) = found.unwrap();
                assert_eq!(change, Change::Woke);
                assert!((3000..=3100).contains(&at), "after {at} ms");
            }
        }
    }

    #[test]
    fn a_network_that_comes_back_is_tried_at_once() {
        let (mut watch, mut clock) = (Watch::default(), Clock::new());
        let mut wait = |ms: u64, local: Option<IpAddr>, watch: &mut Watch| {
            let until = clock.ms + ms;
            let mut found = Vec::new();
            while clock.ms < until {
                clock.ms += 10;
                let (now, wall) = clock.now();
                if watch.waiting(now, wall, || local) {
                    found.push(clock.ms);
                }
            }
            found
        };
        watch.begin(Some(HOME));
        assert!(wait(20_000, Some(HOME), &mut watch).is_empty());
        assert!(wait(20_000, None, &mut watch).is_empty());
        // Once, half a second to a second after it is back.
        let back = wait(20_000, Some(HOME), &mut watch);
        assert!(matches!(back[..], [40_500..=41_100]), "{back:?}");
        // Another network is news as well.
        assert_eq!(wait(20_000, Some(PHONE), &mut watch).len(), 1);
    }

    #[test]
    fn the_way_to_this_computer_starts_on_it() {
        let here = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(local_address(Some("127.0.0.1:9987".parse().unwrap())), here);
    }
}
