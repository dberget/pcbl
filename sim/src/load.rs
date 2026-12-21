// SPDX-License-Identifier: Apache-2.0
//! Firmware from an ELF file or Intel HEX.

pub struct Image {
    pub flash: Vec<u8>,
    pub eeprom: Vec<u8>,
}
pub const FLASH: usize = 16384;

pub fn read(bytes: &[u8]) -> Result<Image, String> {
    let mut chunks = if bytes.starts_with(b"\x7fELF") {
        elf(bytes).ok_or("this ELF file is damaged or not for an AVR chip")?
    } else {
        hex(std::str::from_utf8(bytes).map_err(|_| "neither an ELF file nor Intel HEX")?)?
    };
    chunks.retain(|c| !c.1.is_empty());
    let mut i = Image {
        flash: vec![0xff; FLASH],
        eeprom: vec![],
    };
    for (at, data) in chunks {
        let (to, at) = match at {
            0..=0xffff => (&mut i.flash, at as usize),
            0x810000..=0x8100ff => {
                i.eeprom.resize(256, 0xff);
                (&mut i.eeprom, at as usize - 0x810000)
            }
            // Fuses, lock bits and the signature.
            0x820000.. => continue,
            _ => return Err(format!("firmware has data at {at:#x}, outside the flash")),
        };
        let end = at + data.len();
        if end > to.len() {
            return Err(format!(
                "firmware needs {end} bytes, but an ATtiny1614 has {}",
                to.len()
            ));
        }
        to[at..end].copy_from_slice(&data)
    }
    if i.flash.iter().all(|&b| b == 0xff) {
        return Err("the firmware is empty".into());
    }
    Ok(i)
}

type Chunks = Vec<(u32, Vec<u8>)>;
fn elf(b: &[u8]) -> Option<Chunks> {
    let half = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let word = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    // 32 bits, little-endian, AVR.
    if b.get(4..6)? != [1, 1] || half(18)? != 83 {
        return None;
    }
    let (table, size, n) = (word(28)? as usize, half(42)? as usize, half(44)? as usize);
    let mut v = vec![];
    for k in 0..n {
        let p = table + k * size;
        if word(p)? == 1 {
            let (from, len) = (word(p + 4)? as usize, word(p + 16)? as usize);
            v.push((word(p + 12)?, b.get(from..from.checked_add(len)?)?.to_vec()))
        }
    }
    Some(v)
}
fn hex(text: &str) -> Result<Chunks, String> {
    let mut v = vec![];
    let mut base = 0u32;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let bad = || format!("line {} is not Intel HEX", n + 1);
        let digits = line
            .strip_prefix(':')
            .filter(|d| d.is_ascii())
            .ok_or_else(bad)?;
        let b = (0..digits.len() / 2)
            .map(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).map_err(|_| bad()))
            .collect::<Result<Vec<_>, _>>()?;
        if b.len() < 5 || b.len() != usize::from(b[0]) + 5 {
            return Err(bad());
        }
        if b.iter().fold(0u8, |s, x| s.wrapping_add(*x)) != 0 {
            return Err(format!("line {} has a wrong checksum", n + 1));
        }
        let data = &b[4..b.len() - 1];
        let pair = |d: &[u8]| d.iter().fold(0u32, |s, x| s << 8 | u32::from(*x));
        match b[3] {
            0 => v.push((base + pair(&b[1..3]), data.to_vec())),
            1 => break,
            2 => base = pair(data) << 4,
            4 => base = pair(data) << 16,
            _ => {}
        }
    }
    Ok(v)
}
