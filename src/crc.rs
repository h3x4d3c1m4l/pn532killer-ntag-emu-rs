/// CRC-16 for ISO14443A as implemented in the original C code.
/// This matches the `crc16_A` function from the C sources.
pub fn crc16_iso14443a(data: &[u8]) -> u16 {
    let mut crc: u32 = 0x6363;
    for &mut_bt in data {
        let mut bt = mut_bt;
        bt ^= (crc & 0xff) as u8;
        bt ^= bt << 4;
        crc = (crc >> 8) ^ (((bt as u32) << 8) ^ ((bt as u32) << 3) ^ ((bt as u32) >> 4));
    }
    (((crc & 0xff) << 8) | ((crc >> 8) & 0xff)) as u16
}
