use thiserror:: Error;
use tokio:: io:: { AsyncReadExt, AsyncWriteExt };
use tokio_serial:: { SerialPortBuilderExt, SerialStream };
use log:: debug;

#[derive(Error, Debug)]
pub enum TransportError {
    #[error("Failed to open serial port {0}: {1}")]
    Open(String, #[source] std:: io::Error),

    #[error("IO error: {0}")]
Io(#[from] std:: io:: Error),

    #[error("Invalid frame: checksum mismatch")]
InvalidFrame,
}

pub struct SerialTransport {
    port: SerialStream,
}

impl SerialTransport {
    pub async fn open(path: & str, baud: u32) -> Result < Self, TransportError > {
        let builder = tokio_serial::new(path, baud);
        let port = builder
            .flow_control(tokio_serial::FlowControl::None)
            .open_native_async()
            .map_err(| e | TransportError:: Open(path.to_string(), e.into())) ?;
        Ok(Self { port })
    }

    pub async fn read_frame(& mut self) -> Result < Vec<u8>, TransportError > {
        let mut header2 =[0u8; 2];
        self.port.read_exact(& mut header2).await ?;

        let payload_len = u16:: from_be_bytes(header2) as usize;
        let to_read = 1 + payload_len + 1;
        let mut remainder = vec![0u8; to_read];
        self.port.read_exact(& mut remainder).await ?;

        let mut frame = Vec:: with_capacity(2 + to_read);
    frame.extend_from_slice(& header2);
    frame.extend_from_slice(& remainder);

    let sum: u8 = frame.iter().take(frame.len() - 1).fold(0u8, | acc, b | acc.wrapping_add(* b));
    let expected = frame[frame.len() - 1];
    if sum != expected {
        return Err(TransportError:: InvalidFrame);
    }

    let ty = frame[2];
    let payload_len = u16:: from_be_bytes([frame[0], frame[1]]);
    debug!("Received frame: type={} len={}", ty, payload_len);

    Ok(frame)
}

    pub async fn write_frame(& mut self, frame: & [u8]) -> Result < (), TransportError > {
    let ty = frame[2];
    let payload_len = u16:: from_be_bytes([frame[0], frame[1]]);
    debug!("Sending frame: type={} len={}", ty, payload_len);

        self.port.write_all(frame).await ?;
    Ok(())
    }
}
