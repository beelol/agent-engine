//! One WebSocket per device session. `/pair` carries pairing message 1; `/session` carries a
//! reconnect. Every message is a binary Noise frame of at most 65,535 bytes.

use anyhow::{bail, ensure, Result};
use futures_util::{SinkExt, StreamExt};
use std::{net::SocketAddr, time::Duration};
use tokio::{net::TcpStream, runtime::Runtime};
use tokio_tungstenite::{
    accept_hdr_async_with_config, client_async_with_config,
    tungstenite::{handshake::server::Request, protocol::WebSocketConfig, Message},
    WebSocketStream,
};

pub struct Socket {
    runtime: Runtime,
    stream: WebSocketStream<TcpStream>,
    write_timeout: Duration,
}

fn runtime() -> Result<Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

fn limits() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(65_535))
        .max_frame_size(Some(65_535))
}

impl Socket {
    pub fn connect(address: SocketAddr, pairing: bool, timeout: Duration) -> Result<Self> {
        Self::connect_path(address, "", pairing, timeout)
    }

    /// Connects through a relay: the path is `/via/<host id>/pair|session`.
    pub fn connect_via(
        relay: SocketAddr,
        host_id: &str,
        pairing: bool,
        timeout: Duration,
    ) -> Result<Self> {
        Self::connect_path(relay, &format!("/via/{host_id}"), pairing, timeout)
    }

    fn connect_path(
        address: SocketAddr,
        prefix: &str,
        pairing: bool,
        timeout: Duration,
    ) -> Result<Self> {
        let runtime = runtime()?;
        let path = if pairing { "pair" } else { "session" };
        let stream = runtime.block_on(async {
            tokio::time::timeout(timeout, async {
                let tcp = TcpStream::connect(address).await?;
                let (stream, _) = client_async_with_config(
                    format!("ws://{address}{prefix}/{path}"),
                    tcp,
                    Some(limits()),
                )
                .await?;
                Ok::<_, anyhow::Error>(stream)
            })
            .await
        })??;

        Ok(Self {
            runtime,
            stream,
            write_timeout: timeout,
        })
    }

    /// Accepts `/pair` and `/session`, and the relayed form `/via/<host id>/pair|session`.
    /// Returns whether this is pairing and the host id a relayed request named.
    pub fn accept(tcp: std::net::TcpStream, timeout: Duration) -> Result<(Self, bool)> {
        let (socket, pairing, via) = Self::accept_routed(tcp, timeout)?;
        ensure!(via.is_none(), "relayed request on a direct listener");

        Ok((socket, pairing))
    }

    pub fn accept_routed(
        tcp: std::net::TcpStream,
        timeout: Duration,
    ) -> Result<(Self, bool, Option<String>)> {
        tcp.set_nonblocking(true)?;
        let runtime = runtime()?;
        let (stream, pairing, via) = runtime.block_on(async {
            let tcp = TcpStream::from_std(tcp)?;
            let mut pairing = false;
            let mut via: Option<String> = None;
            // tungstenite's handshake callback returns its HTTP error response by value.
            #[allow(clippy::result_large_err)]
            let callback = |request: &Request, response| {
                let path = request
                    .uri()
                    .path_and_query()
                    .map(|path| path.as_str())
                    .unwrap_or("");
                let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
                let route = match parts.as_slice() {
                    ["pair"] => Some(true),
                    ["session"] => Some(false),
                    ["via", id, last @ ("pair" | "session")] => {
                        via = Some((*id).to_owned());
                        Some(*last == "pair")
                    }
                    _ => None,
                };
                match route {
                    Some(true) => pairing = true,
                    Some(false) => {}
                    None => {
                        let mut error =
                            tokio_tungstenite::tungstenite::handshake::server::ErrorResponse::new(
                                Some("unknown link endpoint".into()),
                            );
                        *error.status_mut() =
                            tokio_tungstenite::tungstenite::http::StatusCode::BAD_REQUEST;
                        return Err(error);
                    }
                }

                Ok(response)
            };
            let stream = tokio::time::timeout(
                timeout,
                accept_hdr_async_with_config(tcp, callback, Some(limits())),
            )
            .await??;
            Ok::<_, anyhow::Error>((stream, pairing, via))
        })?;

        Ok((
            Self {
                runtime,
                stream,
                write_timeout: timeout,
            },
            pairing,
            via,
        ))
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= 65_535,
            "invalid Noise message length"
        );
        self.runtime.block_on(async {
            tokio::time::timeout(
                self.write_timeout,
                self.stream.send(Message::Binary(bytes.to_vec().into())),
            )
            .await??;
            Ok(())
        })
    }

    pub fn read(&mut self, max: usize, timeout: Option<Duration>) -> Result<Vec<u8>> {
        self.runtime.block_on(async {
            let read = async {
                loop {
                    match self
                        .stream
                        .next()
                        .await
                        .transpose()?
                        .ok_or_else(|| anyhow::anyhow!("link disconnected"))?
                    {
                        Message::Binary(bytes) => {
                            ensure!(
                                !bytes.is_empty() && bytes.len() <= max,
                                "invalid Noise message length"
                            );
                            return Ok(bytes.to_vec());
                        }
                        Message::Ping(_) => self.stream.flush().await?,
                        Message::Pong(_) => {}

                        _ => bail!("link requires binary Noise messages"),
                    }
                }
            };
            match timeout {
                Some(timeout) => tokio::time::timeout(timeout, read).await?,
                None => read.await,
            }
        })
    }
}
