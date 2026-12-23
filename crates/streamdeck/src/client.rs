//! Connection to the running VoxDen client.

use std::time::Duration;

use anyhow::Result;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::{mpsc, watch},
};
use voxden_remote::{Endpoint, Request, State};

const RETRY_INTERVAL: Duration = Duration::from_secs(1);

/// Finds the client again whenever it is started. Ends with the plugin.
pub async fn run(
    state: watch::Sender<Option<State>>,
    mut requests: mpsc::UnboundedReceiver<Request>,
) {
    while !state.is_closed() {
        let _ = session(&state, &mut requests).await;
        state.send_if_modified(|s| s.take().is_some());
        tokio::time::sleep(RETRY_INTERVAL).await;
        // Keys that were pressed without a client must not act later.
        while requests.try_recv().is_ok() {}
    }
}

async fn session(
    state: &watch::Sender<Option<State>>,
    requests: &mut mpsc::UnboundedReceiver<Request>,
) -> Result<()> {
    let endpoint = Endpoint::load()?;
    let mut stream = TcpStream::connect(("127.0.0.1", endpoint.port)).await?;
    stream.set_nodelay(true)?;
    let (reader, mut writer) = stream.split();
    writer.write_all(&line(&endpoint.token)?).await?;
    let mut lines = BufReader::new(reader).lines();
    let mut look = tokio::time::interval(RETRY_INTERVAL);
    loop {
        tokio::select! {
            // A client that was started since listens elsewhere, and the end of the old one is
            // not always seen: on Windows, one updated by 0.13.2 or older holds the connection open.
            _ = look.tick() => match Endpoint::load() {
                Ok(now) if now != endpoint => return Ok(()),
                _ => {}
            },
            text = lines.next_line() => match text? {
                Some(text) => {
                    state.send_replace(Some(serde_json::from_str(&text)?));
                }
                None => return Ok(()),
            },
            request = requests.recv() => match request {
                Some(request) => writer.write_all(&line(&request)?).await?,
                None => return Ok(()),
            },
        }
    }
}

fn line(value: &impl serde::Serialize) -> Result<Vec<u8>> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    Ok(line)
}
