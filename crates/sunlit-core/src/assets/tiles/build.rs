//! Turning one set of JPEG XL faces into a pack on disk.

use std::fs::{self, File};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rayon::prelude::*;
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use super::codec::{self, BlockFormat};
use super::cut::{Cube, Plane};
use super::pack::{self, Entry, Header, Pack, TileKey};
use super::{Geometry, PackKind, TILE_LEVELS, pack_path};
use crate::assets::cube_layout::{CubeTextures, FACES, FaceSet, YEAR};
use crate::assets::texture_loader;

/// The suffix of a pack that is not finished yet.
pub(super) const UNFINISHED_SUFFIX: &str = "~";

/// A pack being written under its temporary name, which is removed when this
/// is dropped before it is put in place, by an error or by a panic unwinding
/// past it. The name is this writer's alone, so once the pack is in place
/// the removal finds nothing.
struct Unfinished(PathBuf);

impl Unfinished {
    fn new(path: PathBuf) -> Self {
        Self(path)
    }

    fn rename_to(self, path: &Path) -> Result<(), BuildError> {
        fs::rename(&self.0, path).map_err(|e| {
            BuildError::Failed(format!("could not put {} in place: {e}", path.display()))
        })
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// The mask value of open water.
const OPEN_WATER: u8 = 255;

/// How far a night texel over open water may lie from the night's ocean color
/// in a tile drawn as that color. The night's open water is the source's dark
/// noise, within 2 of its tile's mean in 98% of the tiles, and a light at sea
/// stands tens to hundreds above it, which keeps its tile stored.
const NIGHT_OCEAN_TOLERANCE: u8 = 4;

/// How far a day texel over open water may lie from the day's ocean color in
/// a tile drawn as that color. The flattened fill decodes within 5 of the
/// month's ocean color in every tile of open water, and sea ice composited
/// over it stands far above that, which keeps its tile stored.
const DAY_OCEAN_TOLERANCE: u8 = 8;

/// Why a pack was not built.
#[derive(Debug)]
pub enum BuildError {
    /// A face the pack is made from is missing or a Git LFS pointer.
    Incomplete(String),
    /// The cancel flag was raised; nothing was put in place.
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Incomplete(what) => write!(f, "the sources are incomplete: {what}"),
            Self::Cancelled => write!(f, "cancelled"),
            Self::Failed(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for BuildError {}

impl From<io::Error> for BuildError {
    fn from(e: io::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

/// What [`ensure_pack`] found or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ensured {
    /// The pack on disk was built under the current key.
    Current,
    Built(BuildReport),
}

/// What a build made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildReport {
    /// Tiles in the index, constant ocean included.
    pub tiles: usize,
    /// Tiles flagged constant ocean, which store nothing.
    pub ocean: usize,
    /// The size of the pack file.
    pub bytes: u64,
    /// Decoding the JPEG XL faces.
    pub decode: Duration,
    /// Everything, the decode included.
    pub total: Duration,
}

/// The versions that go into a key beside the sources and the geometry.
#[derive(Debug, Clone, Copy)]
struct Versions {
    format: u32,
    dds: &'static str,
    preset: &'static str,
    decoder: &'static str,
}

const CURRENT: Versions = Versions {
    format: pack::FORMAT_VERSION,
    dds: codec::DDS_VERSION,
    preset: codec::PRESET.1,
    decoder: DECODER_VERSIONS,
};

/// The versions of every `jxl-*` crate and of `image`, which the faces are
/// decoded with. A test compares them with the lockfile, because a lossy face
/// may decode to other texels in another version of any of them, the
/// subcrates that do the decoding included, and the cache key has to notice.
const DECODER_VERSIONS: &str = concat!(
    "jxl-bitstream 1.1.0 jxl-coding 1.0.1 jxl-color 0.11.0 jxl-frame 0.13.3 ",
    "jxl-grid 0.6.2 jxl-image 0.13.0 jxl-jbr 0.2.1 jxl-modular 0.11.3 ",
    "jxl-oxide 0.12.6 jxl-oxide-common 1.0.0 jxl-render 0.12.4 ",
    "jxl-threadpool 1.0.0 jxl-vardct 0.11.1 image 0.25.10",
);

/// The SHA-256 of a source file's contents.
type SourceHash = [u8; 32];

fn hash_file(path: &Path) -> io::Result<SourceHash> {
    Ok(Sha256::digest(fs::read(path)?).into())
}

/// The face sets a pack is made from: the surface itself, and the mask where
/// the pack flags ocean or is the mask.
struct Sources<'a> {
    color: Option<[&'a Path; FACES.len()]>,
    mask: Option<[&'a Path; FACES.len()]>,
}

fn whole<'a>(set: &str, faces: &'a FaceSet) -> Result<[&'a Path; 6], BuildError> {
    let mut paths = [Path::new(""); 6];
    for (slot, (face, path)) in paths.iter_mut().zip(FACES.iter().zip(faces)) {
        *slot = path
            .as_deref()
            .ok_or_else(|| BuildError::Incomplete(format!("{set} {face}")))?;
    }
    Ok(paths)
}

fn sources(kind: PackKind, textures: &CubeTextures) -> Result<Sources<'_>, BuildError> {
    Ok(match kind {
        PackKind::Day(month) => Sources {
            color: Some(whole("day", &textures.day[month])?),
            mask: Some(whole("mask", &textures.mask)?),
        },
        PackKind::Night => Sources {
            color: Some(whole("night", &textures.night)?),
            mask: Some(whole("mask", &textures.mask)?),
        },
        PackKind::Mask => Sources {
            color: None,
            mask: Some(whole("mask", &textures.mask)?),
        },
    })
}

fn hashes(
    sources: &Sources<'_>,
) -> Result<Vec<(&'static str, &'static str, SourceHash)>, BuildError> {
    let mut out = Vec::new();
    for (role, set) in [("color", sources.color), ("mask", sources.mask)] {
        for (face, path) in FACES.iter().zip(set.iter().flatten()) {
            let hash = hash_file(path).map_err(|e| {
                BuildError::Incomplete(format!("could not read {}: {e}", path.display()))
            })?;
            out.push((role, *face, hash));
        }
    }
    Ok(out)
}

fn key_text(
    kind: PackKind,
    geometry: &Geometry,
    versions: Versions,
    hashes: &[(&str, &str, SourceHash)],
) -> String {
    use std::fmt::Write as _;
    let mut key = format!(
        "sunlit-earth tile pack\nformat {}\ndds {}\npreset {}\ndecoder {}\n",
        versions.format, versions.dds, versions.preset, versions.decoder
    );
    let Geometry {
        face,
        levels,
        tile,
        gutter,
        floor,
        mask,
    } = *geometry;
    let _ = writeln!(
        key,
        "geometry face {face} levels {levels} tile {tile} gutter {gutter} floor {floor} mask {mask}"
    );
    let _ = match kind {
        PackKind::Day(month) => writeln!(key, "kind day {YEAR}{:02}", month + 1),
        PackKind::Night => writeln!(key, "kind night"),
        PackKind::Mask => writeln!(key, "kind mask"),
    };
    for (role, face, hash) in hashes {
        let _ = write!(key, "{role} {face} sha256 ");
        for byte in hash {
            let _ = write!(key, "{byte:02x}");
        }
        key.push('\n');
    }
    key
}

/// The key a pack of `kind` built now from `textures` would carry.
pub fn expected_key(
    kind: PackKind,
    textures: &CubeTextures,
    geometry: &Geometry,
) -> Result<String, BuildError> {
    let sources = sources(kind, textures)?;
    Ok(key_text(kind, geometry, CURRENT, &hashes(&sources)?))
}

/// Make sure the pack of `kind` under `cache_dir` is the one the current
/// sources give, building it when it is missing, unreadable or keyed
/// otherwise.
///
/// Runs on the calling thread, with the block encode spread over the current
/// rayon pool. `cancel` is looked at between face decodes and between batches of
/// 64 tiles, each about a quarter of a second on one thread; raising it
/// abandons the build and leaves whatever pack was there before.
pub fn ensure_pack(
    cache_dir: &Path,
    kind: PackKind,
    textures: &CubeTextures,
    geometry: &Geometry,
    cancel: &AtomicBool,
) -> Result<Ensured, BuildError> {
    ensure_as(cache_dir, kind, textures, geometry, cancel, CURRENT)
}

fn ensure_as(
    cache_dir: &Path,
    kind: PackKind,
    textures: &CubeTextures,
    geometry: &Geometry,
    cancel: &AtomicBool,
    versions: Versions,
) -> Result<Ensured, BuildError> {
    geometry.check().map_err(BuildError::Failed)?;
    let sources = sources(kind, textures)?;
    let before = hashes(&sources)?;
    let key = key_text(kind, geometry, versions, &before);
    let path = pack_path(cache_dir, kind);
    match Pack::open(&path) {
        Ok(pack) if pack.key() == key => {
            drop(pack);
            sunlit_platform::files::sweep_unfinished(&path, UNFINISHED_SUFFIX);
            return Ok(Ensured::Current);
        }
        Ok(_) => info!(path = %path.display(), "the tile pack's key is stale, rebuilding"),
        Err(pack::PackError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => warn!(path = %path.display(), error = %e, "rebuilding an unusable tile pack"),
    }

    let report = build(&path, kind, &sources, &before, geometry, key, cancel)?;
    info!(
        path = %path.display(),
        tiles = report.tiles,
        ocean = report.ocean,
        bytes = report.bytes,
        decode_secs = format_args!("{:.2}", report.decode.as_secs_f64()),
        total_secs = format_args!("{:.2}", report.total.as_secs_f64()),
        "built a tile pack"
    );
    Ok(Ensured::Built(report))
}

/// One entry to write: what it is, and where its texels come from.
enum Job {
    /// A face and its full mip chain, finest first.
    Face { key: TileKey, chain: Vec<Plane> },
    /// A tile of `levels[level]`.
    Tile {
        key: TileKey,
        level: usize,
        ocean: bool,
    },
}

impl Job {
    fn key(&self) -> TileKey {
        match self {
            Self::Face { key, .. } | Self::Tile { key, .. } => *key,
        }
    }
}

fn decode_face(path: &Path, channels: usize, size: u32) -> Result<Plane, BuildError> {
    let fail = |e: String| BuildError::Failed(format!("{}: {e}", path.display()));
    let mut reader = image::ImageReader::open(path).map_err(|e| fail(e.to_string()))?;
    reader.no_limits();
    let image = reader.decode().map_err(|e| fail(e.to_string()))?;
    if (image.width(), image.height()) != (size, size) {
        return Err(fail(format!(
            "{} x {}, not a {size} px face",
            image.width(),
            image.height()
        )));
    }
    let texels = if channels == 4 {
        image.into_rgba8().into_raw()
    } else {
        image.into_luma8().into_raw()
    };
    Ok(Plane {
        size,
        channels,
        texels,
    })
}

fn decode_cube(
    paths: &[&Path; 6],
    channels: usize,
    size: u32,
    cancel: &AtomicBool,
) -> Result<Cube, BuildError> {
    let mut faces = Vec::with_capacity(6);
    for path in paths {
        check(cancel)?;
        faces.push(decode_face(path, channels, size)?);
    }
    Cube::new(faces).map_err(BuildError::Failed)
}

fn check(cancel: &AtomicBool) -> Result<(), BuildError> {
    if cancel.load(Ordering::Relaxed) {
        Err(BuildError::Cancelled)
    } else {
        Ok(())
    }
}

/// A face's chain from `plane` halved until it is `size` wide, down to one
/// texel.
fn chain(plane: &Plane, size: u32) -> Vec<Plane> {
    let mut top = plane.halved();
    while top.size > size {
        top = top.halved();
    }
    let mut chain = vec![top];
    while chain.last().is_some_and(|p| p.size > 1) {
        let next = chain.last().expect("a level").halved();
        chain.push(next);
    }
    chain
}

/// The median per channel of the texels of `color` that `mask` calls open
/// water: the lower median, so an even count picks a value that occurs. Sea
/// ice over open water is among those texels, and a median stays on the
/// flattened fill where a mean would drift toward the ice.
fn ocean_color(color: &Cube, mask: &Cube) -> [u8; 4] {
    let mut histogram = [[0_u64; 256]; 4];
    let mut count = 0_u64;
    for face in 0..6 {
        let texels = color.face(face).texels.as_chunks::<4>().0;
        for (texel, &water) in texels.iter().zip(&mask.face(face).texels) {
            if water == OPEN_WATER {
                for (bins, &c) in histogram.iter_mut().zip(texel) {
                    bins[usize::from(c)] += 1;
                }
                count += 1;
            }
        }
    }
    if count == 0 {
        return [0; 4];
    }
    histogram.map(|bins| {
        let mut seen = 0;
        let value = bins
            .iter()
            .position(|&n| {
                seen += n;
                2 * seen >= count
            })
            .expect("the bins hold every texel");
        u8::try_from(value).expect("a bin index")
    })
}

/// How far a texel of a surface pack of `kind` over open water may lie from
/// the ocean color in a tile drawn as that color.
fn ocean_tolerance(kind: PackKind) -> Option<u8> {
    match kind {
        PackKind::Day(_) => Some(DAY_OCEAN_TOLERANCE),
        PackKind::Night => Some(NIGHT_OCEAN_TOLERANCE),
        PackKind::Mask => None,
    }
}

/// What a pack of `kind` stores, before any of it is encoded: its block
/// format, its ocean color, the tiled levels and the jobs in index order.
fn prepare(
    kind: PackKind,
    color: Option<Cube>,
    mask: Option<Cube>,
    geometry: &Geometry,
) -> (BlockFormat, [u8; 4], Vec<Cube>, Vec<Job>) {
    match (color, mask) {
        (Some(color), mask) => {
            let ocean = mask.as_ref().map_or([0; 4], |m| ocean_color(&color, m));
            let flat = ocean_tolerance(kind).map(|tolerance| (ocean, tolerance));
            let (levels, jobs) = surface_jobs(color, mask.as_ref(), flat, geometry);
            (BlockFormat::Bc7, ocean, levels, jobs)
        }
        (None, Some(mask)) => {
            let jobs = (0..6)
                .map(|face| Job::Face {
                    key: face_key(geometry.mask, face),
                    chain: chain(mask.face(face), geometry.mask),
                })
                .collect();
            (BlockFormat::Bc4, [0; 4], Vec::new(), jobs)
        }
        (None, None) => unreachable!("every pack has a surface or is the mask"),
    }
}

fn build(
    path: &Path,
    kind: PackKind,
    sources: &Sources<'_>,
    before: &[(&str, &str, SourceHash)],
    geometry: &Geometry,
    key: String,
    cancel: &AtomicBool,
) -> Result<BuildReport, BuildError> {
    let started = Instant::now();
    texture_loader::register_jxl_hook();
    let color = match sources.color {
        Some(paths) => Some(decode_cube(&paths, 4, geometry.face, cancel)?),
        None => None,
    };
    let mask = match sources.mask {
        Some(paths) => Some(decode_cube(&paths, 1, geometry.face, cancel)?),
        None => None,
    };
    let decode = started.elapsed();

    let (format, ocean, levels, jobs) = prepare(kind, color, mask, geometry);

    let header = Header {
        kind,
        format,
        tile: geometry.tile,
        gutter: geometry.gutter,
        tile_levels: TILE_LEVELS,
        ocean,
        key,
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = Unfinished::new(sunlit_platform::files::unfinished(path, UNFINISHED_SUFFIX));
    let bytes = write_pack(&tmp.0, &header, &jobs, &levels, geometry, cancel)?;
    // Checked before the rename, so a pack whose sources moved under the
    // decode is never put where a reader would open it.
    if hashes(sources)? != before {
        return Err(BuildError::Failed(
            "a source changed while its pack was built".to_owned(),
        ));
    }
    tmp.rename_to(path)?;
    sunlit_platform::files::sweep_unfinished(path, UNFINISHED_SUFFIX);

    let tiles: Vec<_> = jobs
        .iter()
        .filter_map(|job| match job {
            Job::Tile { ocean, .. } => Some(*ocean),
            Job::Face { .. } => None,
        })
        .collect();
    Ok(BuildReport {
        tiles: tiles.len(),
        ocean: tiles.iter().filter(|&&o| o).count(),
        bytes,
        decode,
        total: started.elapsed(),
    })
}

fn face_key(size: u32, face: usize) -> TileKey {
    TileKey {
        level: Geometry::level_of(size),
        face: u8::try_from(face).expect("a face index"),
        row: 0,
        col: 0,
    }
}

/// The tiled levels, coarse first, and the jobs of a surface pack in index
/// order: the floor faces, then every tile of every level.
fn surface_jobs(
    color: Cube,
    mask: Option<&Cube>,
    flat: Option<([u8; 4], u8)>,
    geometry: &Geometry,
) -> (Vec<Cube>, Vec<Job>) {
    let mut levels = vec![color];
    for _ in 1..geometry.levels {
        let next = levels.last().expect("a level").halved();
        levels.push(next);
    }
    levels.reverse();

    let mut jobs: Vec<Job> = (0..6)
        .map(|face| Job::Face {
            key: face_key(geometry.floor, face),
            chain: chain(levels[0].face(face), geometry.floor),
        })
        .collect();
    let finest = geometry.face;
    for (level, size) in geometry.level_sizes().enumerate() {
        let per_side = size / geometry.tile;
        let scale = i64::from(finest / size);
        for face in 0..6 {
            for row in 0..per_side {
                for col in 0..per_side {
                    let ocean = mask.is_some_and(|mask| {
                        let (r, c) = tile_origin(geometry, row, col);
                        let window = mask.window(
                            face,
                            r * scale,
                            c * scale,
                            geometry.layer() * u32::try_from(scale).expect("a small scale"),
                        );
                        window.iter().all(|&m| m == OPEN_WATER)
                    }) && flat.is_none_or(|(ocean, tolerance)| {
                        let (r, c) = tile_origin(geometry, row, col);
                        let window = levels[level].window(face, r, c, geometry.layer());
                        window.as_chunks::<4>().0.iter().all(|texel| {
                            texel[..3]
                                .iter()
                                .zip(ocean)
                                .all(|(&t, o)| t.abs_diff(o) <= tolerance)
                        })
                    });
                    jobs.push(Job::Tile {
                        key: TileKey {
                            level: Geometry::level_of(size),
                            face: u8::try_from(face).expect("a face index"),
                            row: u16::try_from(row).expect("a tile row"),
                            col: u16::try_from(col).expect("a tile column"),
                        },
                        level,
                        ocean,
                    });
                }
            }
        }
    }
    (levels, jobs)
}

/// The face texel a tile's layer starts at, its gutter included.
fn tile_origin(geometry: &Geometry, row: u32, col: u32) -> (i64, i64) {
    let at = |i: u32| i64::from(i * geometry.tile) - i64::from(geometry.gutter);
    (at(row), at(col))
}

/// Jobs encoded side by side on the rayon pool before their blobs are written:
/// enough to keep every thread busy, few enough that the blobs waiting to be
/// written, about 26 KB a tile, stay near a megabyte and a half.
const BATCH: usize = 64;

/// One encoded blob and its checksums.
struct Blob {
    bytes: Vec<u8>,
    crc32: u32,
    hash: [u8; 32],
}

/// The layer of the tile at `key` cut from its level, and the mips below it.
fn tile_planes(key: TileKey, level: &Cube, geometry: &Geometry) -> Vec<Plane> {
    let (row, col) = tile_origin(geometry, u32::from(key.row), u32::from(key.col));
    let mut plane = Plane {
        size: geometry.layer(),
        channels: 4,
        texels: level.window(usize::from(key.face), row, col, geometry.layer()),
    };
    let mut planes = Vec::new();
    for _ in 1..TILE_LEVELS {
        let next = plane.halved();
        planes.push(std::mem::replace(&mut plane, next));
    }
    planes.push(plane);
    planes
}

/// Encode one job. A tile is small enough that splitting it across threads
/// costs more than it gains, so the tiles of a batch run side by side instead;
/// a whole face is split.
fn blob_of(
    job: &Job,
    format: BlockFormat,
    levels: &[Cube],
    geometry: &Geometry,
) -> Result<Blob, BuildError> {
    let mut bytes = Vec::new();
    match job {
        Job::Face { chain, .. } => {
            for plane in chain {
                codec::encode(format, &plane.texels, plane.size, true, &mut bytes)
                    .map_err(BuildError::Failed)?;
            }
        }
        Job::Tile { ocean: true, .. } => {
            return Ok(Blob {
                bytes,
                crc32: 0,
                hash: [0; 32],
            });
        }
        Job::Tile { key, level, .. } => {
            for plane in tile_planes(*key, &levels[*level], geometry) {
                codec::encode(format, &plane.texels, plane.size, false, &mut bytes)
                    .map_err(BuildError::Failed)?;
            }
        }
    }
    Ok(Blob {
        crc32: crc32fast::hash(&bytes),
        hash: Sha256::digest(&bytes).into(),
        bytes,
    })
}

/// Write the pack to `tmp` and return its size: the blobs streamed in index
/// order behind room for the header, then the header and index over it.
fn write_pack(
    tmp: &Path,
    header: &Header,
    jobs: &[Job],
    levels: &[Cube],
    geometry: &Geometry,
    cancel: &AtomicBool,
) -> Result<u64, BuildError> {
    let start = pack::header_len(&header.key, jobs.len()) as u64;
    let mut out = BufWriter::new(File::create(tmp)?);
    out.seek(SeekFrom::Start(start))?;
    #[cfg(test)]
    tests::after_create(tmp);
    let mut offset = start;
    let mut entries = Vec::with_capacity(jobs.len());
    for batch in jobs.chunks(BATCH) {
        check(cancel)?;
        let blobs = batch
            .par_iter()
            .map(|job| blob_of(job, header.format, levels, geometry))
            .collect::<Result<Vec<_>, _>>()?;
        for (job, blob) in batch.iter().zip(blobs) {
            let ocean = matches!(job, Job::Tile { ocean: true, .. });
            let length = u32::try_from(blob.bytes.len()).expect("a blob fits in 4 GiB");
            entries.push(Entry {
                key: job.key(),
                ocean,
                whole_face: matches!(job, Job::Face { .. }),
                offset: if ocean { 0 } else { offset },
                length,
                crc32: blob.crc32,
                hash: blob.hash,
            });
            out.write_all(&blob.bytes)?;
            offset += u64::from(length);
        }
    }
    let mut file = out
        .into_inner()
        .map_err(|e| BuildError::Failed(e.to_string()))?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&pack::encode_header(header, &entries))?;
    file.sync_all()?;
    Ok(offset)
}

#[cfg(test)]
mod tests;
