use super::*;
use crate::test_support::ScratchDir;
use std::io::Write;

fn header(key: &str) -> Header {
    Header {
        kind: PackKind::Day(4),
        format: BlockFormat::Bc7,
        tile: 8,
        gutter: 4,
        tile_levels: 2,
        ocean: [10, 30, 60, 255],
        key: key.to_owned(),
    }
}

/// A pack of two tiles and an ocean entry, with blobs of recognizable bytes.
fn write_small_pack(path: &Path) -> (Vec<Entry>, Vec<Vec<u8>>) {
    let head = header("the key");
    let blob = codec::blob_bytes(BlockFormat::Bc7, 16, 2);
    let keys = [(3, 0, 0, 0), (4, 2, 1, 0), (4, 2, 1, 1)];
    let start = header_len(&head.key, keys.len()) as u64;
    let mut blobs = Vec::new();
    let mut entries = Vec::new();
    for (i, (level, face, row, col)) in keys.into_iter().enumerate() {
        let ocean = i == 1;
        let bytes: Vec<u8> = if ocean {
            Vec::new()
        } else {
            (0..blob)
                .map(|b| u8::try_from((b + i * 17) % 251).unwrap())
                .collect()
        };
        entries.push(Entry {
            key: TileKey {
                level,
                face,
                row,
                col,
            },
            ocean,
            whole_face: false,
            offset: if ocean {
                0
            } else {
                start + blobs.iter().map(|b: &Vec<u8>| b.len() as u64).sum::<u64>()
            },
            length: u32::try_from(bytes.len()).unwrap(),
            crc32: crc32fast::hash(&bytes),
            hash: [u8::try_from(i).unwrap(); 32],
        });
        if !ocean {
            blobs.push(bytes);
        }
    }
    let mut file = File::create(path).unwrap();
    file.write_all(&encode_header(&head, &entries)).unwrap();
    for blob in &blobs {
        file.write_all(blob).unwrap();
    }
    (entries, blobs)
}

#[test]
fn a_pack_reads_back_what_was_written() {
    let dir = ScratchDir::new("tiles_pack_round_trip");
    let path = dir.join("p.pack");
    let (entries, blobs) = write_small_pack(&path);

    let pack = Pack::open(&path).expect("open");
    assert_eq!(pack.key(), "the key");
    assert_eq!(pack.kind(), PackKind::Day(4));
    assert_eq!(pack.ocean(), [10, 30, 60, 255]);
    assert_eq!((pack.layer(), pack.tile_levels()), (16, 2));
    assert_eq!(pack.entries(), entries.as_slice());
    let last = pack.find(entries[2].key).expect("found");
    assert_eq!(pack.read(last).expect("read"), blobs[1]);
    assert_eq!(
        pack.read(&entries[1]).expect("an ocean entry"),
        [] as [u8; 0]
    );
    assert!(
        pack.find(TileKey {
            level: 4,
            face: 2,
            row: 0,
            col: 0
        })
        .is_none()
    );
    let mips = pack.mips(last);
    assert_eq!(mips.iter().map(|m| m.size).collect::<Vec<_>>(), [16, 8]);
}

#[test]
fn a_damaged_blob_fails_its_checksum() {
    let dir = ScratchDir::new("tiles_pack_crc");
    let path = dir.join("p.pack");
    let (entries, _) = write_small_pack(&path);
    let mut bytes = std::fs::read(&path).unwrap();
    let at = usize::try_from(entries[2].offset).unwrap() + 5;
    bytes[at] ^= 0x40;
    std::fs::write(&path, bytes).unwrap();

    let pack = Pack::open(&path).expect("the index is intact");
    assert!(
        matches!(pack.read(&entries[2]), Err(PackError::Corrupt(key)) if key == entries[2].key)
    );
    assert!(pack.read(&entries[0]).is_ok(), "the other blob is fine");
}

#[test]
fn a_damaged_or_truncated_index_is_refused() {
    let dir = ScratchDir::new("tiles_pack_index");
    let path = dir.join("p.pack");
    let (entries, _) = write_small_pack(&path);
    let good = std::fs::read(&path).unwrap();

    let mut flipped = good.clone();
    flipped[FIXED_HEADER + 8 + 9] ^= 1;
    std::fs::write(&path, &flipped).unwrap();
    assert!(matches!(Pack::open(&path), Err(PackError::Invalid(_))));

    let end = usize::try_from(entries[2].offset).unwrap() + 3;
    std::fs::write(&path, &good[..end]).unwrap();
    assert!(
        matches!(Pack::open(&path), Err(PackError::Invalid(_))),
        "a blob past the end"
    );

    std::fs::write(&path, &good[..30]).unwrap();
    assert!(matches!(Pack::open(&path), Err(PackError::Io(_))));

    let mut other = good.clone();
    other[8] = 99;
    std::fs::write(&path, &other).unwrap();
    let Err(PackError::Invalid(why)) = Pack::open(&path) else {
        panic!("another format version must be refused");
    };
    assert!(why.contains("version 99"), "{why}");
}

/// The checksum covers the header too, so a contradiction written with a
/// valid checksum is caught by the checks behind it.
#[test]
fn an_index_that_contradicts_itself_is_refused() {
    let dir = ScratchDir::new("tiles_pack_order");
    let path = dir.join("p.pack");
    let head = header("k");
    let entry = |col, length| Entry {
        key: TileKey {
            level: 4,
            face: 0,
            row: 0,
            col,
        },
        ocean: length == 0,
        whole_face: false,
        offset: 0,
        length,
        crc32: 0,
        hash: [0; 32],
    };
    for (entries, why) in [
        (vec![entry(1, 0), entry(0, 0)], "out of order"),
        (vec![entry(1, 0), entry(1, 0)], "out of order"),
        (vec![entry(0, 7)], "its layout"),
    ] {
        std::fs::write(&path, encode_header(&head, &entries)).unwrap();
        let Err(PackError::Invalid(found)) = Pack::open(&path) else {
            panic!("{why} must be refused");
        };
        assert!(found.contains(why), "{found}");
    }
}

#[test]
fn a_header_with_sizes_the_format_cannot_hold_is_refused() {
    let dir = ScratchDir::new("tiles_pack_sizes");
    let path = dir.join("p.pack");
    for (tile, gutter, tile_levels) in [
        (0xFFFF_FFF0, 4, 2),
        (0, 4, 2),
        (65_536, 4, 2),
        (8, 0xFFFF_FFF0, 2),
        (8, 65_536, 2),
        (8, 4, 0),
        (8, 4, 6),
        (8, 4, 1_000_000),
        (8, 4, u32::MAX),
    ] {
        let head = Header {
            tile,
            gutter,
            tile_levels,
            ..header("k")
        };
        std::fs::write(&path, encode_header(&head, &[])).unwrap();
        assert!(
            matches!(Pack::open(&path), Err(PackError::Invalid(_))),
            "{tile} {gutter} {tile_levels}"
        );
    }
    let whole = Header {
        tile_levels: 5,
        ..header("k")
    };
    std::fs::write(&path, encode_header(&whole, &[])).unwrap();
    assert!(Pack::open(&path).is_ok(), "every mip of a layer is allowed");
}

#[test]
fn positional_reads_do_not_depend_on_each_other() {
    let dir = ScratchDir::new("tiles_pack_read_at");
    let path = dir.join("bytes");
    let bytes: Vec<u8> = (0..=255).collect();
    std::fs::write(&path, &bytes).unwrap();
    let file = File::open(&path).unwrap();

    let mut later = [0_u8; 4];
    read_exact_at(&file, &mut later, 200).unwrap();
    let mut earlier = [0_u8; 4];
    read_exact_at(&file, &mut earlier, 3).unwrap();
    assert_eq!((later, earlier), ([200, 201, 202, 203], [3, 4, 5, 6]));

    let mut past = [0_u8; 8];
    let err = read_exact_at(&file, &mut past, 252).expect_err("four bytes short");
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
}
