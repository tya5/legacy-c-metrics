//! The sections of a linked ELF image (ADR-079). Only the ELF header, the section
//! headers and the section name table are read; the field layout is that of the
//! generic ABI (ELF Header, Sections, String Table).

use std::io::{self, Read, Seek, SeekFrom};

const ET_EXEC: u32 = 2;
const ET_DYN: u32 = 3;
const SHT_NULL: u32 = 0;
const SHT_STRTAB: u32 = 3;
const SHT_NOBITS: u32 = 8;
const SHF_WRITE: u64 = 0x1;
const SHF_ALLOC: u64 = 0x2;
const SHF_EXECINSTR: u64 = 0x4;
const SHN_UNDEF: u32 = 0;
const SHN_XINDEX: u32 = 0xffff;

/// Where a section is placed, told from its type and flags, never from its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionClass {
    /// Code and read-only data.
    Text,
    /// Writable data that the file holds.
    Data,
    /// Data that the file does not hold (`SHT_NOBITS`).
    Bss,
}

/// A section that occupies memory (`SHF_ALLOC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageSection {
    /// Empty when the file has no section name table.
    pub name: String,
    pub size: u64,
    pub class: SectionClass,
}

/// The file could not be read, or it is not a linked ELF image with section
/// headers that lie within it.
#[derive(Debug)]
pub enum ElfError {
    Io(io::Error),
    Invalid(String),
}

impl From<io::Error> for ElfError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

fn invalid(message: impl Into<String>) -> ElfError {
    ElfError::Invalid(message.into())
}

/// The class and byte order of a file, which decide the layout of its fields.
#[derive(Clone, Copy)]
struct Layout {
    wide: bool,
    big: bool,
}

impl Layout {
    fn header_size(self) -> usize {
        if self.wide { 64 } else { 52 }
    }

    fn section_header_size(self) -> u64 {
        if self.wide { 64 } else { 40 }
    }

    /// The bytes of a field, most significant first.
    fn number(self, bytes: &[u8], at: usize, width: usize) -> u64 {
        let field = &bytes[at..at + width];
        let add = |value: u64, byte: &u8| value << 8 | u64::from(*byte);
        if self.big {
            field.iter().fold(0, add)
        } else {
            field.iter().rev().fold(0, add)
        }
    }

    fn half(self, bytes: &[u8], at: usize) -> u32 {
        self.number(bytes, at, 2) as u32
    }

    fn word(self, bytes: &[u8], at: usize) -> u32 {
        self.number(bytes, at, 4) as u32
    }

    /// An address, offset or size: 4 bytes in ELF32, 8 in ELF64.
    fn wide(self, bytes: &[u8], at: usize) -> u64 {
        self.number(bytes, at, if self.wide { 8 } else { 4 })
    }
}

struct SectionHeader {
    name: u32,
    kind: u32,
    flags: u64,
    offset: u64,
    size: u64,
    link: u32,
}

impl SectionHeader {
    fn read(reader: &mut impl Read, layout: Layout) -> Result<Self, ElfError> {
        let mut bytes = [0; 64];
        let bytes = &mut bytes[..layout.section_header_size() as usize];
        reader.read_exact(bytes)?;
        // sh_name, sh_type, sh_flags, sh_addr, sh_offset, sh_size, sh_link.
        let (flags, offset, size, link) = if layout.wide {
            (8, 24, 32, 40)
        } else {
            (8, 16, 20, 24)
        };
        Ok(Self {
            name: layout.word(bytes, 0),
            kind: layout.word(bytes, 4),
            flags: layout.wide(bytes, flags),
            offset: layout.wide(bytes, offset),
            size: layout.wide(bytes, size),
            link: layout.word(bytes, link),
        })
    }

    fn class(&self) -> SectionClass {
        if self.kind == SHT_NOBITS {
            SectionClass::Bss
        } else if self.flags & SHF_EXECINSTR != 0 || self.flags & SHF_WRITE == 0 {
            SectionClass::Text
        } else {
            SectionClass::Data
        }
    }

    /// The section's content lies within a file of `length` bytes.
    fn within(&self, length: u64) -> bool {
        self.offset
            .checked_add(self.size)
            .is_some_and(|end| end <= length)
    }
}

/// The sections of the ELF file `file` of `length` bytes that occupy memory, in
/// the file's order.
pub fn image_sections(
    file: &mut (impl Read + Seek),
    length: u64,
) -> Result<Vec<ImageSection>, ElfError> {
    let mut header = [0; 64];
    let read = header
        .len()
        .min(usize::try_from(length).unwrap_or(usize::MAX));
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut header[..read])?;
    if read < 16 || header[..4] != *b"\x7fELF" {
        return Err(invalid("is not an ELF file"));
    }
    let wide = match header[4] {
        1 => false,
        2 => true,
        other => return Err(invalid(format!("has the unknown ELF class {other}"))),
    };
    let big = match header[5] {
        1 => false,
        2 => true,
        other => return Err(invalid(format!("has the unknown ELF byte order {other}"))),
    };
    if header[6] != 1 {
        return Err(invalid(format!(
            "has the unknown ELF version {}",
            header[6]
        )));
    }
    let layout = Layout { wide, big };
    if read < layout.header_size() {
        return Err(invalid("ends within the ELF header"));
    }
    // An object file not yet linked has no section for its common symbols.
    let kind = layout.half(&header, 16);
    if kind != ET_EXEC && kind != ET_DYN {
        return Err(invalid(format!(
            "is not a linked image: its ELF type is {kind}, not ET_EXEC or ET_DYN"
        )));
    }
    // e_shoff, e_shentsize, e_shnum, e_shstrndx.
    let (table_at, entry_at, count_at, names_at) = if wide {
        (40, 58, 60, 62)
    } else {
        (32, 46, 48, 50)
    };
    let table = layout.wide(&header, table_at);
    if table == 0 {
        return Err(invalid("has no section header table"));
    }
    let entry = u64::from(layout.half(&header, entry_at));
    if entry != layout.section_header_size() {
        return Err(invalid(format!("has section headers of {entry} bytes")));
    }
    let outside = || invalid("has a section header table that does not lie within the file");
    let header_at = |index: u64| {
        index
            .checked_mul(entry)
            .and_then(|offset| table.checked_add(offset))
            .filter(|at| at.checked_add(entry).is_some_and(|end| end <= length))
            .ok_or_else(outside)
    };
    file.seek(SeekFrom::Start(header_at(0)?))?;
    let first = SectionHeader::read(file, layout)?;
    // With 0xff00 sections or more, the first section header holds the count and
    // the index of the name table.
    let count = match u64::from(layout.half(&header, count_at)) {
        0 => first.size,
        count => count,
    };
    if count == 0 {
        return Err(invalid("has no section headers"));
    }
    // The last header lies within the file, so all of them do.
    header_at(count - 1)?;
    let names_index = match layout.half(&header, names_at) {
        SHN_XINDEX => first.link,
        index => index,
    };
    let names = if names_index == SHN_UNDEF {
        None
    } else {
        if u64::from(names_index) >= count {
            return Err(invalid("names a section name table that is not a section"));
        }
        file.seek(SeekFrom::Start(header_at(u64::from(names_index))?))?;
        let table = SectionHeader::read(file, layout)?;
        if table.kind != SHT_STRTAB {
            return Err(invalid(
                "has a section name table that is not a string table",
            ));
        }
        if !table.within(length) {
            return Err(invalid(
                "has a section name table that does not lie within the file",
            ));
        }
        let size = usize::try_from(table.size)
            .map_err(|_| invalid("has a section name table too large to read"))?;
        let mut names = vec![0; size];
        file.seek(SeekFrom::Start(table.offset))?;
        file.read_exact(&mut names)?;
        Some(names)
    };
    let mut reader = io::BufReader::new(file);
    reader.seek(SeekFrom::Start(table))?;
    let mut sections = Vec::new();
    for index in 0..count {
        let section = SectionHeader::read(&mut reader, layout)?;
        if section.kind == SHT_NULL || section.flags & SHF_ALLOC == 0 {
            continue;
        }
        if section.kind != SHT_NOBITS && !section.within(length) {
            return Err(invalid(format!(
                "has a section {index} that does not lie within the file"
            )));
        }
        let name = match &names {
            None => String::new(),
            Some(names) => name_at(names, section.name).ok_or_else(|| {
                invalid(format!(
                    "has a section {index} whose name is outside the name table"
                ))
            })?,
        };
        sections.push(ImageSection {
            name,
            size: section.size,
            class: section.class(),
        });
    }
    Ok(sections)
}

/// The null-terminated string at `at` of a string table.
fn name_at(names: &[u8], at: u32) -> Option<String> {
    let rest = names.get(usize::try_from(at).ok()?..)?;
    let end = rest.iter().position(|&byte| byte == 0)?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const PROGBITS: u32 = 1;

    /// A section of a built file: its name, type, flags and size. Its content, if
    /// it has one, is zeros.
    struct Built {
        name: &'static str,
        kind: u32,
        flags: u64,
        size: u64,
    }

    fn built(name: &'static str, kind: u32, flags: u64, size: u64) -> Built {
        Built {
            name,
            kind,
            flags,
            size,
        }
    }

    fn put(bytes: &mut [u8], layout: Layout, at: usize, width: usize, value: u64) {
        for index in 0..width {
            let shift = 8 * if layout.big { width - 1 - index } else { index };
            bytes[at + index] = (value >> shift) as u8;
        }
    }

    /// An ELF file laid out as: header, section contents, name table, section
    /// headers. The sections are 0 (null), `sections`, then `.shstrtab`.
    /// `extended` writes the count and the name table's index in section 0.
    fn elf(layout: Layout, sections: &[Built], extended: bool) -> Vec<u8> {
        let width = if layout.wide { 8 } else { 4 };
        let entry = layout.section_header_size() as usize;
        let mut file = vec![0; layout.header_size()];
        file[..4].copy_from_slice(b"\x7fELF");
        file[4] = if layout.wide { 2 } else { 1 };
        file[5] = if layout.big { 2 } else { 1 };
        file[6] = 1;
        put(&mut file, layout, 16, 2, u64::from(ET_EXEC));
        let mut names = vec![0];
        // (name, type, flags, offset, size, link)
        let mut headers = vec![(0, 0, 0, 0, 0, 0)];
        for section in sections {
            let name = names.len() as u64;
            names.extend_from_slice(section.name.as_bytes());
            names.push(0);
            let offset = file.len() as u64;
            if section.kind != SHT_NOBITS {
                file.resize(file.len() + section.size as usize, 0);
            }
            headers.push((name, section.kind, section.flags, offset, section.size, 0));
        }
        let name = names.len() as u64;
        names.extend_from_slice(b".shstrtab\0");
        headers.push((
            name,
            SHT_STRTAB,
            0,
            file.len() as u64,
            names.len() as u64,
            0,
        ));
        file.extend_from_slice(&names);
        let table = file.len();
        let count = headers.len() as u64;
        if extended {
            headers[0].4 = count;
            headers[0].5 = count - 1;
        }
        let (flags_at, offset_at, size_at, link_at) = if layout.wide {
            (8, 24, 32, 40)
        } else {
            (8, 16, 20, 24)
        };
        for &(name, kind, flags, offset, size, link) in &headers {
            let mut header = vec![0; entry];
            put(&mut header, layout, 0, 4, name);
            put(&mut header, layout, 4, 4, u64::from(kind));
            put(&mut header, layout, flags_at, width, flags);
            put(&mut header, layout, offset_at, width, offset);
            put(&mut header, layout, size_at, width, size);
            put(&mut header, layout, link_at, 4, link);
            file.extend(header);
        }
        let (table_at, entry_at, count_at, names_at) = if layout.wide {
            (40, 58, 60, 62)
        } else {
            (32, 46, 48, 50)
        };
        put(&mut file, layout, table_at, width, table as u64);
        put(&mut file, layout, entry_at, 2, entry as u64);
        let (count_field, names_field) = if extended {
            (0, u64::from(SHN_XINDEX))
        } else {
            (count, count - 1)
        };
        put(&mut file, layout, count_at, 2, count_field);
        put(&mut file, layout, names_at, 2, names_field);
        file
    }

    const LAYOUTS: [Layout; 4] = [
        Layout {
            wide: false,
            big: false,
        },
        Layout {
            wide: false,
            big: true,
        },
        Layout {
            wide: true,
            big: false,
        },
        Layout {
            wide: true,
            big: true,
        },
    ];

    fn read(file: &[u8]) -> Result<Vec<ImageSection>, ElfError> {
        image_sections(&mut Cursor::new(file), file.len() as u64)
    }

    fn told(file: &[u8]) -> Vec<(String, u64, SectionClass)> {
        read(file)
            .expect("an ELF file")
            .into_iter()
            .map(|section| (section.name, section.size, section.class))
            .collect()
    }

    /// The types and flags disagree with the names on purpose: the class is told
    /// from the former.
    fn sections() -> Vec<Built> {
        vec![
            built(".text", PROGBITS, SHF_ALLOC | SHF_EXECINSTR, 16),
            built(".data", PROGBITS, SHF_ALLOC, 3),
            built(".rodata", PROGBITS, SHF_ALLOC | SHF_WRITE, 5),
            built(".bss", PROGBITS, SHF_ALLOC | SHF_WRITE, 2),
            built(".text.zeroed", SHT_NOBITS, SHF_ALLOC | SHF_WRITE, 1000),
            built(
                "ramcode",
                PROGBITS,
                SHF_ALLOC | SHF_WRITE | SHF_EXECINSTR,
                7,
            ),
            built(".debug_info", PROGBITS, 0, 9),
        ]
    }

    fn expected() -> Vec<(String, u64, SectionClass)> {
        use SectionClass::{Bss, Data, Text};
        [
            (".text", 16, Text),
            (".data", 3, Text),
            (".rodata", 5, Data),
            (".bss", 2, Data),
            (".text.zeroed", 1000, Bss),
            ("ramcode", 7, Text),
        ]
        .into_iter()
        .map(|(name, size, class)| (name.to_owned(), size, class))
        .collect()
    }

    /// ADR-079: both classes, both byte orders, and the extended numbering.
    #[test]
    fn the_allocated_sections_of_every_layout() {
        for layout in LAYOUTS {
            for extended in [false, true] {
                let file = elf(layout, &sections(), extended);
                assert_eq!(
                    told(&file),
                    expected(),
                    "wide {} big {} extended {extended}",
                    layout.wide,
                    layout.big
                );
            }
        }
    }

    #[test]
    fn a_file_without_a_name_table_has_unnamed_sections() {
        let layout = LAYOUTS[2];
        let mut file = elf(layout, &sections(), false);
        put(&mut file, layout, 62, 2, u64::from(SHN_UNDEF));
        let unnamed: Vec<_> = expected()
            .into_iter()
            .map(|(_, size, class)| (String::new(), size, class))
            .collect();
        assert_eq!(told(&file), unnamed);
    }

    fn refused(file: &[u8]) -> String {
        match read(file) {
            Err(ElfError::Invalid(message)) => message,
            other => panic!("not refused: {other:?}"),
        }
    }

    /// ADR-079: other formats, and files that end too early.
    #[test]
    fn what_is_not_elf_is_refused() {
        for file in [
            &b""[..],
            b"\x7fELF",
            b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff\0\0",
            b"\xcf\xfa\xed\xfe\x0c\0\0\x01\0\0\0\0\x02\0\0\0",
            b":10010000214601360121470136007EFE09D2190140\n",
            b"!<arch>\nlibfoo.o/      0           0     0",
        ] {
            assert_eq!(refused(file), "is not an ELF file", "{file:?}");
        }
        let layout = LAYOUTS[0];
        let whole = elf(layout, &sections(), false);
        assert_eq!(refused(&whole[..20]), "ends within the ELF header");
        assert!(refused(&whole[..whole.len() - 1]).contains("section header table"));
    }

    /// ADR-079: only linked images are read.
    #[test]
    fn only_executables_and_shared_objects_are_read() {
        for layout in LAYOUTS {
            let mut file = elf(layout, &sections(), false);
            put(&mut file, layout, 16, 2, u64::from(ET_DYN));
            assert_eq!(told(&file), expected());
            // ET_NONE, ET_REL and ET_CORE.
            for kind in [0, 1, 4] {
                put(&mut file, layout, 16, 2, kind);
                assert!(refused(&file).contains("not a linked image"), "{kind}");
            }
        }
    }

    /// ADR-079: offsets and sizes that leave the file, including those whose sum
    /// does not fit a number.
    #[test]
    fn a_broken_header_is_refused() {
        for layout in LAYOUTS {
            let whole = elf(layout, &sections(), false);
            let width = if layout.wide { 8 } else { 4 };
            let entry = layout.section_header_size() as usize;
            let (table_at, entry_at, count_at, names_at, offset_at, size_at) = if layout.wide {
                (40, 58, 60, 62, 24, 32)
            } else {
                (32, 46, 48, 50, 16, 20)
            };
            let table = whole.len() - 9 * entry;
            let max = u64::MAX >> (64 - 8 * width);
            // (where, width, value, what the message says)
            for (at, width, value, says) in [
                (4, 1, 3, "class"),
                (5, 1, 0, "byte order"),
                (6, 1, 2, "version"),
                (table_at, width, 0, "no section header table"),
                (table_at, width, max, "section header table"),
                (table_at, width, whole.len() as u64, "section header table"),
                (entry_at, 2, 8, "8 bytes"),
                (count_at, 2, 10, "section header table"),
                (names_at, 2, 9, "not a section"),
                (names_at, 2, 1, "not a string table"),
                // .text: its size leaves the file; its offset and size overflow.
                (
                    table + entry + size_at,
                    width,
                    whole.len() as u64,
                    "section 1",
                ),
                (table + entry + offset_at, width, max, "section 1"),
                (table + entry + size_at, width, max, "section 1"),
                // The name table: outside the file.
                (table + 8 * entry + offset_at, width, max, "name table"),
                // .text's name: past the name table.
                (table + entry, 4, 0xffff, "outside the name table"),
            ] {
                let mut file = whole.clone();
                put(&mut file, layout, at, width, value);
                let message = refused(&file);
                assert!(message.contains(says), "{at} {value}: {message}");
            }
        }
    }

    /// ADR-079: an extended count that claims more headers than any file holds.
    #[test]
    fn an_extended_count_that_overflows_is_refused() {
        let layout = LAYOUTS[2];
        let mut file = elf(layout, &sections(), true);
        let table = file.len() - 9 * 64;
        put(&mut file, layout, table + 32, 8, u64::MAX);
        assert!(refused(&file).contains("section header table"));
        put(&mut file, layout, table + 32, 8, 0);
        assert_eq!(refused(&file), "has no section headers");
    }
}
