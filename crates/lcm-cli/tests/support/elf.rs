//! ELF files built byte by byte for the tests of the linked artifacts (ADR-079).

pub(super) const PROGBITS: u32 = 1;
pub(super) const NOBITS: u32 = 8;
pub(super) const WRITE: u64 = 1;
pub(super) const ALLOC: u64 = 2;
pub(super) const EXEC: u64 = 4;

/// A 64-bit little-endian ELF file of the type `kind` (2 is an executable) with the
/// sections (name, type, flags, size), then its name table and section headers.
pub(super) fn elf(kind: u16, sections: &[(&str, u32, u64, u64)]) -> Vec<u8> {
    let mut file = vec![0u8; 64];
    file[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    file[16..18].copy_from_slice(&kind.to_le_bytes());
    let mut names = vec![0u8];
    let mut headers = vec![[0u8; 64]];
    let header = |name: usize, kind: u32, flags: u64, offset: usize, size: u64| {
        let mut header = [0u8; 64];
        header[..4].copy_from_slice(&u32::try_from(name).unwrap().to_le_bytes());
        header[4..8].copy_from_slice(&kind.to_le_bytes());
        header[8..16].copy_from_slice(&flags.to_le_bytes());
        header[24..32].copy_from_slice(&(offset as u64).to_le_bytes());
        header[32..40].copy_from_slice(&size.to_le_bytes());
        header
    };
    for &(name, kind, flags, size) in sections {
        headers.push(header(names.len(), kind, flags, file.len(), size));
        names.extend_from_slice(name.as_bytes());
        names.push(0);
        if kind != NOBITS {
            file.resize(file.len() + usize::try_from(size).unwrap(), 0);
        }
    }
    // The name table is its own unnamed section of type SHT_STRTAB.
    headers.push(header(0, 3, 0, file.len(), names.len() as u64));
    file.extend_from_slice(&names);
    let table = file.len() as u64;
    for header in &headers {
        file.extend_from_slice(header);
    }
    let count = u16::try_from(headers.len()).unwrap();
    file[40..48].copy_from_slice(&table.to_le_bytes());
    file[58..60].copy_from_slice(&64u16.to_le_bytes());
    file[60..62].copy_from_slice(&count.to_le_bytes());
    file[62..64].copy_from_slice(&(count - 1).to_le_bytes());
    file
}
