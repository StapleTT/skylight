//! Speaks to TransportTests.swift with the library that the real host uses, and does what it is told.
//!
//! Prints its port and its certificate's fingerprint, then how each session ended.

use anyhow::{Context, Result};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use wtransport::{Connection, Endpoint, Identity, ServerConfig, VarInt};

#[tokio::main]
async fn main() -> Result<()> {
    let identity = Identity::self_signed(["localhost"])?;
    let fingerprint = identity.certificate_chain().as_slice()[0].hash();
    let config = ServerConfig::builder()
        .with_bind_address("127.0.0.1:0".parse()?)
        .with_identity(identity)
        .keep_alive_interval(Some(Duration::from_secs(3)))
        .build();
    let endpoint = Endpoint::server(config)?;
    let hash: String = fingerprint.as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
    println!("{} {hash}", endpoint.local_addr()?.port());
    // Nobody is left behind when the test dies.
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(120)).await;
        std::process::exit(1);
    });
    loop {
        let session = endpoint.accept().await;
        tokio::spawn(async move {
            let Ok(request) = session.await else { return };
            let path = request.path().to_owned();
            let result = async { serve(request.accept().await?).await }.await;
            println!("{path} ended: {}", result.map_or_else(|error| format!("{error:#}"), |()| "closed".into()));
        });
    }
}

async fn serve(connection: Connection) -> Result<()> {
    let (mut reply, lines) = connection.accept_bi().await?;
    let mut lines = BufReader::new(lines).lines();
    while let Some(line) = lines.next_line().await? {
        let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
        match word {
            "ping" => reply.write_all(format!("pong {rest}\n").as_bytes()).await?,
            // One stream for each message, like frames
            "many" => {
                for number in 0..rest.parse::<u32>()? {
                    send(&connection, &number.to_le_bytes()).await?;
                }
            }
            "large" => send(&connection, &vec![7; rest.parse()?]).await?,
            // A frame that was given up, then one that was not
            "reset" => {
                let mut stream = connection.open_uni().await?.await?;
                stream.write_all(&[1; 5000]).await?;
                tokio::time::sleep(Duration::from_millis(50)).await;
                stream.reset(VarInt::from_u32(0)).ok().context("cannot reset")?;
                send(&connection, b"whole").await?;
            }
            "bye" => {
                reply.write_all(b"bye now\n").await?;
                reply.finish().await?;
            }
            _ => reply.write_all(format!("heard {line}\n").as_bytes()).await?,
        }
    }
    Ok(())
}

async fn send(connection: &Connection, content: &[u8]) -> Result<()> {
    let mut stream = connection.open_uni().await?.await?;
    stream.write_all(content).await?;
    stream.finish().await.map_err(Into::into)
}
