//! Fabricated inventories, which is how everything downstream is tested.

use super::{FileInfo, ImageInventory, Inventory, ParentFacts};
use crate::provider::target::Image;
use crate::store::manifest::{ImageRecord, Manifest, ParentRecord};
use crate::util::SECS_PER_DAY;

/// The build time every fixture uses, so ages are easy to reason about.
pub const BUILT: u64 = 1_000 * SECS_PER_DAY;
pub const TEMPLATE: &str = "crc32:aaaa1111";
/// What the parent's manifest records for the disk a layer backs onto.
pub const PARENT_CHECKSUM: &str = "crc32:12345678";

pub fn manifest(image: Image, file: &str, bytes: u64) -> Manifest {
    Manifest::new(
        image,
        TEMPLATE.to_owned(),
        BUILT,
        "source.iso".to_owned(),
        "packer 1.16.0".to_owned(),
        vec![ImageRecord {
            file: file.to_owned(),
            bytes,
            checksum: PARENT_CHECKSUM.to_owned(),
        }],
    )
}

/// An image with a healthy, current disk.
pub fn healthy(image: Image) -> ImageInventory {
    // Both bases keep the canonical qcow2 under the same name; the Windows
    // VHDX conversion sits beside it and is not what the condition logic
    // keys on. A layer's disk says in its name that it is one.
    let file = format!("{}.qcow2", image.disk_stem());
    ImageInventory {
        image: Some(image),
        images: vec![FileInfo::new(
            format!("/srv/vm/images/{image}/{file}"),
            20 * 1024 * 1024 * 1024,
            BUILT,
        )],
        manifest: Some(manifest(image, &file, 20 * 1024 * 1024 * 1024)),
        template_hash: Some(TEMPLATE.to_owned()),
        parent: image.parent().map(|parent| ParentFacts {
            image: parent,
            present: true,
            checksum: Some(PARENT_CHECKSUM.to_owned()),
        }),
        ..ImageInventory::default()
    }
}

/// A layer attached to the parent it was built over.
pub fn attached_layer() -> ImageInventory {
    let mut entry = healthy(Image::WindowsBuilder);
    let manifest = entry.manifest.take().expect("the fixture has one");
    entry.manifest = Some(manifest.with_parent(ParentRecord {
        image: Image::Windows.slug().to_owned(),
        file: "golden.vhdx".to_owned(),
        checksum: PARENT_CHECKSUM.to_owned(),
        built_unix: BUILT,
    }));
    entry
}

/// An image with nothing built.
pub fn empty(image: Image) -> ImageInventory {
    ImageInventory {
        image: Some(image),
        ..ImageInventory::default()
    }
}

pub fn inventory(images: Vec<ImageInventory>) -> Inventory {
    Inventory {
        root: "/srv/vm".into(),
        root_exists: true,
        images,
        ..Inventory::default()
    }
}
