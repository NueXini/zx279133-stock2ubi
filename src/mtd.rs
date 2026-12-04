//! Read-only MTD partition discovery for the stock ZX279133 system.
//!
//! The stock Skyworth kernel (4.19.136+) does not export a per-partition
//! `offset` sysfs attribute, so the SK-D840N vendor layout supplies physical
//! offsets for display. Backups read `/proc/mtd` sizes straight from the MTD
//! device, so a wrong or missing offset never changes the backed-up bytes.

use std::fs;
use std::io;
use std::path::PathBuf;

/// Vendor SPI-NAND layout of the Skyworth SK-D840N, copied from the factory
/// `mtdparts` environment variable: (label, physical offset, size).
///
/// Total is 256 MiB (`spi-nand0:262144k@0x0(whole)`).
const VENDOR_LAYOUT: &[(&str, u64, u64)] = &[
    ("boot", 0x000_0000, 0x020_0000),
    ("kernel0", 0x020_0000, 0x200_0000),
    ("kernel1", 0x220_0000, 0x200_0000),
    ("others", 0x420_0000, 0x060_0000),
    ("parameter tags", 0x480_0000, 0x040_0000),
    ("usercfg", 0x4c0_0000, 0x080_0000),
    ("middleware", 0x540_0000, 0x040_0000),
    ("wlan", 0x580_0000, 0x040_0000),
    ("phoneapp0", 0x5c0_0000, 0x020_0000),
    ("phoneapp1", 0x5e0_0000, 0x020_0000),
    ("osgi0", 0x600_0000, 0x1e0_0000),
    ("osgi1", 0x7e0_0000, 0x1e0_0000),
    ("plugin_data", 0x9c0_0000, 0x600_0000),
    ("awifi", 0xfc0_0000, 0x040_0000),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    pub index: u32,
    pub name: String,
    pub size: u64,
    pub erase_size: u64,
    pub offset: Option<u64>,
    pub path: PathBuf,
}

/// Parse one `/proc/mtd` line: `mtd0: 00200000 00020000 "boot"`. The label may
/// contain spaces (`"parameter tags"`).
fn parse_line(line: &str) -> Option<Partition> {
    let (device, rest) = line.split_once(':')?;
    let index: u32 = device.trim().strip_prefix("mtd")?.parse().ok()?;
    let mut fields = rest.split_whitespace();
    let size = u64::from_str_radix(fields.next()?, 16).ok()?;
    let erase_size = u64::from_str_radix(fields.next()?, 16).ok()?;
    let name = fields
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches('"')
        .to_string();
    Some(Partition {
        index,
        name,
        size,
        erase_size,
        offset: None,
        path: PathBuf::from(format!("/dev/mtd{index}")),
    })
}

/// Parse `/proc/mtd` (the first line is a header).
pub fn parse_proc_mtd(contents: &str) -> Vec<Partition> {
    let mut partitions: Vec<Partition> = contents.lines().skip(1).filter_map(parse_line).collect();
    partitions.sort_by_key(|partition| partition.index);
    partitions
}

/// Offset from the vendor table, but only when the reported size still matches
/// the recorded layout: a different partition table must not borrow these.
pub fn vendor_offset(name: &str, size: u64) -> Option<u64> {
    VENDOR_LAYOUT
        .iter()
        .find(|(label, _, length)| *label == name && *length == size)
        .map(|(_, offset, _)| *offset)
}

fn parse_number(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).ok()
    } else {
        text.parse().ok()
    }
}

fn read_sysfs_offset(index: u32) -> Option<u64> {
    let path = format!("/sys/class/mtd/mtd{index}/offset");
    fs::read_to_string(path)
        .ok()
        .and_then(|value| parse_number(&value))
        .or_else(|| (index == 0).then_some(0))
}

/// Prefer the MTD character device; some stock images only expose mtdblock.
fn device_path(index: u32) -> PathBuf {
    let character = PathBuf::from(format!("/dev/mtd{index}"));
    if character.exists() {
        return character;
    }
    let block = PathBuf::from(format!("/dev/mtdblock{index}"));
    if block.exists() {
        return block;
    }
    character
}

pub fn discover_partitions() -> io::Result<Vec<Partition>> {
    let contents = fs::read_to_string("/proc/mtd")?;
    let mut partitions = parse_proc_mtd(&contents);
    for partition in &mut partitions {
        let offset = read_sysfs_offset(partition.index)
            .or_else(|| vendor_offset(&partition.name, partition.size));
        partition.path = device_path(partition.index);
        partition.offset = offset;
    }
    Ok(partitions)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "dev:    size   erasesize  name\n\
mtd0: 00200000 00020000 \"boot\"\n\
mtd2: 02000000 00020000 \"kernel0\"\n\
mtd5: 00400000 00020000 \"parameter tags\"\n";

    const MALFORMED: &str = "dev: size erasesize name\n\
mtdX: 1 2 \"a\"\n\
mtd3: zz 00020000 \"b\"\n";

    #[test]
    fn parses_labels_and_geometry() {
        let partitions = parse_proc_mtd(SAMPLE);
        assert_eq!(partitions.len(), 3);
        assert_eq!(partitions[0].index, 0);
        assert_eq!(partitions[0].name, "boot");
        assert_eq!(partitions[0].size, 0x20_0000);
        assert_eq!(partitions[0].erase_size, 0x2_0000);
        assert_eq!(partitions[1].name, "kernel0");
        assert_eq!(partitions[2].name, "parameter tags");
        assert_eq!(partitions[2].path, PathBuf::from("/dev/mtd5"));
    }

    #[test]
    fn skips_malformed_lines() {
        assert!(parse_proc_mtd(MALFORMED).is_empty());
    }

    #[test]
    fn vendor_table_is_contiguous_and_covers_the_flash() {
        let mut cursor = 0u64;
        for (label, offset, size) in VENDOR_LAYOUT {
            assert_eq!(
                *offset, cursor,
                "{label} does not follow the previous partition"
            );
            assert_eq!(*offset % 0x2_0000, 0, "{label} is not eraseblock aligned");
            assert_eq!(
                *size % 0x2_0000,
                0,
                "{label} size is not eraseblock aligned"
            );
            cursor += *size;
        }
        assert_eq!(cursor, 0x1000_0000);
    }

    #[test]
    fn vendor_offset_requires_a_matching_size() {
        assert_eq!(vendor_offset("kernel0", 0x200_0000), Some(0x020_0000));
        assert_eq!(vendor_offset("kernel0", 0x100_0000), None);
        assert_eq!(vendor_offset("ubi", 0x200_0000), None);
        assert_eq!(vendor_offset("parameter tags", 0x40_0000), Some(0x480_0000));
    }
}
