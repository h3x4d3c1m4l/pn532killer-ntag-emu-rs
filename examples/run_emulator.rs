use pn532killer_ntag_emu_rs::{NtagEmulator, NtagConfig};
use tokio::signal;
use log::info;

#[tokio::main(flavor = "multi_thread")]
async fn main() -> anyhow::Result<()> {
    env_logger::init();

    let port = std::env::args().nth(1).unwrap_or("/dev/ttyUSB0".to_string());
    let cfg = NtagConfig {
        url: "https://github.com/NFC-funs/PN532Killer-14443A-UART-TT".into(),
        baud: 3000000,
    };

    info!("Opening {} @ {} baud", port, cfg.baud);
    let mut emu = NtagEmulator::new(&port, cfg).await?;
    info!("Emulator running. Ctrl-C to exit.");

    let task = tokio::spawn(async move {
        emu.start_relay().await.unwrap();
        if let Err(e) = emu.run().await {
            eprintln!("Emulator error: {e:?}");
        }
    });

    signal::ctrl_c().await?;
    info!("Stopping emulator...");
    task.abort();
    Ok(())
}
