use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use glam::DVec2;

use super::*;
use crate::assets::tiles::{FIXTURE, GEOMETRY};
use crate::scene::camera::distance_to_zoom;

static SHIPPED: LazyLock<Residency> = LazyLock::new(|| Residency::new(GEOMETRY));

const UHD: (u32, u32) = (3840, 2160);

fn finest() -> u8 {
    Geometry::level_of(GEOMETRY.face)
}

fn floor() -> u8 {
    Geometry::level_of(GEOMETRY.floor)
}

fn camera(longitude: f32, latitude: f32, distance: f32) -> CameraParams {
    CameraParams {
        longitude,
        latitude,
        zoom: distance_to_zoom(distance),
        ..CameraParams::default()
    }
}

fn uhd(camera: CameraParams) -> Output {
    Output {
        camera,
        width: UHD.0,
        height: UHD.1,
        export: false,
    }
}

fn everything(_: TileId) -> bool {
    true
}

/// The surface sampler's anisotropy on a GPU and on a CPU adapter.
fn anisotropy(cpu_adapter: bool) -> u16 {
    crate::renderer::surface_sampler_descriptor(cpu_adapter).anisotropy_clamp
}

fn request<'a>(outputs: &'a [Output], stored: &'a dyn Fn(TileId) -> bool) -> Request<'a> {
    Request {
        outputs,
        month: 4,
        ahead: None,
        surfaces: Surfaces::Day,
        finest: finest(),
        drag: None,
        anisotropy: anisotropy(false),
        stored,
    }
}

fn want(outputs: &[Output]) -> Wanted {
    SHIPPED.wanted(&request(outputs, &everything))
}

fn in_view(wanted: &Wanted) -> HashSet<TileId> {
    wanted.in_view().collect()
}

/// The tile of `level` that holds the point `dir` of the sphere.
fn covering(dir: DVec3, level: u8) -> TileKey {
    let (face, s, t) = cube::locate(dir);
    let side = (GEOMETRY.face >> (finest() - level)) / GEOMETRY.tile;
    let index = |w: f64| {
        let at = (f64::midpoint(w, 1.0) * f64::from(side)).floor();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to a face's tiles"
        )]
        let at = at.clamp(0.0, f64::from(side - 1)) as u16;
        at
    };
    TileKey {
        level,
        face: u8::try_from(face).unwrap(),
        row: index(t),
        col: index(s),
    }
}

/// The cell of the finest level that holds `dir`.
fn cell(dir: DVec3) -> (u8, u32, u32) {
    let key = covering(dir, finest());
    (key.face, u32::from(key.row), u32::from(key.col))
}

/// Points of a tile on a grid of `per_side` steps a side, corners
/// included, column by column.
fn samples(key: TileKey, per_side: u32) -> impl Iterator<Item = DVec3> {
    let size = GEOMETRY.face >> (finest() - key.level);
    let edge = |i: u16| f64::from(u32::from(i) * GEOMETRY.tile) / f64::from(size) * 2.0 - 1.0;
    let (s0, s1) = (edge(key.col), edge(key.col + 1));
    let (t0, t1) = (edge(key.row), edge(key.row + 1));
    let face = usize::from(key.face);
    (0..=per_side).flat_map(move |i| {
        (0..=per_side).map(move |j| {
            let along = |a: f64, b: f64, k: u32| a + (b - a) * f64::from(k) / f64::from(per_side);
            cube::direction(face, along(s0, s1, i), along(t0, t1, j)).normalize()
        })
    })
}

fn center_of(key: TileKey) -> DVec3 {
    samples(key, 2).nth(4).expect("nine samples")
}

/// The frame an output draws, ray cast on its own rather than through the
/// descent's bounds.
struct Frame {
    mvp: DMat4,
    inverse: DMat4,
    eye: DVec3,
    width: f64,
    height: f64,
}

impl Frame {
    fn new(output: &Output) -> Self {
        let camera = OrbitalCamera::from_params(&output.camera);
        let mvp = camera
            .mvp_matrix(aspect_ratio(output.width, output.height))
            .as_dmat4();
        Self {
            mvp,
            inverse: mvp.inverse(),
            eye: camera.eye_position().as_dvec3(),
            width: f64::from(output.width),
            height: f64::from(output.height),
        }
    }

    /// The point of the sphere at pixel `(x, y)`, x right and y down.
    fn hit(&self, x: f64, y: f64) -> Option<DVec3> {
        let ndc = DVec2::new(2.0 * x / self.width - 1.0, 1.0 - 2.0 * y / self.height);
        let near = self.inverse.project_point3(ndc.extend(0.0));
        let far = self.inverse.project_point3(ndc.extend(1.0));
        let dir = (far - near).normalize();
        let b = near.dot(dir);
        let disc = b * b - (near.length_squared() - 1.0);
        (disc >= 0.0).then(|| near + dir * (-b - disc.sqrt()))
    }

    fn ndc(&self, p: DVec3) -> Option<DVec2> {
        let clip = self.mvp * p.extend(1.0);
        (clip.w > 0.0).then(|| DVec2::new(clip.x / clip.w, clip.y / clip.w))
    }

    /// The angle from the point under the eye to the sphere's horizon.
    fn horizon(&self) -> f64 {
        (1.0 / self.eye.length()).acos()
    }

    /// The level the rule asks for at pixel `(x, y)`, measured from the
    /// pixel's own footprint on the face: the coarsest level, the floor
    /// included, whose texel covers at most `threshold` pixels as the
    /// sampler's level of detail counts them, along its longest side or,
    /// where the texel is more elongated than `anisotropy` covers, along
    /// its shortest times the anisotropy. `None` off the globe and where
    /// a neighbor pixel lands on another face.
    fn needed(&self, x: f64, y: f64, threshold: f64, anisotropy: u16) -> Option<(DVec3, u8)> {
        let point = self.hit(x, y)?;
        let warped = |p: DVec3| {
            let (face, s, t) = cube::locate(p);
            (face, DVec2::new(s, t))
        };
        let (face, at) = warped(point);
        let (right_face, right) = warped(self.hit(x + 1.0, y)?);
        let (down_face, down) = warped(self.hit(x, y + 1.0)?);
        if right_face != face || down_face != face {
            return None;
        }
        let (step_x, step_y) = (right - at, down - at);
        let (xx, xy, yy) = (
            step_x.length_squared(),
            step_x.dot(step_y),
            step_y.length_squared(),
        );
        let root = (0.25 * (xx - yy) * (xx - yy) + xy * xy).sqrt();
        let shortest = (f64::midpoint(xx, yy) - root).max(0.0).sqrt();
        let longest = (f64::midpoint(xx, yy) + root).sqrt();
        let counted = (1.0 / shortest).min(f64::from(anisotropy) / longest);
        let mut level = floor();
        let mut size = GEOMETRY.floor;
        for finer in GEOMETRY.level_sizes() {
            if 2.0 / f64::from(size) * counted <= threshold {
                break;
            }
            level = Geometry::level_of(finer);
            size = finer;
        }
        Some((point, level))
    }
}

/// Cameras over a face center, the pole, a cube corner and elsewhere, a
/// panned, tilted and turned one, at both ends of the zoom and between,
/// through three lenses, one along the limb, and wide lenses turned far
/// off the globe's center, where the perspective's stretch off the lens
/// axis and the depth across a tile matter most.
fn cameras() -> Vec<CameraParams> {
    let mut cameras = Vec::new();
    for distance in [1.5, 2.2, 3.5, 5.76, 8.0, 11.5, 20.0, 80.0] {
        for (longitude, latitude) in [(0.0, 0.0), (10.0, 89.9), (45.0, 35.26), (-100.0, -50.0)] {
            cameras.push(camera(longitude, latitude, distance));
        }
        let mut turned = camera(120.0, 20.0, distance);
        turned.offset_x = 0.3;
        turned.offset_y = -0.2;
        turned.tilt_deg = 35.0;
        turned.yaw_deg = 20.0;
        turned.pitch_deg = -15.0;
        cameras.push(turned);
        for fov_deg in [10.0, 60.0] {
            cameras.push(CameraParams {
                fov_deg,
                ..camera(30.0, -20.0, distance)
            });
        }
    }
    let mut limb = camera(0.0, 0.0, 1.5);
    limb.yaw_deg = 90.0;
    cameras.push(limb);
    for (longitude, latitude, yaw_deg, pitch_deg, fov_deg, distance) in [
        (0.0, 0.0, 0.0, 90.0, 120.0, 1.9),
        (0.0, 0.0, 90.0, 90.0, 120.0, 2.2),
        (45.0, 35.26, 90.0, 90.0, 120.0, 3.0),
        (-20.0, 15.0, 90.0, 90.0, 120.0, 1.5),
        (-20.0, 15.0, 90.0, 0.0, 20.0, 19.0),
        (-20.0, 15.0, 60.0, 45.0, 90.0, 1.7),
        (-20.0, 15.0, -45.0, 70.0, 60.0, 3.5),
    ] {
        cameras.push(CameraParams {
            yaw_deg,
            pitch_deg,
            fov_deg,
            ..camera(longitude, latitude, distance)
        });
    }
    cameras
}

/// Every pixel is drawn from a tile at least as fine as its own footprint
/// asks for: the cap at its cell reaches that level and the set holds the
/// tile of the cap's level there, in view. The descent's bounds are the
/// only thing between the two, so this is what says they err the right
/// way.
#[test]
fn every_pixel_gets_the_level_its_footprint_asks_for() {
    for (camera, cpu_adapter) in cameras()
        .into_iter()
        .flat_map(|camera| [(camera, false), (camera, true)])
    {
        let output = uhd(camera);
        let wanted = SHIPPED.wanted(&Request {
            anisotropy: anisotropy(cpu_adapter),
            ..request(&[output], &everything)
        });
        let tiles = in_view(&wanted);
        let frame = Frame::new(&output);
        let stride = 24.0;
        let mut y = 0.5;
        while y < frame.height {
            let mut x = 0.5;
            while x < frame.width {
                let needed = frame.needed(x, y, THRESHOLD_PX, anisotropy(cpu_adapter));
                if let Some((p, needed)) = needed {
                    let (face, row, col) = cell(p);
                    let capped = wanted.cap.at(face, row, col);
                    assert!(
                        capped >= needed,
                        "{camera:?} on a CPU adapter {cpu_adapter}: pixel ({x}, {y}) needs level {needed}, \
                         its cell is capped at {capped}"
                    );
                    if capped > floor() {
                        let id = TileId {
                            pack: PackKind::Day(4),
                            key: covering(p, capped),
                        };
                        assert!(
                            tiles.contains(&id),
                            "{camera:?}: pixel ({x}, {y}) has no {id:?} in view"
                        );
                    }
                }
                x += stride;
            }
            y += stride;
        }
    }
}

/// Every wanted tile reaches in front of the horizon, and lies partly in
/// the frame, or for the margin within its reach of it.
#[test]
fn nothing_out_of_reach_is_wanted() {
    for camera in cameras() {
        let output = uhd(camera);
        let frame = Frame::new(&output);
        let eye = frame.eye.normalize();
        for tile in &want(&[output]).tiles {
            let points: Vec<DVec3> = samples(tile.id.key, 16).collect();
            let spacing = points[0].angle_between(points[1]);
            let near_side: Vec<DVec3> = points
                .iter()
                .copied()
                .filter(|p| p.angle_between(eye) <= mesh_horizon(frame.eye.length()) + spacing)
                .collect();
            assert!(
                !near_side.is_empty(),
                "{camera:?}: {:?} lies wholly beyond the horizon",
                tile.id
            );
            let corners: Vec<DVec2> = samples(tile.id.key, 1)
                .filter_map(|p| frame.ndc(p))
                .collect();
            let extent = corners
                .iter()
                .flat_map(|a| corners.iter().map(move |b| a.distance(*b)))
                .fold(0.0, f64::max);
            let reach = if tile.margin {
                extent * 2.0f64.mul_add(MARGIN_TILES, 2.0)
            } else {
                extent
            };
            let near_frame = near_side
                .iter()
                .filter_map(|&p| frame.ndc(p))
                .any(|ndc| ndc.x.abs() <= 1.0 + reach && ndc.y.abs() <= 1.0 + reach);
            assert!(
                near_frame,
                "{camera:?}: {:?} (margin {}) is more than {reach} from the frame",
                tile.id, tile.margin
            );
        }
    }
}

#[test]
fn the_set_is_the_same_whoever_computes_it() {
    let outputs = [uhd(camera(45.0, 35.26, 5.0)), uhd(camera(-60.0, 10.0, 9.0))];
    let first = want(&outputs);
    assert_eq!(want(&outputs), first);
    assert_eq!(
        Residency::new(GEOMETRY).wanted(&request(&outputs, &everything)),
        first
    );
}

/// A camera over the center of +Z close in sees only +Z, all of it at the
/// finest level, and orders it from the middle of the frame out.
#[test]
fn a_face_on_view_wants_its_face_from_the_middle_out() {
    let output = uhd(camera(0.0, 0.0, 1.5));
    let wanted = want(&[output]);
    assert_ne!(wanted.tiles, [] as [WantedTile; 0]);
    for tile in &wanted.tiles {
        assert_eq!(tile.id.key.face, 4, "{:?}", tile.id);
        assert_eq!(tile.id.key.level, finest(), "{:?}", tile.id);
        assert_eq!(tile.id.pack, PackKind::Day(4));
    }
    let middle = TileId {
        pack: PackKind::Day(4),
        key: covering(DVec3::Z, finest()),
    };
    assert!(in_view(&wanted).contains(&middle));

    let frame = Frame::new(&output);
    let distances: Vec<f64> = wanted
        .tiles
        .iter()
        .filter(|tile| !tile.margin)
        .map(|tile| {
            let ndc = frame.ndc(center_of(tile.id.key)).expect("in front");
            (ndc.x * frame.width / frame.height).hypot(ndc.y)
        })
        .collect();
    assert!(
        distances.windows(2).all(|pair| pair[0] <= pair[1] + 1e-6),
        "center outward: {distances:?}"
    );
    let first_margin = wanted
        .tiles
        .iter()
        .position(|tile| tile.margin)
        .expect("a ring around the frame");
    assert!(
        wanted.tiles[first_margin..].iter().all(|tile| tile.margin),
        "the margin comes last"
    );
}

/// Over the north pole the pole is the middle of +Y, where four tiles
/// meet, and nothing sets it apart from any other point.
#[test]
fn over_the_pole_the_four_tiles_that_meet_there_are_wanted() {
    let wanted = want(&[uhd(camera(0.0, 89.9, 1.5))]);
    let tiles = in_view(&wanted);
    let half = u16::try_from(GEOMETRY.face / GEOMETRY.tile / 2).unwrap();
    for (row, col) in [
        (half - 1, half - 1),
        (half - 1, half),
        (half, half - 1),
        (half, half),
    ] {
        let id = TileId {
            pack: PackKind::Day(4),
            key: TileKey {
                level: finest(),
                face: 2,
                row,
                col,
            },
        };
        assert!(tiles.contains(&id), "{id:?}");
    }
    assert!(wanted.tiles.iter().all(|tile| tile.id.key.face == 2));
}

/// Looking along the limb close in, the tiles reach out to the horizon on
/// the near side and stop there.
#[test]
fn a_limb_on_view_reaches_the_horizon_and_stops() {
    let mut limb = camera(0.0, 0.0, 1.5);
    limb.yaw_deg = 90.0;
    let output = uhd(limb);
    let frame = Frame::new(&output);
    let eye = frame.eye.normalize();
    let right = frame.hit(frame.width - 1.0, frame.height / 2.0);
    assert!(right.is_none(), "the right edge of the frame is sky");
    let straddles = |key: TileKey| {
        let (nearest, farthest) = samples(key, 16)
            .map(|p| p.angle_between(eye))
            .fold((f64::INFINITY, 0.0_f64), |(lo, hi), angle| {
                (lo.min(angle), hi.max(angle))
            });
        nearest <= frame.horizon() && frame.horizon() <= farthest
    };
    let wanted = want(&[output]);
    let reaching = wanted.in_view().filter(|id| straddles(id.key)).count();
    assert!(reaching > 0, "some tile reaches the horizon");
}

/// At the near end of the zoom the frame covers a small patch at the
/// finest level; at the far end the floor serves the whole disk.
#[test]
fn the_two_ends_of_the_zoom() {
    let near = want(&[uhd(camera(20.0, 10.0, 1.5))]);
    assert_ne!(near.tiles, [] as [WantedTile; 0]);
    assert!(near.tiles.iter().all(|tile| tile.id.key.level == finest()));
    let disk = want(&[uhd(camera(20.0, 10.0, 5.0))]);
    assert!(
        in_view(&near).len() < in_view(&disk).len(),
        "the full disk wants more than a patch of it"
    );

    let far = want(&[uhd(camera(20.0, 10.0, 80.0))]);
    assert!(far.tiles.is_empty(), "{} tiles", far.tiles.len());
    assert_eq!(far.cap, CellLevels::uniform(&GEOMETRY, floor()));
}

/// Two outputs want each tile either wants, once, and each cell at the
/// finer of the two levels.
#[test]
fn two_outputs_want_the_union_once() {
    let a = uhd(camera(0.0, 0.0, 4.0));
    let b = Output {
        width: 1920,
        height: 1080,
        ..uhd(camera(70.0, 20.0, 7.0))
    };
    let (alone_a, alone_b, both) = (want(&[a]), want(&[b]), want(&[a, b]));
    let ids: Vec<TileId> = both.tiles.iter().map(|tile| tile.id).collect();
    let unique: HashSet<TileId> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "no tile twice");
    let union: HashSet<TileId> = in_view(&alone_a)
        .union(&in_view(&alone_b))
        .copied()
        .collect();
    assert_eq!(in_view(&both), union);
    for face in 0..6 {
        for row in 0..both.cap.cells() {
            for col in 0..both.cap.cells() {
                assert_eq!(
                    both.cap.at(face, row, col),
                    alone_a
                        .cap
                        .at(face, row, col)
                        .max(alone_b.cap.at(face, row, col))
                );
            }
        }
    }
}

/// An output's own cap is the one a request of it alone gives, and the
/// set's joint cap is the finest of them; a smaller output with the same
/// camera is capped coarser than the joint cap where it needs less.
#[test]
fn each_output_has_a_cap_of_its_own() {
    let export = Output {
        export: true,
        ..uhd(camera(20.0, 10.0, 5.0))
    };
    let preview = Output {
        width: 1280,
        height: 720,
        export: false,
        ..export
    };
    let both = want(&[preview, export]);
    let caps = [preview, export].map(|output| SHIPPED.cap(&output, finest(), anisotropy(false)));
    assert_eq!(caps[0], want(&[preview]).cap);
    assert_eq!(caps[1], want(&[export]).cap);
    let mut coarser = 0;
    for face in 0..6 {
        for row in 0..both.cap.cells() {
            for col in 0..both.cap.cells() {
                let (small, large) = (caps[0].at(face, row, col), caps[1].at(face, row, col));
                assert_eq!(both.cap.at(face, row, col), small.max(large));
                coarser += usize::from(small < large);
            }
        }
    }
    assert!(
        coarser > 0,
        "the smaller output is capped as the larger one is"
    );
    assert_eq!(
        SHIPPED.cap(&export, floor(), anisotropy(false)),
        CellLevels::uniform(&GEOMETRY, floor()),
        "a setting that allows no tile caps every cell at the floor"
    );
}

/// A pending export's tiles in view come before every other output's.
#[test]
fn an_export_comes_first() {
    let preview = uhd(camera(0.0, 0.0, 3.0));
    let export = Output {
        export: true,
        ..uhd(camera(180.0, 0.0, 3.0))
    };
    let wanted = want(&[preview, export]);
    let behind = |tile: &WantedTile| center_of(tile.id.key).z < 0.0;
    let exported = wanted.tiles.iter().take_while(|tile| behind(tile)).count();
    assert!(exported > 0);
    assert!(
        wanted.tiles[exported..]
            .iter()
            .all(|tile| !behind(tile) || tile.margin),
        "the export's tiles in view lead"
    );
}

/// Where the view mixes the two levels, a drag's coarser threshold asks
/// for far fewer tiles and keeps the cap where the 1 px rule has it, and a
/// drag's rate adds a lead ahead of it.
#[test]
fn a_drag_asks_for_less_and_leads_ahead() {
    let outputs = [uhd(camera(0.0, 0.0, 7.0))];
    let still = want(&outputs);
    let held = SHIPPED.wanted(&Request {
        drag: Some(Drag {
            longitude_rate: 0.0,
            latitude_rate: 0.0,
        }),
        ..request(&outputs, &everything)
    });
    let (still_count, held_count) = (in_view(&still).len(), in_view(&held).len());
    assert!(
        held_count * 3 <= still_count * 2,
        "a drag wants {held_count} in view against {still_count}"
    );
    assert_eq!(held.cap, still.cap, "the cap stays at 1 px");

    let east = SHIPPED.wanted(&Request {
        drag: Some(Drag {
            longitude_rate: 100.0,
            latitude_rate: 0.0,
        }),
        ..request(&outputs, &everything)
    });
    let before: HashSet<TileId> = held.tiles.iter().map(|tile| tile.id).collect();
    let lead: Vec<&WantedTile> = east
        .tiles
        .iter()
        .filter(|tile| !before.contains(&tile.id))
        .collect();
    assert!(!lead.is_empty(), "the lead adds tiles");
    for tile in lead {
        assert!(tile.margin, "{:?} is lead, not view", tile.id);
        assert!(
            center_of(tile.id.key).x > 0.0,
            "{:?} lies east, ahead of the drag",
            tile.id
        );
    }
}

#[test]
fn the_resolution_labels_name_their_levels() {
    assert_eq!(finest_level(8192), 11);
    assert_eq!(finest_level(4096), 10);
    assert_eq!(finest_level(2048), 9);
}

/// Each resolution setting stops the descent at its level, and the one at
/// the floor's asks for nothing.
#[test]
fn each_resolution_stops_at_its_level() {
    let outputs = [uhd(camera(-30.0, 40.0, 3.0))];
    for finest in [finest(), finest() - 1, floor()] {
        let wanted = SHIPPED.wanted(&Request {
            finest,
            ..request(&outputs, &everything)
        });
        if finest == floor() {
            assert_eq!(wanted.tiles, [] as [WantedTile; 0]);
            assert_eq!(wanted.cap, CellLevels::uniform(&GEOMETRY, floor()));
            continue;
        }
        assert!(
            wanted.tiles.iter().all(|tile| tile.id.key.level <= finest),
            "level {finest}"
        );
        let at_finest = wanted
            .tiles
            .iter()
            .filter(|tile| tile.id.key.level == finest)
            .count();
        assert!(
            at_finest * 2 > wanted.tiles.len(),
            "level {finest}: most of this view wants the finest allowed"
        );
    }
}

/// A tile with no blob is never wanted, and the cap at its cells stays
/// what the rule gives, since the page table draws it from the index.
#[test]
fn a_tile_without_a_blob_is_never_wanted() {
    let outputs = [uhd(camera(10.0, 5.0, 5.0))];
    let all = want(&outputs);
    let ocean: HashSet<TileKey> = all
        .tiles
        .iter()
        .map(|tile| tile.id.key)
        .filter(|key| (key.row + key.col) % 3 == 0)
        .collect();
    let stored = |id: TileId| !ocean.contains(&id.key);
    let some = SHIPPED.wanted(&request(&outputs, &stored));
    assert!(!ocean.is_empty());
    assert!(some.tiles.iter().all(|tile| !ocean.contains(&tile.id.key)));
    assert_eq!(some.tiles.len() + ocean.len(), all.tiles.len());
    assert_eq!(some.cap, all.cap);
}

/// The month ahead wants its day tiles in view after everything the month
/// in force wants, the margin included, and moves nothing before them:
/// what is in view, its order and the cap stay the month in force's.
#[test]
fn the_month_ahead_comes_last_with_its_day_tiles_in_view() {
    let outputs = [uhd(camera(10.0, 5.0, 2.5))];
    let now = want(&outputs);
    let ahead = SHIPPED.wanted(&Request {
        ahead: Some(5),
        ..request(&outputs, &everything)
    });
    let in_view: Vec<TileId> = now.in_view().collect();
    assert!(
        now.tiles.len() > in_view.len(),
        "the premise: a view with a margin"
    );
    assert_eq!(ahead.tiles[..now.tiles.len()], now.tiles[..]);
    assert_eq!(ahead.cap, now.cap);
    assert_eq!(ahead.in_view().collect::<Vec<_>>(), in_view);

    let extra = &ahead.tiles[now.tiles.len()..];
    let mut keys: Vec<TileKey> = extra.iter().map(|tile| tile.id.key).collect();
    keys.sort_unstable();
    let mut expected: Vec<TileKey> = in_view.iter().map(|id| id.key).collect();
    expected.sort_unstable();
    assert_eq!(keys, expected, "every day tile in view, once");
    assert!(
        extra
            .iter()
            .all(|tile| tile.margin && tile.id.pack == PackKind::Day(5))
    );

    let unchanged = |ahead: Option<usize>, surfaces, stored: &dyn Fn(TileId) -> bool| {
        let with = SHIPPED.wanted(&Request {
            ahead,
            surfaces,
            ..request(&outputs, stored)
        });
        let without = SHIPPED.wanted(&Request {
            surfaces,
            ..request(&outputs, stored)
        });
        with == without
    };
    assert!(
        unchanged(Some(4), Surfaces::Day, &everything),
        "the month in force"
    );
    assert!(
        unchanged(Some(5), Surfaces::Night, &everything),
        "no day drawn"
    );
    assert!(
        unchanged(Some(5), Surfaces::Day, &|id| id.pack != PackKind::Day(5)),
        "no pack of the month ahead"
    );
}

/// In blend mode the night is wanted where the terminator lets it show and
/// the day where the sun reaches, so a view across the terminator wants
/// both, and noon and midnight one each.
#[test]
fn the_blend_wants_each_surface_where_it_shows() {
    let width = 0.1;
    let blend = |longitude: f32, distance: f32| {
        let outputs = [uhd(camera(longitude, 0.0, distance))];
        SHIPPED.wanted(&Request {
            surfaces: Surfaces::Blend {
                sun: Vec3::X,
                terminator_width: width,
                diffuse: None,
            },
            ..request(&outputs, &everything)
        })
    };
    let count = |wanted: &Wanted, pack: PackKind| {
        wanted
            .tiles
            .iter()
            .filter(|tile| tile.id.pack == pack)
            .count()
    };
    let noon = blend(90.0, 2.0);
    assert!(count(&noon, PackKind::Day(4)) > 0);
    assert_eq!(count(&noon, PackKind::Night), 0);
    let midnight = blend(-90.0, 2.0);
    assert_eq!(count(&midnight, PackKind::Day(4)), 0);
    assert!(count(&midnight, PackKind::Night) > 0);
    let dusk = blend(0.0, 3.0);
    assert!(count(&dusk, PackKind::Day(4)) > 0 && count(&dusk, PackKind::Night) > 0);
    let width = f64::from(width);
    for tile in &dusk.tiles {
        let (lowest, highest) = samples(tile.id.key, 8)
            .map(|p| p.x)
            .fold((1.0_f64, -1.0_f64), |(lo, hi), x| (lo.min(x), hi.max(x)));
        if tile.id.pack == PackKind::Night {
            assert!(lowest < width + 1e-6, "{:?}", tile.id);
        } else {
            assert!(highest > -width - 1e-6, "{:?}", tile.id);
        }
    }

    let night_alone = SHIPPED.wanted(&Request {
        surfaces: Surfaces::Night,
        ..request(&[uhd(camera(90.0, 0.0, 3.0))], &everything)
    });
    assert_ne!(night_alone.tiles, [] as [WantedTile; 0]);
    assert!(
        night_alone
            .tiles
            .iter()
            .all(|tile| tile.id.pack == PackKind::Night)
    );
}

/// The small fixture geometry is measured from its own sizes: a camera
/// that sees its coarse texels large gets its finest level everywhere.
#[test]
fn a_small_geometry_is_measured_from_its_own_sizes() {
    let fixture = Residency::new(FIXTURE);
    let outputs = [uhd(camera(0.0, 0.0, 3.0))];
    let wanted = fixture.wanted(&Request {
        finest: Geometry::level_of(FIXTURE.face),
        ..request(&outputs, &everything)
    });
    let levels: HashMap<u8, usize> =
        wanted
            .tiles
            .iter()
            .fold(HashMap::new(), |mut counts, tile| {
                *counts.entry(tile.id.key.level).or_default() += 1;
                counts
            });
    assert_eq!(
        levels.keys().copied().collect::<Vec<_>>(),
        [Geometry::level_of(FIXTURE.face)]
    );
    assert_eq!(wanted.cap.cells(), FIXTURE.face / FIXTURE.tile);
}
/// With diffuse shading the shaded day is held at or above
/// `min(night, day)` wherever the shading darkens it, so the night decides
/// pixels on the day side up the ramp and has to be there.
#[test]
fn with_diffuse_shading_the_night_is_wanted_up_the_ramp() {
    let outputs = [uhd(camera(30.0, 0.0, 2.0))];
    let (width, ramp) = (0.1, 0.9);
    let blend = |diffuse: Option<Diffuse>| {
        SHIPPED.wanted(&Request {
            surfaces: Surfaces::Blend {
                sun: Vec3::X,
                terminator_width: width,
                diffuse,
            },
            ..request(&outputs, &everything)
        })
    };
    let nights = |wanted: &Wanted| -> HashSet<TileKey> {
        wanted
            .tiles
            .iter()
            .filter(|tile| tile.id.pack == PackKind::Night)
            .map(|tile| tile.id.key)
            .collect()
    };
    let shaded = blend(Some(Diffuse { floor: 0.7, ramp }));
    let night = nights(&shaded);
    let mut darkened = 0;
    for tile in shaded.tiles.iter().filter(|tile| !tile.margin) {
        let lowest = samples(tile.id.key, 8).map(|p| p.x).fold(1.0_f64, f64::min);
        if tile.id.pack != PackKind::Night && lowest < f64::from(ramp) {
            darkened += 1;
            assert!(
                night.contains(&tile.id.key),
                "{:?} is darkened by the shading, so its night shows",
                tile.id
            );
        }
    }
    assert!(darkened > 0);
    let unshaded = nights(&blend(None));
    assert!(unshaded.len() < night.len());
    let flat = nights(&blend(Some(Diffuse { floor: 1.0, ramp })));
    assert_eq!(flat, unshaded, "a floor of 1 darkens nothing");
}

/// Where the view mixes the two levels, the tiles in view come largest
/// deficit first, whatever their distance from the middle.
#[test]
fn the_largest_deficit_comes_first() {
    let wanted = want(&[uhd(camera(0.0, 0.0, 7.0))]);
    let deficits: Vec<u8> = wanted
        .tiles
        .iter()
        .filter(|tile| !tile.margin)
        .map(|tile| tile.deficit)
        .collect();
    assert!(
        deficits.contains(&1) && deficits.contains(&2),
        "{deficits:?}"
    );
    assert!(
        deficits.windows(2).all(|pair| pair[0] >= pair[1]),
        "{deficits:?}"
    );
    for tile in &wanted.tiles {
        assert_eq!(tile.deficit, tile.id.key.level - floor());
    }
}

/// The globe's mesh shows fragments up to the mesh's own horizon, a little
/// past the sphere's, and the descent keeps every tile a front-facing facet
/// in the frame reaches into.
#[test]
fn the_mesh_horizon_holds_every_facet_the_eye_sees() {
    let mesh = crate::geometry::sphere::generate_uv_sphere(GLOBE_STACKS, GLOBE_SECTORS);
    let vertex = |i: u32| DVec3::from(mesh.vertices[i as usize].position.map(f64::from));
    for (longitude, latitude, distance) in [(0.0, 0.0, 1.5), (37.0, 61.0, 3.0), (-120.0, -5.0, 9.0)]
    {
        let output = uhd(camera(longitude, latitude, distance));
        let frame = Frame::new(&output);
        let eye = frame.eye;
        let lens = Lens::new(
            &output.camera,
            output.width,
            output.height,
            0.0,
            anisotropy(false),
        )
        .expect("outside the globe");
        let horizon = frame.horizon();
        let reach = mesh_horizon(eye.length());
        let root = &SHIPPED.levels[0];
        let mut farthest: f64 = 0.0;
        for triangle in mesh.indices.chunks(3) {
            let [a, b, c] = [triangle[0], triangle[1], triangle[2]].map(vertex);
            let facing = (b - a).cross(c - a);
            if facing.length() < 1e-9 || facing.dot(eye - a) <= 0.0 {
                continue;
            }
            for corner in [a, b, c] {
                let angle = corner.normalize().angle_between(eye.normalize());
                farthest = farthest.max(angle);
                assert!(
                    angle <= reach + 1e-6,
                    "a facet reaches {angle} past {reach}"
                );
                let in_frame = frame
                    .ndc(corner)
                    .is_some_and(|ndc| ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0);
                if angle > horizon && in_frame {
                    let key = covering(corner.normalize(), root.level);
                    let shape = &root.shapes[root.index(
                        usize::from(key.face),
                        u32::from(key.row),
                        u32::from(key.col),
                    )];
                    assert!(
                        lens.classify(shape).is_some(),
                        "{key:?} holds a facet in view past the sphere's horizon"
                    );
                }
            }
        }
        assert!(
            farthest - horizon > 0.5 * (reach - horizon),
            "the facets reach {} past the sphere's horizon, the allowance is {}",
            farthest - horizon,
            reach - horizon
        );
    }
}

/// A pending export is published once its set at 1 px is resident, so a
/// drag elsewhere does not coarsen what its own view asks for.
#[test]
fn an_export_keeps_the_one_pixel_threshold_during_a_drag() {
    let preview = uhd(camera(180.0, 0.0, 7.0));
    let export = Output {
        export: true,
        ..uhd(camera(0.0, 0.0, 7.0))
    };
    let near_side = |wanted: &Wanted| -> HashSet<TileId> {
        wanted
            .in_view()
            .filter(|id| center_of(id.key).z > 0.0)
            .collect()
    };
    let alone = near_side(&want(&[Output {
        export: false,
        ..export
    }]));
    let dragged = SHIPPED.wanted(&Request {
        drag: Some(Drag {
            longitude_rate: 40.0,
            latitude_rate: 0.0,
        }),
        ..request(&[preview, export], &everything)
    });
    assert_eq!(near_side(&dragged), alone);
    let far_side = |wanted: &Wanted| {
        wanted
            .in_view()
            .filter(|id| center_of(id.key).z < 0.0)
            .count()
    };
    assert!(
        far_side(&dragged) < far_side(&want(&[preview])),
        "the preview itself drags at the coarser threshold"
    );
}

/// The order from the middle out counts only the outputs that see a tile:
/// an output on the far side, which projects the tile through the globe
/// near its own middle, changes nothing.
#[test]
fn an_output_that_cannot_see_a_tile_does_not_rank_it() {
    let near = uhd(camera(0.0, 0.0, 3.0));
    let far = uhd(camera(180.0, 0.0, 3.0));
    let alone: Vec<TileId> = want(&[near]).in_view().collect();
    let seen: HashSet<TileId> = alone.iter().copied().collect();
    let both: Vec<TileId> = want(&[near, far])
        .in_view()
        .filter(|id| seen.contains(id))
        .collect();
    assert_eq!(both, alone);
}

/// Where a texel's projection is more elongated than the sampler's
/// anisotropy covers, the level follows its shorter side, so a CPU
/// adapter's sampler, which has none, asks for fewer fine tiles.
#[test]
fn a_sampler_without_anisotropy_asks_for_coarser_tiles() {
    let outputs = [uhd(camera(20.0, 30.0, 8.0))];
    let count = |cpu_adapter: bool| {
        SHIPPED
            .wanted(&Request {
                anisotropy: anisotropy(cpu_adapter),
                ..request(&outputs, &everything)
            })
            .tiles
            .iter()
            .filter(|tile| tile.id.key.level == finest())
            .count()
    };
    let (gpu, cpu) = (count(false), count(true));
    assert!(
        cpu * 2 < gpu,
        "{cpu} finest tiles on a CPU adapter against {gpu}"
    );
}
/// A tile whose cap reaches over the mesh's horizon while the tile itself
/// does not is dropped: the cap is a circle round the tile's corners, and
/// the tile's edges, great circle arcs, stay inside it.
#[test]
fn the_horizon_drops_a_tile_only_its_cap_reaches_over() {
    let output = uhd(camera(10.0, 20.0, 2.0));
    let lens = Lens::new(
        &output.camera,
        output.width,
        output.height,
        MARGIN_TILES,
        anisotropy(false),
    )
    .expect("outside the globe");
    let eye = lens.eye_dir;
    let reach = mesh_horizon(lens.distance);
    let mut dropped = 0;
    for level in &SHIPPED.levels {
        for (index, shape) in level.shapes.iter().enumerate() {
            let points: Vec<DVec3> = samples(level.key(index), 32).collect();
            let spacing = points[0].angle_between(points[1]);
            let nearest = points
                .iter()
                .map(|p| p.angle_between(eye))
                .fold(f64::INFINITY, f64::min);
            let exact = shape.nearest_cos(eye).clamp(-1.0, 1.0).acos();
            let cap = shape.center.angle_between(eye) - shape.cos_radius.acos();
            assert!(
                exact <= nearest + 1e-9 && nearest - exact <= spacing,
                "{:?}: nearest {exact} against {nearest} sampled",
                level.key(index)
            );
            if cap < reach && nearest > reach + 1e-3 {
                assert!(lens.classify(shape).is_none(), "{:?}", level.key(index));
                dropped += 1;
            }
        }
    }
    assert!(dropped > 0, "no tile here had a cap past its edges");
}

/// A large tile at the edge of a wide lens is stretched by the
/// perspective more than its center suggests, so the footprint bound
/// holds at every point of the tile and not only at its middle.
#[test]
fn a_large_tile_at_the_edge_of_a_wide_lens_is_bounded_at_every_point() {
    const STEPS: i32 = 16;
    let texel = 1.0 / 512.0;
    let mut checked = 0;
    for (longitude, latitude, distance, fov) in [
        (0.0, 0.0, 3.0, 100.0),
        (30.0, 20.0, 1.5, 140.0),
        (-70.0, -35.0, 6.0, 170.0),
        (120.0, 60.0, 2.0, 120.0),
    ] {
        let mut wide = camera(longitude, latitude, distance);
        wide.fov_deg = fov;
        let lens = Lens::new(&wide, UHD.0, UHD.1, MARGIN_TILES, 1000).expect("a lens");
        for face in 0..FACES {
            for (s, t) in [
                ([-1.0, 1.0], [-1.0, 1.0]),
                ([-1.0, 0.0], [-1.0, 0.0]),
                ([0.0, 1.0], [-1.0, 0.0]),
                ([-1.0, 0.0], [0.0, 1.0]),
                ([0.0, 1.0], [0.0, 1.0]),
            ] {
                let shape = Shape::new(face, s, t);
                if lens.classify(&shape).is_none() {
                    continue;
                }
                let bound = lens.texel_px(&shape, texel);
                for i in 0..=STEPS {
                    for j in 0..=STEPS {
                        let along = |r: [f64; 2], k: i32| {
                            r[0] + (r[1] - r[0]) * f64::from(k) / f64::from(STEPS)
                        };
                        let dir = cube::direction(face, along(s, i), along(t, j)).normalize();
                        let seen = lens.view.transform_point3(dir);
                        let depth = -seen.z;
                        if depth <= 0.0 || dir.dot(lens.eye_dir) < 1.0 / lens.distance {
                            continue;
                        }
                        let off_axis = seen.x.hypot(seen.y) / depth;
                        let footprint =
                            lens.focal * off_axis.hypot(1.0) / depth * shape.stretch * texel;
                        assert!(
                            bound >= footprint * (1.0 - 1e-9),
                            "camera {longitude} {latitude} {distance} {fov}, face {face} {s:?} {t:?}: bound {bound} under {footprint}"
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 1000, "only {checked} points were in view");
}
