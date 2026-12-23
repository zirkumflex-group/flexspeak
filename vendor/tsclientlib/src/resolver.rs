//! Resolve TeamSpeak server addresses of any kind.
// Changes with TeamSpeak client 3.1:
// https://support.teamspeakusa.com/index.php?/Knowledgebase/Article/View/332

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::str;

use futures::prelude::*;
use futures::stream::BoxStream;
use hickory_net::proto::rr::rdata::SRV;
use hickory_net::proto::rr::RData;
use hickory_resolver::config::{ResolverConfig, ResolverOpts, CLOUDFLARE};
use hickory_resolver::net::runtime::TokioRuntimeProvider;
use hickory_resolver::TokioResolver;
use itertools::Itertools;
use rand::RngExt;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{self, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::{self, Duration, Instant};
use tracing::{debug, instrument, warn, Instrument};

const DEFAULT_PORT: u16 = 9987;
const DNS_PREFIX_TCP: &str = "_tsdns._tcp.";
const DNS_PREFIX_UDP: &str = "_ts3._udp.";
const NICKNAME_LOOKUP_ADDRESS: &str = "https://named.myteamspeak.com/lookup";
/// How long each lookup may take. They run side by side, so this is also the limit for all.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// Once one lookup has found an address, the ones preferred to it get this long to find a better
/// one. A name server that never answers a question for SRV records then costs two seconds.
const PREFERRED_WAIT: Duration = Duration::from_secs(2);

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
	#[error("Failed to create resolver: {0}")]
	CreateResolver(#[source] hickory_net::NetError),
	#[error("Invalid IPv4 address")]
	InvalidIp4Address,
	#[error("Invalid IPv6 address")]
	InvalidIp6Address,
	#[error("Invalid IP address")]
	InvalidIpAddress,
	#[error("Not a valid nickname")]
	InvalidNickname,
	#[error("Failed to parse port: {0}")]
	InvalidPort(#[source] std::num::ParseIntError),
	#[error("Failed to contact {0} server: {1}")]
	Io(&'static str, #[source] std::io::Error),
	#[error("Failed to parse url: {0}")]
	NicknameParseUrl(#[source] url::ParseError),
	#[error("Failed to resolve nickname: {0}")]
	NicknameResolve(#[source] reqwest::Error),
	#[error("Failed to resolve hostname: {0}")]
	ResolveHost(#[source] tokio::io::Error),
	#[error("Failed to get SRV record")]
	SrvLookup(#[source] hickory_net::NetError),
	#[error("tsdns did not return an ip address but {0:?}")]
	TsdnsAddressInvalidResponse(String),
	#[error("tsdns server does not know the address")]
	TsdnsAddressNotFound,
	#[error("Failed to parse tsdns response: {0}")]
	TsdnsParseResponse(#[source] std::str::Utf8Error),
}

#[derive(Debug, PartialEq, Eq)]
enum ParseIpResult<'a> {
	Addr(SocketAddr),
	Other(&'a str, Option<u16>),
}

/// Look up an address with all available methods.
///
/// The following methods are tried side by side, and what they find is returned in this order:
/// 1. If the address is an ip, the ip is returned
/// 1. Server nicknames are resolved by a http request to TeamSpeak
/// 1. The SRV record at `_ts3._udp.<address>`
/// 1. The SRV record at `_tsdns._tcp.address.tld` to get the address of a tsdns
///    server, e.g. when the address is `ts3.subdomain.from.com`, the SRV record
///    at `_tsdns._tcp.from.com` is requested
/// 1. Directly resolve the address to an ip address
///
/// If a port is given with `:port`, it overwrites the automatically determined
/// port. IPv6 addresses are put in square brackets when a port is present:
/// `[::1]:9987`
#[instrument]
pub fn resolve(address: String) -> impl Stream<Item = Result<SocketAddr>> {
	debug!("Starting resolve");
	let addr;
	let port;
	match parse_ip(&address) {
		Ok(ParseIpResult::Addr(res)) => {
			return stream::once(future::ok(res)).left_stream();
		}
		Ok(ParseIpResult::Other(a, p)) => {
			addr = a.to_string();
			port = p;
			if let Some(port) = port {
				debug!(port, "Found port");
			}
		}
		Err(res) => return stream::once(future::err(res)).left_stream(),
	}

	let mut lookups = Vec::new();

	// Resolve as nickname
	if !address.contains('.') && addr != "localhost" {
		debug!("Resolving nickname");
		// Could be a server nickname
		lookups.push(
			resolve_nickname(address.clone())
				.map_ok(move |mut addr| {
					if let Some(port) = port {
						addr.set_port(port);
					}
					addr
				})
				.boxed(),
		);
	}

	// The system config does not yet work on android:
	// https://github.com/bluejekyll/trust-dns/issues/652
	let addr2 = addr.clone();
	lookups.push(
		stream::once(async move {
			let resolver = create_resolver()?;

			// Try to get the address by an SRV record
			Result::<_>::Ok(resolve_srv(resolver, format!("{DNS_PREFIX_UDP}{addr2}.")))
		})
		.try_flatten()
		.boxed(),
	);

	// Try to get the address of a tsdns server by an SRV record
	let addr2 = addr.clone();
	lookups.push(
		stream::once(async move {
			let resolver = create_resolver()?;
			// Trim address to two components
			let name = if let Some(i) = addr2.rfind('.').and_then(|i| addr2[..i].rfind('.')) {
				&addr2[i + 1..]
			} else {
				&addr2
			};
			// Pick the first srv record of the first server that answers
			Result::<_>::Ok(resolve_srv(resolver, format!("{DNS_PREFIX_TCP}{name}.")).and_then(
				move |srv| {
					let address = address.clone();
					async move {
						// Got tsdns server
						let mut addr = resolve_tsdns(srv, &address).await?;
						if let Some(port) = port {
							// Overwrite port if it was specified
							addr.set_port(port);
						}
						Ok(addr)
					}
				},
			))
		})
		.try_flatten()
		.boxed(),
	);

	// Interpret as normal address and resolve with system resolver
	lookups.push(
		stream::once(async move {
			let res = net::lookup_host((addr.as_str(), port.unwrap_or(DEFAULT_PORT)))
				.await
				.map_err(Error::ResolveHost)?
				.map(Ok)
				.collect::<Vec<_>>();
			Result::<_>::Ok(stream::iter(res))
		})
		.try_flatten()
		.boxed(),
	);

	side_by_side(lookups).map(Ok).right_stream()
}

/// One of the lookups that run side by side.
#[derive(Default)]
struct Lookup {
	/// What it found that was not returned yet.
	found: VecDeque<SocketAddr>,
	over: bool,
}

/// Run all `lookups` at once and return each address they find once, the ones from earlier
/// lookups first.
///
/// They keep running while the caller tries an address, so the next one is there by then.
fn side_by_side(
	lookups: Vec<BoxStream<'static, Result<SocketAddr>>>,
) -> impl Stream<Item = SocketAddr> {
	stream::once(async move {
		let mut results: Vec<Lookup> = Vec::new();
		results.resize_with(lookups.len(), Default::default);
		// Dropping the set ends what still runs.
		let mut tasks = JoinSet::new();
		let (send, recv) = mpsc::unbounded_channel();
		for (i, mut lookup) in lookups.into_iter().enumerate() {
			let send = send.clone();
			let run = async move {
				let all = async {
					while let Some(res) = lookup.next().await {
						match res {
							Ok(addr) => drop(send.send((i, Some(addr)))),
							Err(error) => debug!(%error, "Resolver failed in one step"),
						}
					}
				};
				if time::timeout(LOOKUP_TIMEOUT, all).await.is_err() {
					debug!(step = i, "Resolver gave up on one step");
				}
				let _ = send.send((i, None));
			};
			tasks.spawn(run.in_current_span());
		}
		let seen = Vec::new();
		stream::unfold((results, recv, tasks, None, seen), next_address)
	})
	.flatten()
}

type Running = (
	Vec<Lookup>,
	mpsc::UnboundedReceiver<(usize, Option<SocketAddr>)>,
	JoinSet<()>,
	// Until when later lookups wait for earlier ones, from the first address on
	Option<Instant>,
	// The addresses returned already
	Vec<SocketAddr>,
);

async fn next_address(
	(mut lookups, mut recv, tasks, mut patience, mut seen): Running,
) -> Option<(SocketAddr, Running)> {
	loop {
		// Take what arrived in the meantime, before anything else is decided.
		while let Ok((i, res)) = recv.try_recv() {
			match res {
				Some(addr) => lookups[i].found.push_back(addr),
				None => lookups[i].over = true,
			}
		}
		if patience.is_none() && lookups.iter().any(|l| !l.found.is_empty()) {
			patience = Some(Instant::now() + PREFERRED_WAIT);
		}
		let patient = patience.is_none_or(|until| Instant::now() < until);
		for lookup in &mut lookups {
			while let Some(addr) = lookup.found.pop_front() {
				if !seen.contains(&addr) {
					seen.push(addr);
					return Some((addr, (lookups, recv, tasks, patience, seen)));
				}
			}
			if !lookup.over && patient {
				break;
			}
		}
		if lookups.iter().all(|l| l.over) {
			return None;
		}

		// Wait for the next result, but not past the point where patience runs out.
		let until = patience.filter(|_| patient && lookups.iter().any(|l| !l.found.is_empty()));
		let next = match until {
			Some(until) => match time::timeout_at(until, recv.recv()).await {
				Ok(next) => next,
				Err(_) => continue,
			},
			None => recv.recv().await,
		};
		match next {
			Some((i, Some(addr))) => lookups[i].found.push_back(addr),
			Some((i, None)) => lookups[i].over = true,
			// Every lookup is gone.
			None => lookups.iter_mut().for_each(|l| l.over = true),
		}
	}
}

// Windows for some reason automatically adds a link-local address to the dns
// resolver. These addresses are usually not reachable and should be filtered out.
// See: https://superuser.com/questions/638566/strange-value-in-dns-shown-in-ipconfig
const FILTERED_IPS: &[IpAddr] = &[
	IpAddr::V6(Ipv6Addr::new(0xfec0, 0, 0, 0xffff, 0, 0, 0, 1)),
	IpAddr::V6(Ipv6Addr::new(0xfec0, 0, 0, 0xffff, 0, 0, 0, 2)),
	IpAddr::V6(Ipv6Addr::new(0xfec0, 0, 0, 0xffff, 0, 0, 0, 3)),
];

fn create_resolver() -> Result<TokioResolver> {
	let (config, options) = match hickory_resolver::system_conf::read_system_conf() {
		Ok((mut config, options)) => {
			config.name_servers.retain(|ns| !FILTERED_IPS.contains(&ns.ip));
			(config, options)
		}
		Err(error) => {
			warn!(%error, "Failed to use system dns resolver config");
			// Fallback
			(ResolverConfig::udp_and_tcp(&CLOUDFLARE), ResolverOpts::default())
		}
	};
	let mut builder = TokioResolver::builder_with_config(config, TokioRuntimeProvider::default());
	*builder.options_mut() = options;
	builder.build().map_err(Error::CreateResolver)
}

fn parse_ip(address: &str) -> Result<ParseIpResult<'_>> {
	let mut addr = address;
	let mut port = None;
	if let Some(pos) = address.rfind(':') {
		// Either with port or IPv6 address
		if address.find(':').unwrap() == pos {
			// Port is appended
			addr = &address[..pos];
			port = Some(&address[pos + 1..]);
			if addr.chars().all(|c| c.is_ascii_digit() || c == '.') {
				// IPv4 address
				return Ok(ParseIpResult::Addr(
					std::net::ToSocketAddrs::to_socket_addrs(address)
						.map_err(|_| Error::InvalidIp4Address)?
						.next()
						.ok_or(Error::InvalidIp4Address)?,
				));
			}
		} else if let Some(pos_bracket) = address.rfind(']') {
			if pos_bracket < pos {
				// IPv6 address and port
				return Ok(ParseIpResult::Addr(
					std::net::ToSocketAddrs::to_socket_addrs(address)
						.map_err(|_| Error::InvalidIp6Address)?
						.next()
						.ok_or(Error::InvalidIp6Address)?,
				));
			} else if pos_bracket == address.len() - 1 && address.starts_with('[') {
				// IPv6 address
				return Ok(ParseIpResult::Addr(
					std::net::ToSocketAddrs::to_socket_addrs(&(
						&address[1..pos_bracket],
						DEFAULT_PORT,
					))
					.map_err(|_| Error::InvalidIp6Address)?
					.next()
					.ok_or(Error::InvalidIp6Address)?,
				));
			} else {
				return Err(Error::InvalidIpAddress);
			}
		} else {
			// IPv6 address
			return Ok(ParseIpResult::Addr(
				std::net::ToSocketAddrs::to_socket_addrs(&(address, DEFAULT_PORT))
					.map_err(|_| Error::InvalidIp6Address)?
					.next()
					.ok_or(Error::InvalidIp6Address)?,
			));
		}
	} else if address.chars().all(|c| c.is_ascii_digit() || c == '.') {
		// IPv4 address
		return Ok(ParseIpResult::Addr(
			std::net::ToSocketAddrs::to_socket_addrs(&(address, DEFAULT_PORT))
				.map_err(|_| Error::InvalidIp4Address)?
				.next()
				.ok_or(Error::InvalidIp4Address)?,
		));
	}
	let port = if let Some(port) = port.map(|p| p.parse().map_err(Error::InvalidPort)) {
		Some(port?)
	} else {
		None
	};
	Ok(ParseIpResult::Other(addr, port))
}

pub fn resolve_nickname(nickname: String) -> impl Stream<Item = Result<SocketAddr>> {
	stream::once(async {
		let nickname = nickname;
		let url =
			reqwest::Url::parse_with_params(NICKNAME_LOOKUP_ADDRESS, Some(("name", &nickname)))
				.map_err(Error::NicknameParseUrl)?;
		let body = reqwest::get(url)
			.await
			.map_err(Error::NicknameResolve)?
			.error_for_status()
			.map_err(Error::NicknameResolve)?
			.text()
			.await
			.map_err(Error::NicknameResolve)?;
		let addrs = body
			.split(&['\r', '\n'][..])
			.filter(|s| !s.is_empty())
			.map(|s| Result::<_>::Ok(s.to_string()))
			.collect::<Vec<_>>();

		Result::<_>::Ok(
			stream::iter(addrs)
				.and_then(|addr| async move {
					match parse_ip(&addr)? {
						ParseIpResult::Addr(a) => Ok(stream::once(future::ok(a)).left_stream()),
						ParseIpResult::Other(a, p) => {
							let addrs = net::lookup_host((a, p.unwrap_or(DEFAULT_PORT)))
								.await
								.map_err(Error::ResolveHost)?
								.collect::<Vec<_>>();
							Ok(stream::iter(addrs).map(Result::<_>::Ok).right_stream())
						}
					}
				})
				.try_flatten(),
		)
	})
	.try_flatten()
}

pub async fn resolve_tsdns<A: net::ToSocketAddrs>(server: A, addr: &str) -> Result<SocketAddr> {
	let mut stream = TcpStream::connect(server).await.map_err(|e| Error::Io("tsdns", e))?;
	stream.write_all(addr.as_bytes()).await.map_err(|e| Error::Io("tsdns", e))?;
	let mut data = Vec::new();
	stream.read_to_end(&mut data).await.map_err(|e| Error::Io("tsdns", e))?;

	let addr = str::from_utf8(&data).map_err(Error::TsdnsParseResponse)?;
	if addr.starts_with("404") {
		return Err(Error::TsdnsAddressNotFound);
	}
	match parse_ip(addr)? {
		ParseIpResult::Addr(a) => Ok(a),
		_ => Err(Error::TsdnsAddressInvalidResponse(addr.to_string())),
	}
}

/// The order to try these records in: the lowest priority first, and by chance among equals, the
/// heavier the likelier. A weight of 0, which a server's only record often has, comes last.
fn by_preference(mut records: Vec<SRV>) -> Vec<SRV> {
	records.sort_by_key(|srv| srv.priority);
	let mut sorted = Vec::new();
	for (_, equals) in &records.into_iter().chunk_by(|srv| srv.priority) {
		let (mut weighted, unweighted): (Vec<_>, Vec<_>) = equals.partition(|srv| srv.weight > 0);
		while !weighted.is_empty() {
			let total = weighted.iter().map(|srv| u32::from(srv.weight)).sum::<u32>();
			let mut left = rand::rng().random_range(1..=total);
			let picked = weighted.iter().position(|srv| {
				let weight = u32::from(srv.weight);
				let here = left <= weight;
				left = left.saturating_sub(weight);
				here
			});
			sorted.push(weighted.remove(picked.unwrap_or(0)));
		}
		sorted.extend(unweighted);
	}
	sorted
}

fn resolve_srv(resolver: TokioResolver, addr: String) -> impl Stream<Item = Result<SocketAddr>> {
	stream::once(async {
		let lookup = resolver.srv_lookup(addr).await.map_err(Error::SrvLookup)?;
		let srvs = lookup
			.answers()
			.iter()
			// An alias answers with its CNAME record as well
			.filter_map(|r| if let RData::SRV(srv) = &r.data { Some(srv.clone()) } else { None })
			.collect::<Vec<_>>();

		let res = by_preference(srvs)
			.into_iter()
			.map(|e| Ok((e.target.to_ascii(), e.port)))
			.collect::<Vec<Result<(String, u16)>>>();
		drop(resolver);
		Ok(stream::iter(res)
			.and_then(|(e, port)| async move {
				let res = net::lookup_host((e.as_str(), port))
					.await
					.map_err(Error::ResolveHost)?
					.map(Ok)
					.collect::<Vec<_>>();
				Ok(stream::iter(res))
			})
			.try_flatten())
	})
	.try_flatten()
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::tests::create_logger;

	#[test]
	fn parse_ip_without_port() {
		let res = parse_ip("127.0.0.1");
		assert_eq!(
			res.unwrap(),
			ParseIpResult::Addr(format!("127.0.0.1:{}", DEFAULT_PORT).parse().unwrap())
		);
	}

	#[test]
	fn parse_ip_with_port() {
		let res = parse_ip("127.0.0.1:1");
		assert_eq!(res.unwrap(), ParseIpResult::Addr("127.0.0.1:1".parse().unwrap()));
	}

	#[test]
	fn parse_ip6_without_port() {
		let res = parse_ip("::");
		assert_eq!(
			res.unwrap(),
			ParseIpResult::Addr(format!("[::]:{}", DEFAULT_PORT).parse().unwrap())
		);
	}

	#[test]
	fn parse_ip6_without_port2() {
		let res = parse_ip("[::]");
		assert_eq!(
			res.unwrap(),
			ParseIpResult::Addr(format!("[::]:{}", DEFAULT_PORT).parse().unwrap())
		);
	}

	#[test]
	fn parse_ip6_with_port() {
		let res = parse_ip("[::]:1");
		assert_eq!(res.unwrap(), ParseIpResult::Addr("[::]:1".parse().unwrap()));
	}

	#[test]
	fn parse_ip_address_without_port() {
		assert_eq!(parse_ip("localhost").unwrap(), ParseIpResult::Other("localhost", None));
	}

	#[test]
	fn parse_ip_address_with_port() {
		assert_eq!(parse_ip("localhost:1").unwrap(), ParseIpResult::Other("localhost", Some(1)));
	}

	#[test]
	fn parse_ip_with_large_port() {
		assert!(parse_ip("127.0.0.1:65536").is_err());
	}

	#[test]
	fn every_srv_record_is_tried_in_the_order_the_server_asks_for() {
		let record = |priority, weight, port| {
			SRV::new(priority, weight, port, "voice.example.com.".parse().unwrap())
		};
		let ports =
			|records| by_preference(records).iter().map(|srv: &SRV| srv.port).collect::<Vec<_>>();
		assert_eq!(ports(vec![record(0, 0, 1)]), [1]);
		assert!(ports(Vec::new()).is_empty());
		let mut first = [0; 2];
		for _ in 0..400 {
			let ports = ports(vec![
				record(20, 5, 5),
				record(10, 30, 1),
				record(20, 0, 6),
				record(10, 0, 3),
				record(10, 10, 2),
			]);
			assert_eq!(ports[2..], [3, 5, 6]);
			assert_eq!(ports[0] + ports[1], 3);
			first[usize::from(ports[0] - 1)] += 1;
		}
		// Three to one by weight; both come first now and then.
		assert!(first[0] > first[1] && first[1] > 0, "{:?}", first);
	}

	fn addr(last: u8) -> SocketAddr {
		SocketAddr::from(([10, 0, 0, last], DEFAULT_PORT))
	}

	/// A lookup that finds these addresses, each after so many milliseconds, and is over then.
	fn lookup(finds: &[(u64, u8)]) -> BoxStream<'static, Result<SocketAddr>> {
		let start = Instant::now();
		stream::iter(finds.to_vec())
			.then(move |(ms, last)| async move {
				time::sleep_until(start + Duration::from_millis(ms)).await;
				Ok(addr(last))
			})
			.boxed()
	}

	/// A lookup that never gets an answer.
	fn unanswered() -> BoxStream<'static, Result<SocketAddr>> {
		stream::pending().boxed()
	}

	/// What the lookups return, and after how many milliseconds.
	async fn found(
		lookups: Vec<BoxStream<'static, Result<SocketAddr>>>,
	) -> (Vec<(u128, SocketAddr)>, u128) {
		let start = Instant::now();
		let found = side_by_side(lookups)
			.map(|addr| (start.elapsed().as_millis(), addr))
			.collect::<Vec<_>>()
			.await;
		(found, start.elapsed().as_millis())
	}

	#[tokio::test(start_paused = true)]
	async fn lookups_run_side_by_side_and_keep_their_order() {
		// The plain lookup answers first, the SRV record still comes first.
		let lookups = vec![lookup(&[(40, 1), (60, 2)]), lookup(&[]), lookup(&[(5, 3), (5, 1)])];
		let (found, _) = found(lookups).await;
		// 10.0.0.1 was found twice and is returned once.
		assert_eq!(found, [(40, addr(1)), (60, addr(2)), (60, addr(3))]);
	}

	/// Some networks drop questions for SRV records, although the plain name resolves at once.
	#[tokio::test(start_paused = true)]
	async fn a_question_that_is_never_answered_holds_the_others_up_for_two_seconds() {
		let (found, over) = found(vec![unanswered(), unanswered(), lookup(&[(5, 3)])]).await;
		assert_eq!(found, [(2005, addr(3))]);
		assert_eq!(over, LOOKUP_TIMEOUT.as_millis());
	}

	#[tokio::test(start_paused = true)]
	async fn a_late_answer_still_counts() {
		// It comes after patience ran out, but before the limit.
		let (found, _) = found(vec![lookup(&[(3000, 1)]), lookup(&[(5, 3)])]).await;
		assert_eq!(found, [(2005, addr(3)), (3000, addr(1))]);
	}

	/// While the internet is down, nothing answers.
	#[tokio::test(start_paused = true)]
	async fn lookups_without_an_answer_end_together() {
		let (found, over) = found(vec![unanswered(), unanswered(), unanswered()]).await;
		assert_eq!(found, []);
		assert_eq!(over, 5000);
	}

	/// The first address is tried for a few seconds. What the others find meanwhile is there
	/// right after.
	#[tokio::test(start_paused = true)]
	async fn lookups_go_on_while_an_address_is_tried() {
		let mut lookups = Box::pin(side_by_side(vec![lookup(&[(5, 1)]), lookup(&[(800, 2)])]));
		assert_eq!(lookups.next().await, Some(addr(1)));
		time::sleep(Duration::from_secs(8)).await;
		let start = Instant::now();
		assert_eq!(lookups.next().await, Some(addr(2)));
		assert_eq!(lookups.next().await, None);
		assert_eq!(start.elapsed(), Duration::ZERO);
	}

	#[tokio::test]
	async fn resolve_localhost() {
		create_logger();
		let res: Vec<_> = resolve("127.0.0.1".into()).map(|r| r.unwrap()).collect().await;
		let addr = format!("127.0.0.1:{}", DEFAULT_PORT).parse::<SocketAddr>().unwrap();
		assert_eq!(res.as_slice(), &[addr]);
	}

	#[tokio::test]
	async fn resolve_localhost2() {
		create_logger();
		let res: Vec<_> = resolve("localhost".into()).map(|r| r.unwrap()).collect().await;
		assert!(res.contains(&format!("127.0.0.1:{}", DEFAULT_PORT).parse().unwrap()));
	}

	#[tokio::test]
	async fn resolve_example() {
		create_logger();
		let res: Vec<_> = resolve("example.com".into()).map(|r| r.unwrap()).collect().await;
		assert!(!res.is_empty());
	}

	#[tokio::test]
	async fn resolve_splamy_de() {
		create_logger();

		let res: Vec<_> = tokio::time::timeout(
			Duration::from_secs(5),
			resolve("splamy.de".into()).map(|r| r.unwrap()).collect(),
		)
		.await
		.expect("Resolve takes unacceptable long");
		assert!(res.contains(&format!("37.120.179.68:{}", DEFAULT_PORT).parse().unwrap()));
	}

	#[tokio::test]
	async fn resolve_loc() {
		create_logger();
		let res: Vec<_> = resolve("loc".into()).map(|r| r.unwrap()).collect().await;
		assert!(res.contains(&format!("127.0.0.1:{}", DEFAULT_PORT).parse().unwrap()));
	}
}
