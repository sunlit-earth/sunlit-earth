//! Which tiles the frame wants, and the finest level the page table may name
//! at each cell, computed on the CPU from the cameras that draw the frame.
//!
//! Each face's quadtree is descended from the coarsest tiled level, once per
//! output of the display plan. A tile is dropped where it lies wholly beyond
//! the horizon the globe's mesh reaches or outside the frame and its margin,
//! and it is wanted where
//! the level below it, the floor below the coarsest, projects a texel to more
//! than the threshold. A wanted tile whose children in view are all wanted
//! gives way to them, so the set holds the level the rule asks for at each
//! point and not the ancestors above it.
//!
//! The projected texel is counted as the sampler's level of detail counts it:
//! along the texel's longest side, or where foreshortening makes the texel
//! more elongated than the sampler's anisotropy covers, along its shortest
//! times the anisotropy. Every bound the count takes (the tile's nearest
//! depth, its widest angle off the lens axis, the warp's largest stretch over
//! the tile, the least oblique view of it) errs toward the finer level, so the
//! rule wants at least what each pixel needs and sometimes a level more. A
//! tile is judged by its worst point, so parts of it farther or more oblique
//! read its coarser level past what it holds.
//!
//! Pure and deterministic: the same request gives the same set, in the same
//! order, whatever computed it before.

use std::cmp::Ordering;

use glam::{DMat4, DVec3, DVec4, Vec3};

use crate::assets::tiles::{Geometry, PackKind, TileKey};
use crate::geometry::cube::{self, FACES};
use crate::geometry::sphere::{GLOBE_SECTORS, GLOBE_STACKS, facet_radius};
use crate::params::SceneParams;
use crate::scene::camera::{CameraParams, OrbitalCamera};

use super::slots::TextureMode;
use super::tiles::{CellLevels, TileId};

/// A texel of the level a cell draws may cover this many pixels before the
/// next finer level is wanted there.
pub const THRESHOLD_PX: f64 = 1.0;

/// The threshold while a drag is in progress, which halves what the frame
/// asks for at the same zoom until the drag stops.
pub const DRAG_THRESHOLD_PX: f64 = 2.0;

/// How far past the edge of the frame the margin reaches, in tiles of the
/// tile's own level.
pub const MARGIN_TILES: f64 = 1.0;

/// How far ahead of a drag its lead reaches, in seconds of the drag's rate.
pub const DRAG_LEAD_SECONDS: f32 = 0.15;

/// Cameras along the lead, evenly spaced up to its end, so a lead longer
/// than the frame leaves no gap.
pub const DRAG_LEAD_STEPS: u32 = 3;

/// One image the frame is drawn into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Output {
    /// The camera with the output's framing applied, as the render takes it.
    pub camera: CameraParams,
    pub width: u32,
    pub height: u32,
    /// A pending wallpaper export: what it shows comes before everything else.
    pub export: bool,
}

/// Which surfaces the globe draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Surfaces {
    Day,
    Night,
    /// Both, as `blend_fragment` combines them: the day where the sun's term
    /// `n . l` exceeds `-terminator_width`, the night where it is below
    /// `terminator_width`, and with diffuse shading also where it is below
    /// the ramp, since the shaded day is held at or above `min(night, day)`
    /// wherever the shading darkens it. The night side's sea ice reads the
    /// day texel too, but no day tile is wanted for it, so beyond those cells
    /// it reads the day floor.
    Blend {
        sun: Vec3,
        terminator_width: f32,
        /// `None` with diffuse shading off.
        diffuse: Option<Diffuse>,
    },
}

/// Blend mode's diffuse shading, as `blend_fragment` takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Diffuse {
    pub floor: f32,
    pub ramp: f32,
}

/// A drag in progress: how fast it turns the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag {
    /// Degrees of the camera's longitude a second.
    pub longitude_rate: f32,
    /// Degrees of the camera's latitude a second.
    pub latitude_rate: f32,
}

/// Everything one computation reads.
pub struct Request<'a> {
    pub outputs: &'a [Output],
    /// The month in force, January 0, whose pack the day's tiles come from.
    pub month: usize,
    /// The month across a hand-over that is near, January 0, whose day tiles
    /// in view are wanted after everything else, so that the hand-over finds
    /// them resident (`scene::month::month_ahead`).
    pub ahead: Option<usize>,
    pub surfaces: Surfaces,
    /// The finest level the resolution setting allows, [`finest_level`]; one
    /// at or below the floor's wants no tiles at all.
    pub finest: u8,
    pub drag: Option<Drag>,
    /// The surface sampler's anisotropy, 8 on a GPU and 1 on a CPU adapter
    /// (`surface_sampler_descriptor`). Where a texel's projection is more
    /// elongated than it covers, the sampler's level of detail follows the
    /// texel's shorter side, and so does the rule.
    pub anisotropy: u16,
    /// Whether a tile has a blob in its pack. A tile flagged constant ocean
    /// has none and is never wanted, since the page table draws it from the
    /// pack's index.
    pub stored: &'a dyn Fn(TileId) -> bool,
}

/// One tile of the wanted set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WantedTile {
    pub id: TileId,
    /// Levels between the floor and the tile's own, which is what the tile
    /// adds to its footprint where only the floors are resident; the set is
    /// ordered by it without knowing what else is, so a loader that knows
    /// may rank by the levels actually missing instead.
    pub deficit: u8,
    /// Wanted for the margin, a drag's lead or the month ahead rather than
    /// for what is in view.
    pub margin: bool,
}

/// What one computation wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Most wanted first: every tile of a pending export in view, then every
    /// other tile in view, then the margin, then the month ahead's day tiles
    /// in view; within each, the largest level deficit first, then the
    /// nearest the middle of the frame. Each tile once, whichever outputs
    /// want it.
    pub tiles: Vec<WantedTile>,
    /// The finest level wanted at each cell for what is in view, at the
    /// 1 px threshold even while a drag is in progress, so a resident tile of
    /// that level keeps serving the frame however little of the set the drag
    /// asks for. A tile finer than it would be read past its coarser level.
    pub cap: CellLevels,
}

impl Wanted {
    /// The tiles the frame needs resident to be complete: the set without its
    /// margin.
    pub fn in_view(&self) -> impl Iterator<Item = TileId> + '_ {
        self.tiles
            .iter()
            .filter(|tile| !tile.margin)
            .map(|tile| tile.id)
    }
}

/// The surfaces the globe draws for `params`, the sun at `sun` in the world
/// frame, as `write_uniforms` hands them to the shader in blend mode; `None`
/// for the grid, which draws no tile.
#[must_use]
pub fn surfaces_for(params: &SceneParams, sun: Vec3) -> Option<Surfaces> {
    match TextureMode::from_index(params.texture_index) {
        TextureMode::Grid => None,
        TextureMode::Day => Some(Surfaces::Day),
        TextureMode::Night => Some(Surfaces::Night),
        TextureMode::Blend => Some(Surfaces::Blend {
            sun,
            terminator_width: params.terminator_width,
            diffuse: params.diffuse_shading.then_some(Diffuse {
                floor: params.diffuse_floor,
                ramp: params.diffuse_ramp,
            }),
        }),
    }
}

/// The finest level the resolution setting's label allows: 8192 the 2048
/// level, 4096 the 1024 level, 2048 the floor's alone. The label is the width
/// of the equirectangular map a face of that level matches, four faces round
/// the equator.
#[must_use]
pub fn finest_level(texture_resolution: u32) -> u8 {
    Geometry::level_of((texture_resolution / 4).max(1))
}

/// The tiles of a geometry, measured once.
pub struct Residency {
    geometry: Geometry,
    floor: u8,
    /// The tiled levels, coarse first.
    levels: Vec<Tiling>,
}

struct Tiling {
    level: u8,
    /// Tiles along each side of a face.
    side: u32,
    /// The width of a texel of the next coarser level, the floor's below the
    /// coarsest, in warped coordinates.
    coarser_texel: f64,
    /// Face after face, row after row.
    shapes: Vec<Shape>,
}

impl Tiling {
    fn index(&self, face: usize, row: u32, col: u32) -> usize {
        let side = self.side as usize;
        (face * side + row as usize) * side + col as usize
    }

    fn key(&self, index: usize) -> TileKey {
        let side = self.side as usize;
        let narrow = |value: usize| u16::try_from(value).expect("a tile index");
        TileKey {
            level: self.level,
            face: u8::try_from(index / (side * side)).expect("a face"),
            row: narrow(index / side % side),
            col: narrow(index % side),
        }
    }
}

/// Where a tile is on the sphere.
#[derive(Debug, Clone, Copy)]
struct Shape {
    center: DVec3,
    /// The largest angle from the center to a corner, gutter excluded.
    cos_radius: f64,
    sin_radius: f64,
    /// The warp's largest stretch over the tile: the longest arc a unit of
    /// warped coordinate spans there, in any direction, in radians.
    stretch: f64,
    /// The corners in order round the tile.
    corners: [DVec3; 4],
}

impl Shape {
    fn new(face: usize, s: [f64; 2], t: [f64; 2]) -> Self {
        let at = |s: f64, t: f64| cube::direction(face, s, t).normalize();
        let center = at(f64::midpoint(s[0], s[1]), f64::midpoint(t[0], t[1]));
        let corners = [
            at(s[0], t[0]),
            at(s[1], t[0]),
            at(s[1], t[1]),
            at(s[0], t[1]),
        ];
        let cos_radius = corners
            .iter()
            .map(|corner| center.dot(*corner))
            .fold(1.0, f64::min)
            .clamp(-1.0, 1.0);
        let along = |range: [f64; 2], k: i32| range[0] + (range[1] - range[0]) * f64::from(k) / 2.0;
        let mut stretch: f64 = 0.0;
        for i in 0..3 {
            for j in 0..3 {
                stretch = stretch.max(warp_stretch(face, along(s, i), along(t, j)));
            }
        }
        Self {
            center,
            cos_radius,
            sin_radius: (1.0 - cos_radius * cos_radius).sqrt(),
            stretch,
            corners,
        }
    }

    /// The cosine of the smallest angle between `dir`, a unit vector, and the
    /// tile. The tile's edges are great circle arcs, so the nearest point is
    /// inside, on an edge, or a corner.
    fn nearest_cos(&self, dir: DVec3) -> f64 {
        let mut inside = true;
        let mut best = f64::NEG_INFINITY;
        for i in 0..4 {
            let (a, b) = (self.corners[i], self.corners[(i + 1) % 4]);
            let normal = a.cross(b);
            let side = normal.dot(dir);
            if side * normal.dot(self.center) < 0.0 {
                inside = false;
            }
            best = best.max(a.dot(dir));
            let unit = normal.normalize();
            let foot = dir - unit * unit.dot(dir);
            if foot.length_squared() > 1e-24 {
                let foot = foot.normalize();
                if a.cross(foot).dot(normal) >= 0.0 && foot.cross(b).dot(normal) >= 0.0 {
                    best = best.max(foot.dot(dir));
                }
            }
        }
        if inside { 1.0 } else { best }
    }
}

/// The largest singular value of the warp's Jacobian at `(s, t)`: how far a
/// unit step of warped coordinate moves the unit direction, in the direction
/// it moves it most.
fn warp_stretch(face: usize, s: f64, t: f64) -> f64 {
    const H: f64 = 1e-6;
    let at = |s: f64, t: f64| cube::direction(face, s, t).normalize();
    let ds = (at(s + H, t) - at(s - H, t)) / (2.0 * H);
    let dt = (at(s, t + H) - at(s, t - H)) / (2.0 * H);
    let (ss, st, tt) = (ds.dot(ds), ds.dot(dt), dt.dot(dt));
    let half = f64::midpoint(ss, tt);
    (half + (0.25 * (ss - tt) * (ss - tt) + st * st).sqrt()).sqrt()
}

/// Where a tile stands against one camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// At least partly in the frame.
    View,
    /// Outside the frame, within the margin.
    Margin,
}

/// One camera, set up for the tests the descent makes.
struct Lens {
    eye_dir: DVec3,
    distance: f64,
    /// The horizon the drawn mesh reaches, a little past the sphere's.
    cos_horizon: f64,
    sin_horizon: f64,
    /// Left, right, bottom, top, pointing inward, normalized.
    planes: [DVec4; 4],
    view: DMat4,
    mvp: DMat4,
    aspect: f64,
    /// Pixels per unit of tangent space at the lens axis.
    focal: f64,
    /// The widest angle off the lens axis the frame reaches, as a tangent.
    frame_tan: f64,
    /// The nearest depth any point of the sphere in the frame can have.
    min_depth: f64,
    /// How far past the frame the margin reaches, in tile widths.
    margin: f64,
    /// The sampler's anisotropy.
    anisotropy: f64,
}

impl Lens {
    fn new(
        camera: &CameraParams,
        width: u32,
        height: u32,
        margin: f64,
        anisotropy: u16,
    ) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let orbital = OrbitalCamera::from_params(camera);
        let aspect = aspect_ratio(width, height);
        let view = orbital.view_matrix().as_dmat4();
        let mvp = orbital.mvp_matrix(aspect).as_dmat4();
        let eye = orbital.eye_position().as_dvec3();
        let distance = eye.length();
        if distance.is_nan() || distance <= 1.0 {
            return None;
        }
        let aspect = f64::from(aspect);
        let tan_v = (f64::from(orbital.fov_deg).to_radians() * 0.5).tan();
        let frame_tan = ((1.0 + f64::from(camera.offset_x).abs()) * tan_v * aspect)
            .hypot((1.0 + f64::from(camera.offset_y).abs()) * tan_v);
        let plane = |p: DVec4| p / p.truncate().length();
        let (x, y, w) = (mvp.row(0), mvp.row(1), mvp.row(3));
        let horizon = mesh_horizon(distance);
        Some(Self {
            eye_dir: eye / distance,
            distance,
            cos_horizon: horizon.cos(),
            sin_horizon: horizon.sin(),
            planes: [plane(w + x), plane(w - x), plane(w + y), plane(w - y)],
            view,
            mvp,
            aspect,
            focal: f64::from(height) / (2.0 * tan_v),
            frame_tan,
            min_depth: (distance - 1.0) / frame_tan.hypot(1.0),
            margin,
            anisotropy: f64::from(anisotropy.max(1)),
        })
    }

    /// Where `shape` stands: `None` beyond the horizon or past the margin.
    fn classify(&self, shape: &Shape) -> Option<Class> {
        let cos_angle = shape.center.dot(self.eye_dir);
        if cos_angle < self.cos_horizon {
            let reach = self.cos_horizon * shape.cos_radius - self.sin_horizon * shape.sin_radius;
            if cos_angle < reach || shape.nearest_cos(self.eye_dir) < self.cos_horizon {
                return None;
            }
        }
        let ball = shape.center * shape.cos_radius;
        let radius = shape.sin_radius;
        let reach = radius * 2.0f64.mul_add(self.margin, 1.0);
        let mut class = Class::View;
        for plane in &self.planes {
            let distance = plane.truncate().dot(ball) + plane.w;
            if distance < -reach {
                return None;
            }
            if distance < -radius {
                class = Class::Margin;
            }
        }
        Some(class)
    }

    /// The most pixels a texel `texel` wide in warped coordinates covers, as
    /// the sampler's level of detail counts them, anywhere on `shape` that
    /// the frame can show.
    ///
    /// That is the texel's longer side, bounded by its length where the tile
    /// is nearest, at the warp's largest stretch and at the widest angle off
    /// the lens axis; except where the texel is more elongated than the
    /// anisotropy covers, where it is the shorter side times the anisotropy.
    /// The shorter side is at most the longer times the cosine of the angle
    /// between the view ray and the surface, which is largest where the tile
    /// is nearest the point under the eye.
    fn texel_px(&self, shape: &Shape, texel: f64) -> f64 {
        let ball = self.view.transform_point3(shape.center * shape.cos_radius);
        let depth = (-ball.z - shape.sin_radius).max(self.min_depth);
        let off_axis = ((ball.x.hypot(ball.y) + shape.sin_radius) / depth).min(self.frame_tan);
        let longest = self.focal * off_axis.hypot(1.0) / depth * shape.stretch * texel;
        let nearest = shape.center.dot(self.eye_dir).clamp(-1.0, 1.0).acos()
            - shape.cos_radius.clamp(-1.0, 1.0).acos();
        let (d, cos) = (self.distance, nearest.max(0.0).cos());
        let incidence = (d.mul_add(cos, -1.0) / (d * d + 1.0 - 2.0 * d * cos).sqrt()).max(0.0);
        longest * (self.anisotropy * incidence).min(1.0)
    }

    /// How far from the middle of the frame `dir` on the sphere projects, in
    /// half frame heights.
    fn distance_from_middle(&self, dir: DVec3) -> f64 {
        let clip = self.mvp * dir.extend(1.0);
        if clip.w <= 0.0 {
            return f64::INFINITY;
        }
        (clip.x / clip.w * self.aspect).hypot(clip.y / clip.w)
    }
}

/// The widest angle from the point under an eye `distance` radii out at which
/// the globe's mesh can show a point.
///
/// The mesh's facets are chords, so a facet whose plane faces the eye can have
/// corners past the sphere's own horizon, and a fragment on it an interpolated
/// normal up to there. A facet of circumradius `r` faces the eye while its
/// middle is within `acos(cos r / d)` of the point under it, and its corners
/// lie `r` beyond that.
fn mesh_horizon(distance: f64) -> f64 {
    let facet = facet_radius(GLOBE_STACKS, GLOBE_SECTORS);
    (facet.cos() / distance).acos() + facet
}

/// The aspect ratio `write_uniforms` gives the projection for this size.
#[expect(
    clippy::cast_precision_loss,
    reason = "an output extent is far inside the f32 mantissa"
)]
fn aspect_ratio(width: u32, height: u32) -> f32 {
    width as f32 / height as f32
}

/// What the descents found out about a tile.
const IN_VIEW: u8 = 1;
const IN_MARGIN: u8 = 2;
const FOR_EXPORT: u8 = 4;
const CAPPED: u8 = 8;

/// One descent of every face's quadtree against one lens.
struct Walk<'a> {
    levels: &'a [Tiling],
    lens: &'a Lens,
    threshold: f64,
    /// Marks set on a tile wanted in view, and on one wanted in the margin.
    view_marks: u8,
    margin_marks: u8,
    marks: &'a mut [Vec<u8>],
}

impl Walk<'_> {
    fn run(&mut self) {
        let root = &self.levels[0];
        for face in 0..FACES {
            for row in 0..root.side {
                for col in 0..root.side {
                    let shape = &root.shapes[root.index(face, row, col)];
                    if let Some(class) = self.lens.classify(shape) {
                        self.visit(0, face, row, col, class);
                    }
                }
            }
        }
    }

    /// Whether the rule wants anything at this tile, and if it does, mark it
    /// or the children that replace it.
    fn visit(&mut self, depth: usize, face: usize, row: u32, col: u32, class: Class) -> bool {
        let level = &self.levels[depth];
        let index = level.index(face, row, col);
        if self
            .lens
            .texel_px(&level.shapes[index], level.coarser_texel)
            <= self.threshold
        {
            return false;
        }
        let mut uncovered = None;
        if let Some(finer) = self.levels.get(depth + 1) {
            for (down, right) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let (row, col) = (row * 2 + down, col * 2 + right);
                let shape = &finer.shapes[finer.index(face, row, col)];
                let Some(child) = self.lens.classify(shape) else {
                    continue;
                };
                if !self.visit(depth + 1, face, row, col, child) {
                    uncovered = Some(uncovered.map_or(child, |other: Class| other.min(child)));
                }
            }
        } else {
            uncovered = Some(class);
        }
        if let Some(class) = uncovered {
            self.marks[depth][index] |= match class {
                Class::View => self.view_marks,
                Class::Margin => self.margin_marks,
            };
        }
        true
    }
}

impl Residency {
    /// Measure every tile `geometry` cuts.
    ///
    /// # Panics
    ///
    /// If `geometry` cannot be cut, which a pack built under it would already
    /// have refused.
    #[must_use]
    pub fn new(geometry: Geometry) -> Self {
        geometry
            .check()
            .unwrap_or_else(|e| panic!("the tile geometry: {e}"));
        let mut coarser = geometry.floor;
        let levels = geometry
            .level_sizes()
            .map(|size| {
                let side = size / geometry.tile;
                let edge = |i: u32| f64::from(i * geometry.tile) / f64::from(size) * 2.0 - 1.0;
                let mut shapes = Vec::with_capacity(FACES * (side * side) as usize);
                for face in 0..FACES {
                    for row in 0..side {
                        for col in 0..side {
                            shapes.push(Shape::new(
                                face,
                                [edge(col), edge(col + 1)],
                                [edge(row), edge(row + 1)],
                            ));
                        }
                    }
                }
                let level = Tiling {
                    level: Geometry::level_of(size),
                    side,
                    coarser_texel: 2.0 / f64::from(coarser),
                    shapes,
                };
                coarser = size;
                level
            })
            .collect();
        Self {
            geometry,
            floor: Geometry::level_of(geometry.floor),
            levels,
        }
    }

    #[must_use]
    pub fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// The wanted set for `request`, and the cap the page table takes from it.
    #[must_use]
    pub fn wanted(&self, request: &Request<'_>) -> Wanted {
        let depth = self
            .levels
            .iter()
            .take_while(|level| level.level <= request.finest)
            .count();
        let levels = &self.levels[..depth];
        let lenses: Vec<(Lens, bool)> = request
            .outputs
            .iter()
            .filter_map(|output| {
                Lens::new(
                    &output.camera,
                    output.width,
                    output.height,
                    MARGIN_TILES,
                    request.anisotropy,
                )
                .map(|lens| (lens, output.export))
            })
            .collect();
        if levels.is_empty() || lenses.is_empty() {
            return Wanted {
                tiles: Vec::new(),
                cap: CellLevels::uniform(&self.geometry, self.floor),
            };
        }
        let marks = mark(levels, &lenses, request);
        self.rank(levels, &marks, &lenses, request)
    }

    /// The cap for `output` alone: the finest level its own view wants at
    /// each cell at the 1 px threshold, no finer than `finest`. `Wanted::cap`
    /// is the finest over every output of the request, which an output
    /// smaller than another with the same camera reads past its tiles'
    /// coarser level; each draw takes its own output's cap instead.
    #[must_use]
    pub fn cap(&self, output: &Output, finest: u8, anisotropy: u16) -> CellLevels {
        let mut cap = CellLevels::uniform(&self.geometry, self.floor);
        let depth = self
            .levels
            .iter()
            .take_while(|level| level.level <= finest)
            .count();
        let levels = &self.levels[..depth];
        let lens = Lens::new(&output.camera, output.width, output.height, 0.0, anisotropy);
        let Some(lens) = lens.filter(|_| !levels.is_empty()) else {
            return cap;
        };
        let mut marks: Vec<Vec<u8>> = levels
            .iter()
            .map(|level| vec![0; level.shapes.len()])
            .collect();
        Walk {
            levels,
            lens: &lens,
            threshold: THRESHOLD_PX,
            view_marks: CAPPED,
            margin_marks: 0,
            marks: &mut marks,
        }
        .run();
        for (level, marks) in levels.iter().zip(&marks) {
            for (index, &mark) in marks.iter().enumerate() {
                if mark & CAPPED != 0 {
                    cap.raise(level.key(index));
                }
            }
        }
        cap
    }

    /// The set in its order, and the cap, from what the descents marked.
    fn rank(
        &self,
        levels: &[Tiling],
        marks: &[Vec<u8>],
        lenses: &[(Lens, bool)],
        request: &Request<'_>,
    ) -> Wanted {
        let mut cap = CellLevels::uniform(&self.geometry, self.floor);
        let mut ranked = Vec::new();
        for (level, marks) in levels.iter().zip(marks) {
            for (index, &mark) in marks.iter().enumerate() {
                let key = level.key(index);
                if mark & CAPPED != 0 {
                    cap.raise(key);
                }
                if mark & (IN_VIEW | IN_MARGIN) == 0 {
                    continue;
                }
                let shape = &level.shapes[index];
                let distance = lenses
                    .iter()
                    .filter(|(lens, _)| lens.classify(shape).is_some())
                    .map(|(lens, _)| lens.distance_from_middle(shape.center))
                    .fold(f64::INFINITY, f64::min);
                let in_view = mark & IN_VIEW != 0;
                let (day, night) = drawn(request, shape);
                let ahead = request
                    .ahead
                    .filter(|&month| day && in_view && month != request.month);
                let packs = [
                    (day.then_some(PackKind::Day(request.month)), false),
                    (night.then_some(PackKind::Night), false),
                    (ahead.map(PackKind::Day), true),
                ];
                for (pack, ahead) in packs {
                    let Some(pack) = pack else {
                        continue;
                    };
                    let id = TileId { pack, key };
                    if !(request.stored)(id) {
                        continue;
                    }
                    ranked.push(Ranked {
                        tile: WantedTile {
                            id,
                            deficit: key.level - self.floor,
                            margin: !in_view || ahead,
                        },
                        export: mark & FOR_EXPORT != 0 && !ahead,
                        ahead,
                        distance,
                    });
                }
            }
        }
        ranked.sort_by(Ranked::order);
        Wanted {
            tiles: ranked.into_iter().map(|ranked| ranked.tile).collect(),
            cap,
        }
    }
}

/// Descend every output's lens, and during a drag the cameras along its lead,
/// and mark what each wants.
///
/// Without a drag one descent per output at the 1 px threshold marks both the
/// set and the cap. During one, the set is taken at the drag's threshold, the
/// cap in a second descent at 1 px, and the lead's cameras add to the margin.
fn mark(levels: &[Tiling], lenses: &[(Lens, bool)], request: &Request<'_>) -> Vec<Vec<u8>> {
    let mut marks: Vec<Vec<u8>> = levels
        .iter()
        .map(|level| vec![0; level.shapes.len()])
        .collect();
    let threshold = match request.drag {
        Some(_) => DRAG_THRESHOLD_PX,
        None => THRESHOLD_PX,
    };
    for (lens, export) in lenses {
        // A pending export is published once the set at 1 px is resident, so
        // its own view asks for that set whatever a drag does to the rest.
        let (threshold, marks_view) = if *export {
            (THRESHOLD_PX, IN_VIEW | FOR_EXPORT)
        } else {
            (threshold, IN_VIEW)
        };
        let capped = if threshold > THRESHOLD_PX { 0 } else { CAPPED };
        Walk {
            levels,
            lens,
            threshold,
            view_marks: marks_view | capped,
            margin_marks: IN_MARGIN,
            marks: &mut marks,
        }
        .run();
        if capped == 0 {
            Walk {
                levels,
                lens,
                threshold: THRESHOLD_PX,
                view_marks: CAPPED,
                margin_marks: 0,
                marks: &mut marks,
            }
            .run();
        }
    }
    let Some(drag) = request.drag else {
        return marks;
    };
    for output in request.outputs {
        for step in 1..=DRAG_LEAD_STEPS {
            #[expect(clippy::cast_precision_loss, reason = "a handful of steps")]
            let ahead = DRAG_LEAD_SECONDS * step as f32 / DRAG_LEAD_STEPS as f32;
            let mut camera = output.camera;
            camera.longitude += drag.longitude_rate * ahead;
            camera.latitude += drag.latitude_rate * ahead;
            let Some(lens) = Lens::new(
                &camera,
                output.width,
                output.height,
                0.0,
                request.anisotropy,
            ) else {
                continue;
            };
            Walk {
                levels,
                lens: &lens,
                threshold,
                view_marks: IN_MARGIN,
                margin_marks: IN_MARGIN,
                marks: &mut marks,
            }
            .run();
        }
    }
    marks
}

/// Whether the globe draws the day and the night at `shape`.
fn drawn(request: &Request<'_>, shape: &Shape) -> (bool, bool) {
    match request.surfaces {
        Surfaces::Day => (true, false),
        Surfaces::Night => (false, true),
        Surfaces::Blend {
            sun,
            terminator_width,
            diffuse,
        } => {
            let sun = sun.as_dvec3().normalize_or_zero();
            let width = f64::from(terminator_width);
            let cos = shape.center.dot(sun).clamp(-1.0, 1.0);
            let sin = (1.0 - cos * cos).sqrt();
            let (c, s) = (shape.cos_radius, shape.sin_radius);
            let highest = if cos >= c { 1.0 } else { cos * c + sin * s };
            let lowest = if cos <= -c { -1.0 } else { cos * c - sin * s };
            let shaded = diffuse
                .filter(|diffuse| diffuse.floor < 1.0)
                .is_some_and(|diffuse| lowest < f64::from(diffuse.ramp));
            (highest > -width, lowest < width || shaded)
        }
    }
}

struct Ranked {
    tile: WantedTile,
    export: bool,
    /// A day tile of the month ahead, which comes after the margin.
    ahead: bool,
    distance: f64,
}

impl Ranked {
    fn order(a: &Self, b: &Self) -> Ordering {
        let pack = |ranked: &Self| matches!(ranked.tile.id.pack, PackKind::Night);
        a.tile
            .margin
            .cmp(&b.tile.margin)
            .then(a.ahead.cmp(&b.ahead))
            .then(b.export.cmp(&a.export))
            .then(b.tile.deficit.cmp(&a.tile.deficit))
            .then(a.distance.total_cmp(&b.distance))
            .then(pack(a).cmp(&pack(b)))
            .then(a.tile.id.key.cmp(&b.tile.id.key))
    }
}

#[cfg(test)]
mod tests;
