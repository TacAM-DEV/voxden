//! Joins a server and plays a tone, so one person can test what others hear.
//! Usage: cargo run -p voxden-core --example tone -- ADDRESS FINGERPRINT [PASSWORD] [NICK]

use std::{f32::consts::TAU, time::Duration};

use voxden_core::{
    capture::{Capture, Gate},
    identity::ClientIdentity,
    net::{connect, ConnectOptions},
};
use voxden_proto::FRAME;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(address), Some(fingerprint)) = (args.next(), args.next()) else {
        anyhow::bail!("usage: tone ADDRESS FINGERPRINT [PASSWORD] [NICK]");
    };
    let options = ConnectOptions {
        address,
        password: args.next().unwrap_or_default(),
        nick: args.next().unwrap_or_else(|| "Tone".into()),
        trusted: Some(fingerprint),
        identity: ClientIdentity::generate()?,
    };
    let (session, _room, mut events) = connect(&options).await?;
    let connection = tokio::spawn(async move { while events.recv().await.is_some() {} });

    let mut capture = Capture::new()?;
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    let mut frame = 0;
    while !connection.is_finished() {
        tick.tick().await;
        let samples: Vec<f32> = (0..FRAME)
            .map(|i| 0.1 * ((frame * FRAME + i) as f32 * 330.0 * TAU / 48_000.0).sin())
            .collect();
        // Three seconds on, one second off.
        let gate = Gate::PushToTalk {
            pressed: frame % 200 < 150,
        };
        capture.push(&samples, gate, false, |seq, opus| {
            session.send_voice(seq, opus)
        });
        frame += 1;
    }
    Ok(())
}
