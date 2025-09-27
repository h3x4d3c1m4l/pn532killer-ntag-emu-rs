use crate::crc;
use crate::transport::{SerialTransport, TransportError};
use rand::Rng;
use thiserror::Error;
use bytes::{BufMut, BytesMut};
use log::debug;

#[derive(Error, Debug)]
pub enum EmulatorError {
    #[error("Transport error: {0}")]
    Transport(#[from] TransportError),

    #[error("Invalid or incomplete command frame")]
    Parse,

    #[error("Other error: {0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, EmulatorError>;

pub struct NtagConfig {
    pub url: String,
    pub baud: u32,
}

impl Default for NtagConfig {
    fn default() -> Self {
        Self {
            url: "https://example.org".to_string(),
            baud: 115200,
        }
    }
}

pub struct NtagEmulator {
    transport: SerialTransport,
    memory: Vec<u8>,
    config: NtagConfig,
}

/// Some constants (matching behavior from C)
const NTAG_CMD_READ: u8 = 0x30;
const NTAG_CMD_GET_VERSION: u8 = 0x60;

impl NtagEmulator {
    pub async fn new(port_path: &str, cfg: NtagConfig) -> Result<Self> {
        let transport = SerialTransport::open(port_path, cfg.baud).await?;

        let memory = vec![0u8; 540];

        let mut emu = Self { transport, memory, config: cfg };
        emu.write_ndef_into_memory()?;
        Ok(emu)
    }

    fn write_ndef_into_memory(&mut self) -> Result<()> {
        // Generate a random 7-byte UID.
        let mut rng = rand::rng();
        let mut uid = [0u8; 7];
        uid[0] = 0x04; // NXP manufacturer ID
        for i in 1..7 {
            uid[i] = rng.random();
        }

        // BCC according to ISO/14443 (based on NXP datasheet)
        let bcc0: u8 = uid[3] ^ uid[0] ^ uid[1] ^ uid[2]; // BCC0 = CT ^ SN0 ^ SN1 ^ SN2, with CT == SN3 (cascade tag / part of UID)
        let bcc1: u8 = uid[3] ^ uid[4] ^ uid[5] ^ uid[6]; // BCC1 = SN3 ^ SN4 ^ SN5 ^ SN6

        // Page 0 (byte 0..3): UID0..UID3
        // Page 1 (byte 4..7): UID4, UID5, UID6, BCC0
        self.memory[0..7].copy_from_slice(&uid[0..7]);
        self.memory[7] = bcc0;

        // Page 2 (byte 8): BCC1
        // Page 2 (byte 9): internal/reserved
        // Page 2 (byte 10..11): static lock bytes (default 0x00, 0x00)
        self.memory[8] = bcc1;
        self.memory[9] = 0x00;
        self.memory[10] = 0x00;
        self.memory[11] = 0x00;

        // Page 3 (bytes 12..15): Capability Container (CC)
        // Byte meanings: E1 (magic), 10 (version), 12 (size/8 = 0x12 -> 18 * 8 = 144 bytes user mem), 00 (read/write access)
        self.memory[12..16].copy_from_slice(&[0xE1, 0x10, 0x12, 0x00]);

        // Page >=4: NDEF
        let url = &self.config.url;
        let uri_bytes = url.as_bytes();

        let payload_len = 1 + uri_bytes.len();
        if payload_len > 255 {
            return Err(EmulatorError::Other("URL too long".into()));
        }

        let mut ndef = BytesMut::new();
        ndef.put_u8(0xD1);                       // MB|ME|SR|TNF=1 (Well Known)
        ndef.put_u8(0x01);                       // Type Length = 1 (U)
        ndef.put_u8(payload_len as u8);          // Payload length (SR used)
        ndef.put_u8(b'U');                       // Type = 'U'
        ndef.put_u8(0x00);                       // URI Identifier Code = 0x00 (no prefix)
        ndef.extend_from_slice(uri_bytes);

        let mut tlv = BytesMut::new();
        tlv.put_u8(0x03);                        // NDEF TLV
        tlv.put_u8(ndef.len() as u8);            // length
        tlv.extend_from_slice(&ndef);
        tlv.put_u8(0xFE);                        // Terminator TLV

        let start = 16;
        let tlv_bytes = tlv.freeze();
        if start + tlv_bytes.len() > self.memory.len() {
            return Err(EmulatorError::Other("Not enough memory".into()));
        }
        self.memory[start..start + tlv_bytes.len()].copy_from_slice(&tlv_bytes);

        Ok(())
    }

    pub async fn run(&mut self) -> Result<()> {
        loop {
            debug!("LOOP");
            let frame = self.transport.read_frame().await?;
            if frame.len() < 4 {
                return Err(EmulatorError::Parse);
            }
            let payload_len = u16::from_be_bytes([frame[0], frame[1]]) as usize;
            let ty = frame[2];
            let payload = &frame[3..3 + payload_len];

            debug!("Handling command type={} with {} bytes", ty, payload.len());
            let resp_payload = self.handle_command(payload)?;
            if resp_payload.is_some() {
                self.wrap_and_send_message(true, resp_payload.unwrap()).await?;
            }
        }
    }

    async fn wrap_and_send_message(&mut self, is_nfc_passthrough: bool, data: impl AsRef<[u8]>) -> Result<()> {
        let data_bytes = data.as_ref();
        let data_len = data_bytes.len();
        let mut out = Vec::with_capacity(3 + data_len + 1);
        out.push(((data_len >> 8) & 0xff) as u8);
        out.push((data_len & 0xff) as u8);
        out.push(match is_nfc_passthrough { true => 0x00, false => 0x80 });
        out.extend_from_slice(data_bytes);

        let sum: u8 = out.iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
        out.push(sum);

        self.transport.write_frame(&out).await?;
        debug!("Sent frame: {:02x?}", out);
        Ok(())
    }

    async fn receive_payload(&mut self) -> Result<Vec<u8>> {
        let frame = self.transport.read_frame().await?;
        debug!("Received frame: {:02x?}", frame);
        if frame.len() < 3 {
            return Err(EmulatorError::Parse);
        }
        let payload_len = u16::from_be_bytes([frame[0], frame[1]]) as usize;
        if frame.len() < 3 + payload_len {
            return Err(EmulatorError::Parse);
        }
        let payload = frame[3..3 + payload_len].to_vec();
        Ok(payload)

        // TODO: verify last byte, get type byte.
    }

    // Send a framed message (same format as above) and wait for a framed response.
    // Returns the response payload (not including the 2-byte length, type byte or checksum).
    async fn send_data_and_await_response(&mut self, is_nfc_passthrough: bool, data: impl AsRef<[u8]>) -> Result<Vec<u8>> {
        self.wrap_and_send_message(is_nfc_passthrough, data).await?;
        self.receive_payload().await
    }

    pub async fn get_firmware_version(&mut self) -> Result<Vec<u8>> {
        self.send_data_and_await_response(false, vec![0x01]).await
    }

    pub async fn get_hardware_version(&mut self) -> Result<Vec<u8>> {
        self.send_data_and_await_response(false, vec![0x03]).await
    }

    pub async fn get_auth_status(&mut self) -> Result<Vec<u8>> {
        self.send_data_and_await_response(false, vec![0x05]).await
    }

    pub async fn start_relay(&mut self) -> Result<Vec<u8>> {
        self.send_data_and_await_response(false, vec![0x11]).await
    }

    pub async fn stop_relay(&mut self) -> Result<Vec<u8>> {
        self.send_data_and_await_response(false, vec![0x13]).await
    }

    fn handle_command(&self, payload: &[u8]) -> Result<Option<Vec<u8>>> {
        if payload.is_empty() {
            return Err(EmulatorError::Parse);
        }

        // READ (0x30)
        match payload[0] {
            NTAG_CMD_READ => {
                let block = payload[1] as usize;
                debug!("Command: READ block {}", block);
                let offset = block * 4;
                if offset + 16 <= self.memory.len() {
                    let mut resp = self.memory[offset..offset + 16].to_vec();
                    let crc = crc::crc16_iso14443a(&resp);
                    resp.push(((crc >> 8) & 0xff) as u8);
                    resp.push((crc & 0xff) as u8);
                    debug!(" -> Responding with READ data ({} bytes)", resp.len());
                    Ok(Some(resp))
                } else {
                    Err(EmulatorError::Other(format!("Read out of range: block {}", block)))
                }
            },
            NTAG_CMD_GET_VERSION => {
                debug!("Command: GET_VERSION");
                let version = [0x00u8, 0x04, 0x04, 0x01, 0x01, 0x00, 0x0F, 0x03];
                let mut v = version.to_vec();
                let crc = crc::crc16_iso14443a(&v);
                v.push(((crc >> 8) & 0xff) as u8);
                v.push((crc & 0xff) as u8);
                debug!(" -> Responding with VERSION ({} bytes)", v.len());
                Ok(Some(v))
            },
            _ => {
                debug!("Command: Unknown [{:02x?}]", payload);
                Ok(None)
            }
        }
    }
}
