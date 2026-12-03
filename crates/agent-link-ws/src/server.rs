//! The local listener. It filters peers to local ranges, runs pairing (with the owner's
//! confirmation) or an authenticated reconnect, checks revocation on every received frame,
//! and hands the session to the application's handler.

use crate::carrier::Socket;
use agent_link_core::{
    net, noise, DeviceRecord, DeviceStore, FrameBinding, HostId, HostIdentity, LinkConfig,
    NoiseSession, PairingOffer, PendingHandshake,
};
use anyhow::{ensure, Result};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    collections::BTreeMap,
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The most connections the server holds open before their handshake completes, counting
/// direct and relayed ones. A connection past this is closed at once, so a peer that opens
/// sockets and never finishes the handshake cannot pile up threads and file descriptors.
pub const MAX_PENDING_HANDSHAKES: usize = 16;

/// A device waiting for the owner's pairing decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDevice {
    pub client_id: String,
    pub name: String,
}

/// The authenticated device behind a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub host_id: HostId,
    pub client_id: String,
    pub name: String,
}

/// What the application implements: one call per authenticated session, on its own thread.
/// Returning (or an error) closes the carrier.
pub trait SessionHandler: Send + Sync + 'static {
    fn serve(&self, peer: &Peer, link: &mut Link) -> Result<()>;
}

struct Confirmation {
    device: PendingDevice,
    answer: Mutex<Option<bool>>,
    changed: Condvar,
}

struct Shared {
    config: LinkConfig,
    host: HostIdentity,
    store: Mutex<DeviceStore>,
    offer: Mutex<Option<PairingOffer>>,
    pending: Mutex<BTreeMap<String, Arc<Confirmation>>>,
    running: AtomicBool,
    extra_ranges: Vec<net::Cidr>,
    relay_address: Mutex<Option<String>>,
    handshakes: AtomicUsize,
}

impl Shared {
    /// Takes one of the `MAX_PENDING_HANDSHAKES` slots, or `None` when all are in use.
    fn handshake_slot(self: &Arc<Self>) -> Option<HandshakeSlot> {
        // The slot exists from here, so an over-cap attempt gives it back on drop.
        let slot = HandshakeSlot(self.clone());
        (self.handshakes.fetch_add(1, Ordering::AcqRel) < MAX_PENDING_HANDSHAKES).then_some(slot)
    }
}

/// A connection still in its handshake; dropping it frees the slot.
struct HandshakeSlot(Arc<Shared>);

impl Drop for HandshakeSlot {
    fn drop(&mut self) {
        self.0.handshakes.fetch_sub(1, Ordering::AcqRel);
    }
}

/// An authenticated, encrypted session the handler reads and writes typed frames on.
pub struct Link<'a> {
    socket: &'a mut Socket,
    session: &'a mut NoiseSession,
    shared: &'a Shared,
}

impl Link<'_> {
    pub fn host_id(&self) -> &HostId {
        self.session.host_id()
    }

    pub fn client_id(&self) -> &str {
        self.session.client_id()
    }

    pub fn protocol_major(&self) -> u16 {
        self.session.protocol_major()
    }

    /// Whether the device is still paired; the host checks this before delivering frames.
    pub fn is_active(&self) -> Result<bool> {
        self.shared
            .store
            .lock()
            .unwrap()
            .active_device(self.session.client_id())
    }

    /// The paired-device store, for exactly-once request claims.
    pub fn with_store<R>(&self, f: impl FnOnce(&DeviceStore) -> R) -> R {
        f(&self.shared.store.lock().unwrap())
    }

    /// Receives the next complete client frame. `None` means the timeout elapsed with no
    /// complete frame; any protocol error or revocation ends the session.
    pub fn recv<T: DeserializeOwned + FrameBinding>(
        &mut self,
        timeout: Option<Duration>,
    ) -> Result<Option<T>> {
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            ensure!(self.shared.running.load(Ordering::Acquire), "link stopped");
            let remaining = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            let bytes = match self.socket.read(65_535, remaining) {
                Ok(bytes) => bytes,
                Err(error)
                    if error
                        .downcast_ref::<tokio::time::error::Elapsed>()
                        .is_some() =>
                {
                    return Ok(None)
                }

                Err(error) => return Err(error),
            };
            let frame = self.session.read_client::<T>(&bytes)?;
            ensure!(self.is_active()?, "device revoked");
            if let Some(frame) = frame {
                return Ok(Some(frame));
            }
        }
    }

    pub fn send<T: Serialize + FrameBinding>(&mut self, frame: &T) -> Result<()> {
        for bytes in self.session.write_host(frame)? {
            self.socket.write(&bytes)?;
        }

        Ok(())
    }

    pub fn frame_fits<T: Serialize>(&self, frame: &T) -> Result<bool> {
        self.session.frame_fits(frame)
    }
}

pub struct LinkServer {
    shared: Arc<Shared>,
    handler: Arc<dyn SessionHandler>,
    address: SocketAddr,
    accept: Option<JoinHandle<()>>,
    advertisement: Option<Box<dyn crate::discovery::Advertisement>>,
    relay: Option<JoinHandle<()>>,
}

impl LinkServer {
    /// Binds IPv4 loopback only; the simulator and local tools use this.
    pub fn bind_loopback<H: SessionHandler>(config: LinkConfig, handler: Arc<H>) -> Result<Self> {
        ensure!(
            config.bind.ip() == "127.0.0.1".parse::<std::net::IpAddr>()?,
            "link must bind IPv4 loopback"
        );
        Self::bind_local(config, handler, Vec::new())
    }

    /// Binds a local interface and accepts peers from local ranges plus `extra_ranges`.
    pub fn bind_local<H: SessionHandler>(
        mut config: LinkConfig,
        handler: Arc<H>,
        extra_ranges: Vec<net::Cidr>,
    ) -> Result<Self> {
        config.validate()?;
        let host = HostIdentity::load_or_create(&config.data_dir)?;
        let mut store = DeviceStore::open(&config.data_dir.join("link.db"), host.host_id())?;
        let listener = TcpListener::bind(config.bind)?;
        let address = listener.local_addr()?;
        store.begin_run()?;
        config.bind = address;
        let shared = Arc::new(Shared {
            config,
            host,
            store: Mutex::new(store),
            offer: Mutex::new(None),
            pending: Mutex::new(BTreeMap::new()),
            running: AtomicBool::new(true),
            extra_ranges,
            relay_address: Mutex::new(None),
            handshakes: AtomicUsize::new(0),
        });
        let state = shared.clone();
        let accept_handler: Arc<dyn SessionHandler> = handler.clone();
        let accept = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if !state.running.load(Ordering::Acquire) {
                    break;
                }

                if let Ok(stream) = stream {
                    if stream
                        .peer_addr()
                        .map(|peer| !net::is_allowed(peer.ip(), &state.extra_ranges))
                        .unwrap_or(true)
                    {
                        continue;
                    }

                    // Past the cap the stream is dropped here, which closes it.
                    let Some(slot) = state.handshake_slot() else {
                        continue;
                    };
                    let state = state.clone();
                    let handler = accept_handler.clone();
                    std::thread::spawn(move || {
                        let _ = serve(stream, slot, &state, handler.as_ref(), false);
                    });
                }
            }
        });

        Ok(Self {
            shared,
            handler,
            address,
            accept: Some(accept),
            advertisement: None,
            relay: None,
        })
    }

    pub fn host_id(&self) -> &HostId {
        self.shared.host.host_id()
    }

    pub fn public_key(&self) -> &[u8; 32] {
        self.shared.host.public_key()
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }

    pub fn config(&self) -> &LinkConfig {
        &self.shared.config
    }

    /// Local owner only: opens a 120-second, one-use pairing offer and returns its code.
    pub fn open_pairing(&self) -> Result<String> {
        // Offer only addresses this listener can actually be reached on.
        let bind = self.shared.config.bind.ip();
        let addresses = if bind.is_loopback() {
            vec!["127.0.0.1".to_string()]
        } else if bind.is_unspecified() {
            net::local_addresses()
        } else {
            vec![bind.to_string()]
        };
        let mut addresses = addresses;
        if let Some(relay) = self.shared.relay_address.lock().unwrap().as_ref() {
            addresses.truncate(7);
            addresses.push(format!("relay={relay}"));
        }

        let offer = PairingOffer::open(
            &self.shared.config,
            &self.shared.host,
            Instant::now(),
            &addresses,
        )?;
        let code = offer.code();
        *self.shared.offer.lock().unwrap() = Some(offer);

        Ok(code)
    }

    pub fn cancel_pairing(&self) {
        *self.shared.offer.lock().unwrap() = None;
    }

    pub fn pending_devices(&self) -> Vec<PendingDevice> {
        self.shared
            .pending
            .lock()
            .unwrap()
            .values()
            .map(|p| p.device.clone())
            .collect()
    }

    /// Local owner only: the affirmative decision that stores the device.
    pub fn confirm_pairing(&self, client_id: &str, approved: bool) -> Result<()> {
        let pending = self
            .shared
            .pending
            .lock()
            .unwrap()
            .get(client_id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("no pending device"))?;
        let mut answer = pending.answer.lock().unwrap();
        ensure!(answer.is_none(), "device already answered");
        *answer = Some(approved);
        pending.changed.notify_all();

        Ok(())
    }

    pub fn devices(&self) -> Result<Vec<DeviceRecord>> {
        self.shared.store.lock().unwrap().devices()
    }

    /// Local owner only. Active sessions of the device end at their next frame.
    pub fn revoke(&self, client_id: &str) -> Result<bool> {
        self.shared.store.lock().unwrap().revoke_client(client_id)
    }

    /// Keeps an outbound control connection to a relay so devices off this network can reach
    /// the host. Every relayed session still runs the same pairing and Noise handshake; the
    /// relay forwards encrypted bytes only. Reconnects while the server runs.
    pub fn attach_relay(&mut self, relay: SocketAddr) -> Result<()> {
        ensure!(self.relay.is_none(), "relay already attached");
        *self.shared.relay_address.lock().unwrap() = Some(relay.to_string());
        let shared = self.shared.clone();
        let handler = self.handler.clone();
        self.relay = Some(std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            while shared.running.load(Ordering::Acquire) {
                let Ok(mut control) = TcpStream::connect(relay) else {
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                };
                if control
                    .write_all(format!("HOST {}\n", shared.host.host_id()).as_bytes())
                    .is_err()
                {
                    continue;
                }

                let _ = control.set_read_timeout(Some(Duration::from_millis(500)));
                let mut reader = BufReader::new(control);
                let mut line = String::new();
                while shared.running.load(Ordering::Acquire) {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue
                        }

                        Err(_) => break,
                    }

                    let Some(token) = line.trim().strip_prefix("OPEN ") else {
                        continue;
                    };
                    let token = token.to_owned();
                    let Some(slot) = shared.handshake_slot() else {
                        continue;
                    };
                    let shared = shared.clone();
                    let handler = handler.clone();
                    std::thread::spawn(move || {
                        let Ok(mut data) = TcpStream::connect(relay) else {
                            return;
                        };
                        if data.write_all(format!("DATA {token}\n").as_bytes()).is_ok() {
                            let _ = serve(data, slot, &shared, handler.as_ref(), true);
                        }
                    });
                }

                if shared.running.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        }));

        Ok(())
    }

    pub fn relay_address(&self) -> Option<String> {
        self.shared.relay_address.lock().unwrap().clone()
    }

    pub fn start_discovery(&mut self, advertiser: &dyn crate::discovery::Advertiser) -> Result<()> {
        let record = crate::discovery::DiscoveryRecord::new(
            self.address,
            self.shared.config.protocol_major,
            self.public_key(),
        )?;
        self.advertisement = Some(advertiser.start(&record)?);

        Ok(())
    }
}

impl Drop for LinkServer {
    fn drop(&mut self) {
        self.advertisement.take();
        self.shared.running.store(false, Ordering::Release);
        for pending in self.shared.pending.lock().unwrap().values() {
            pending.changed.notify_all();
        }

        let _ = TcpStream::connect(self.address);
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }

        if let Some(handle) = self.relay.take() {
            let _ = handle.join();
        }
    }
}

fn serve(
    stream: TcpStream,
    slot: HandshakeSlot,
    shared: &Shared,
    handler: &dyn SessionHandler,
    relayed: bool,
) -> Result<()> {
    let (mut socket, pairing, via) =
        Socket::accept_routed(stream, shared.config.handshake_timeout)?;
    // A direct listener refuses relay paths; a relayed stream must name this host.
    match (&via, relayed) {
        (None, false) => {}
        (Some(id), true) if id == shared.host.host_id().as_str() => {}
        _ => anyhow::bail!("route does not match this host"),
    }

    let first = socket.read(4096, Some(shared.config.handshake_timeout))?;
    let (mut session, second, name) = if pairing {
        let pending = {
            let mut offer = shared.offer.lock().unwrap();
            PendingHandshake::pairing(
                &shared.config,
                &shared.host,
                offer
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("pairing closed"))?,
                &first,
                Instant::now(),
            )?
        };
        let id = pending.client_id().to_string();
        let name = pending.client_name().to_string();
        let confirmation = Arc::new(Confirmation {
            device: PendingDevice {
                client_id: id.clone(),
                name: name.clone(),
            },
            answer: Mutex::new(None),
            changed: Condvar::new(),
        });
        shared
            .pending
            .lock()
            .unwrap()
            .insert(id.clone(), confirmation.clone());
        let answer = confirmation.answer.lock().unwrap();
        let (answer, _) = confirmation
            .changed
            .wait_timeout_while(answer, shared.config.confirm_timeout, |a| {
                a.is_none() && shared.running.load(Ordering::Acquire)
            })
            .unwrap();
        let approved = *answer == Some(true);
        shared.pending.lock().unwrap().remove(&id);
        let (session, second) =
            pending.confirm(&shared.store.lock().unwrap(), approved, Instant::now())?;
        (session, second, name)
    } else {
        let (session, second) = PendingHandshake::session(
            &shared.config,
            &shared.host,
            &shared.store.lock().unwrap(),
            &first,
        )?;
        let name = shared
            .store
            .lock()
            .unwrap()
            .devices()?
            .into_iter()
            .find(|device| device.client_id == session.client_id())
            .map(|device| device.name)
            .unwrap_or_else(|| "paired".into());
        (session, second, name)
    };
    socket.write(&second)?;
    drop(slot);
    let peer = Peer {
        host_id: session.host_id().clone(),
        client_id: session.client_id().to_string(),
        name,
    };
    let mut link = Link {
        socket: &mut socket,
        session: &mut session,
        shared,
    };

    handler.serve(&peer, &mut link)
}

/// The device identity for a public key, as the owner sees it in device lists.
pub fn client_id_of(public_key: &[u8; 32]) -> String {
    noise::fingerprint(public_key)
}
