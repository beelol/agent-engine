//! The device side: pair once with a code, then reconnect with the pinned host key and a
//! counter the device persists and advances before every attempt.

use crate::carrier::Socket;
use agent_link_core::{
    ClientCredential, ClientHandshake, FrameBinding, HostId, LinkConfig, NoiseSession,
};
use anyhow::Result;
use serde::{de::DeserializeOwned, Serialize};
use std::{net::SocketAddr, time::Duration};

pub struct LinkClient {
    socket: Socket,
    session: NoiseSession,
}

impl LinkClient {
    pub fn pair(
        address: SocketAddr,
        config: &LinkConfig,
        credential: &ClientCredential,
        name: &str,
        counter: i64,
    ) -> Result<Self> {
        let (handshake, first) = credential.begin_pairing(config, name, counter)?;
        Self::handshake(address, config, handshake, &first, true)
    }

    pub fn connect(
        address: SocketAddr,
        config: &LinkConfig,
        credential: &ClientCredential,
        counter: i64,
    ) -> Result<Self> {
        let (handshake, first) = credential.begin_session(config, counter)?;
        Self::handshake(address, config, handshake, &first, false)
    }

    /// Pairs through a relay. The relay sees the host id in the path and encrypted bytes only.
    pub fn pair_via(
        relay: SocketAddr,
        config: &LinkConfig,
        credential: &ClientCredential,
        name: &str,
        counter: i64,
    ) -> Result<Self> {
        let (handshake, first) = credential.begin_pairing(config, name, counter)?;
        let socket = Socket::connect_via(
            relay,
            credential.host_id().as_str(),
            true,
            config.handshake_timeout,
        )?;

        Self::finish(socket, config, handshake, &first)
    }

    pub fn connect_via(
        relay: SocketAddr,
        config: &LinkConfig,
        credential: &ClientCredential,
        counter: i64,
    ) -> Result<Self> {
        let (handshake, first) = credential.begin_session(config, counter)?;
        let socket = Socket::connect_via(
            relay,
            credential.host_id().as_str(),
            false,
            config.handshake_timeout,
        )?;

        Self::finish(socket, config, handshake, &first)
    }

    fn handshake(
        address: SocketAddr,
        config: &LinkConfig,
        handshake: ClientHandshake,
        first: &[u8],
        pairing: bool,
    ) -> Result<Self> {
        let socket = Socket::connect(address, pairing, config.handshake_timeout)?;
        Self::finish(socket, config, handshake, first)
    }

    fn finish(
        mut socket: Socket,
        config: &LinkConfig,
        handshake: ClientHandshake,
        first: &[u8],
    ) -> Result<Self> {
        socket.write(first)?;
        let second = socket.read(
            4096,
            Some(config.confirm_timeout + config.handshake_timeout),
        )?;
        let session = handshake.finish(&second)?;

        Ok(Self { socket, session })
    }

    pub fn host_id(&self) -> &HostId {
        self.session.host_id()
    }

    pub fn client_id(&self) -> &str {
        self.session.client_id()
    }

    pub fn send<T: Serialize + FrameBinding>(&mut self, frame: &T) -> Result<()> {
        for bytes in self.session.write_client(frame)? {
            self.socket.write(&bytes)?;
        }

        Ok(())
    }

    /// Receives the next complete host frame, waiting at most `timeout` when given.
    pub fn recv<T: DeserializeOwned + FrameBinding>(
        &mut self,
        timeout: Option<Duration>,
    ) -> Result<T> {
        loop {
            let bytes = self.socket.read(65_535, timeout)?;
            if let Some(frame) = self.session.read_host::<T>(&bytes)? {
                return Ok(frame);
            }
        }
    }
}
