//! `FBORenderTrees`: trees drawn every frame as billboards through a 3D
//! camera (`vboRenderer_PositionColorUV` with a per-run `userDepth`), with
//! `DepthStagger` keeping overlapping billboards on the same diagonal at
//! distinct depths. Recording trees into chunk textures
//! (`FBORenderChunkCamera`) is not ported; the original draws trees in the
//! per-frame pass.

use std::collections::HashMap;

use pz_render::iso::{self, fastfloor, x_to_screen};
use pz_render::{gl, DrawCmd, Texture};

use crate::chunk::{JUMBO_L_WIDTH, JUMBO_XL_WIDTH, JUMBO_XXL_WIDTH};
use crate::Camera;

/// `Core.scale`.
fn core_scale() -> f32 {
    (std::f64::consts::SQRT_2 / 2.0 / 10.0) as f32 / 1.5
}

/// A column-major 4x4 matrix with JOML's post-multiplying operations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub fn identity() -> Self {
        let mut m = [[0.0; 4]; 4];
        for (i, c) in m.iter_mut().enumerate() {
            c[i] = 1.0;
        }
        Mat4(m)
    }

    /// `self * o`.
    pub fn mul_mat(&self, o: &Mat4) -> Mat4 {
        self.mul(o)
    }

    fn mul(&self, o: &Mat4) -> Mat4 {
        // By columns, four numbers at a time.
        let a = &self.0;
        Mat4(o.0.map(|b| std::array::from_fn(|r| a[0][r] * b[0] + a[1][r] * b[1] + a[2][r] * b[2] + a[3][r] * b[3])))
    }

    /// `scaling(s)`.
    pub fn scaling(s: f32) -> Self {
        let mut m = Mat4::identity();
        m.0[0][0] = s;
        m.0[1][1] = s;
        m.0[2][2] = s;
        m
    }

    /// `scale(x, y, z)`.
    pub fn scale(&self, x: f32, y: f32, z: f32) -> Self {
        let mut s = Mat4::identity();
        s.0[0][0] = x;
        s.0[1][1] = y;
        s.0[2][2] = z;
        self.mul(&s)
    }

    /// `rotate(angle, 1, 0, 0)`.
    pub fn rotate_x(&self, a: f32) -> Self {
        let (s, c) = ((a as f64).sin() as f32, (a as f64).cos() as f32);
        let mut r = Mat4::identity();
        r.0[1][1] = c;
        r.0[1][2] = s;
        r.0[2][1] = -s;
        r.0[2][2] = c;
        self.mul(&r)
    }

    /// `rotate(angle, 0, 1, 0)`.
    pub fn rotate_y(&self, a: f32) -> Self {
        let (s, c) = ((a as f64).sin() as f32, (a as f64).cos() as f32);
        let mut r = Mat4::identity();
        r.0[0][0] = c;
        r.0[0][2] = -s;
        r.0[2][0] = s;
        r.0[2][2] = c;
        self.mul(&r)
    }

    /// `rotate(angle, 0, 0, 1)`.
    pub fn rotate_z(&self, a: f32) -> Self {
        let (s, c) = ((a as f64).sin() as f32, (a as f64).cos() as f32);
        let mut r = Mat4::identity();
        r.0[0][0] = c;
        r.0[0][1] = s;
        r.0[1][0] = -s;
        r.0[1][1] = c;
        self.mul(&r)
    }

    /// `translate(x, y, z)`.
    pub fn translate(&self, x: f32, y: f32, z: f32) -> Self {
        let mut t = Mat4::identity();
        t.0[3][0] = x;
        t.0[3][1] = y;
        t.0[3][2] = z;
        self.mul(&t)
    }

    /// `setOrtho(l, r, b, t, n, f)` (GL depth range).
    pub fn ortho(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> Self {
        let mut m = Mat4::identity();
        m.0[0][0] = 2.0 / (r - l);
        m.0[1][1] = 2.0 / (t - b);
        m.0[2][2] = 2.0 / (n - f);
        m.0[3][0] = (r + l) / (l - r);
        m.0[3][1] = (t + b) / (b - t);
        m.0[3][2] = (f + n) / (n - f);
        m
    }

    pub fn transform(&self, p: [f32; 3]) -> [f32; 4] {
        std::array::from_fn(|row| self.0[0][row] * p[0] + self.0[1][row] * p[1] + self.0[2][row] * p[2] + self.0[3][row])
    }
}

/// `DepthStagger`: per diagonal, billboards that overlap on screen get
/// offsets 0, 1, -1, 2, -2, ….
#[derive(Default)]
pub struct DepthStagger {
    billboards: HashMap<i32, Vec<(i32, i32, i32)>>,
}

impl DepthStagger {
    pub fn add_billboard(&mut self, depth: i32, screen_x: i32, width: i32) -> i32 {
        let list = self.billboards.entry(depth).or_default();
        let overlap: Vec<i32> = list.iter().filter(|(x, w, _)| screen_x < x + w && screen_x + width > *x).map(|b| b.2).collect();
        let mut offset = None;
        for i in 0..10 {
            if !overlap.contains(&i) {
                offset = Some(i);
                break;
            }
            if !overlap.contains(&-i) {
                offset = Some(-i);
                break;
            }
        }
        let offset = offset.expect("too much overlap");
        // Newest first, as the original's linked list.
        list.insert(0, (screen_x, width, offset));
        offset
    }
}

/// The stencil value of what the trees in front of the player are seen
/// through.
const SEEN_THROUGH: i32 = 128;
/// How far a tree in front of the player fades away.
const FADED: f32 = 0.05;

/// `IsoCell.StencilArea`: a picture whose opaque part marks where trees are
/// seen through, and where it goes on the offscreen view (left, top, right,
/// bottom).
#[derive(Clone, Debug)]
pub struct SeenThrough {
    pub texture: Texture,
    pub rect: [f32; 4],
}

impl SeenThrough {
    /// `texture` at twice its size around `(x, y)`.
    pub fn around(texture: Texture, x: f32, y: f32) -> Self {
        let (w, h) = (texture.width as f32, texture.height as f32);
        SeenThrough { rect: [x - w, y - h, x + w, y + h], texture }
    }
}

/// How many trees move each on its own.
const SWAYS: usize = 15;

/// One of `ObjectRenderEffects.WIND_EFFECTS_TREES`: how far the wind moves
/// the two top corners of a tree's picture, on its way from one place to
/// the next.
#[derive(Clone, Copy, Debug, Default)]
struct Sway {
    now: [[f32; 2]; 2],
    from: [[f32; 2]; 2],
    to: [[f32; 2]; 2],
    time: f32,
    until: f32,
    gust: bool,
}

/// The trees in the wind (`ObjectRenderEffects.updateStatic`), for the
/// option «doWindSpriteEffects».
#[derive(Clone, Debug)]
pub struct TreeWind {
    sways: [[Sway; SWAYS]; 3],
    seed: u32,
}

impl Default for TreeWind {
    fn default() -> Self {
        TreeWind { sways: [[Sway::default(); SWAYS]; 3], seed: 0x9E37_79B9 }
    }
}

impl TreeWind {
    /// One frame of `getMultiplier()` with a `wind` of 0 to 1 blowing to
    /// the right or to the left.
    pub fn update(&mut self, wind: f32, right: bool, multiplier: f32) {
        // Only the eye notices these.
        let seed = &mut self.seed;
        let mut between = |lo: f32, hi: f32| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            lo + (hi - lo) * (*seed >> 8) as f32 / (1 << 24) as f32
        };
        let side = if right { 1.0 } else { -1.0 };
        // How much each kind leans, shakes, and from what wind.
        for (kind, (lean, shake, still)) in self.sways.iter_mut().zip([(0.6, 0.04, 0.08), (0.3, 0.06, 0.15), (0.15, 0.04, 0.3)]) {
            let wind = ((wind - still) / (1.0 - still)).max(0.0);
            let calm = (1.0 - wind).clamp(0.0, 1.0);
            let strength = 0.6 * wind + 0.4 * wind * wind;
            for s in kind {
                s.time += multiplier;
                if s.time < s.until {
                    // `clerp`: slow at both ends.
                    let t = (1.0 - (s.time / s.until * std::f32::consts::PI).cos()) / 2.0;
                    s.now = std::array::from_fn(|i| std::array::from_fn(|j| s.from[i][j] + (s.to[i][j] - s.from[i][j]) * t));
                    continue;
                }
                s.from = s.to;
                s.time = 0.0;
                s.until = between(20.0 + 100.0 * calm, 70.0 + 200.0 * calm);
                if wind <= 0.01 {
                    s.to = Default::default();
                    continue;
                }
                let x = if s.gust {
                    s.gust = between(0.0, 1.0) <= between(0.0, 0.75 * wind);
                    between(-0.1 + 0.6 * wind, 1.0)
                } else {
                    s.gust = true;
                    between(-0.1, 0.2)
                } * side
                    * lean
                    * strength;
                let mut y = || between(-1.0, 1.0) * (0.01 + shake * strength);
                s.to = [[x, y()], [x, y()]];
            }
        }
    }

    /// How the corners of the tree at `(x, y)` have moved.
    fn at(&self, wind_type: u8, x: i32, y: i32) -> Option<[[f32; 2]; 4]> {
        let kind = self.sways.get(usize::from(wind_type).checked_sub(1)?)?;
        let [left, right] = kind[(x * 7 + y * 4).rem_euclid(SWAYS as i32) as usize].now;
        Some([left, right, [0.0; 2], [0.0; 2]])
    }
}

/// What a frame's player lets the trees in front of them hide
/// (`FBORenderCell.isTranslucentTree`, `IsoTree.render`).
#[derive(Clone, Debug, Default)]
pub struct TreeView {
    /// The pictures drawn by `IsoCell.drawStencilMask`.
    pub masks: Vec<SeenThrough>,
    pub aiming: bool,
    /// In a vehicle: the way it goes, for a player looking `forward`.
    pub driving: Option<[f32; 2]>,
    /// `getRectsBounds()` of the room the player is in (x, y, w, h).
    pub room: Option<[i32; 4]>,
    /// `numNearbyBuildingsRooms != 0`.
    pub near_rooms: bool,
    /// `getThirtyFPSMultiplier()`.
    pub step: f32,
    /// The wind in the trees, with the option on.
    pub wind: Option<TreeWind>,
}

/// Each tree's `fadeAlpha` and `cutawayAlpha`, for the ones that are not as
/// opaque as they can be.
pub type TreeFades = HashMap<(i32, i32, i32), [f32; 2]>;

/// What a tree looks like in this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeLook {
    pub stencil: bool,
    pub fade: f32,
    /// The whole tree gives way (`transparent`), and how much is left of it.
    pub cut: bool,
    pub cutaway: f32,
}

impl TreeView {
    /// `IsoCell.drawStencilMask`.
    pub fn draw_masks(&self, out: &mut Vec<DrawCmd>) {
        if self.masks.is_empty() {
            return;
        }
        out.extend([
            DrawCmd::PushAttrib,
            DrawCmd::GlEnable(gl::STENCIL_TEST),
            DrawCmd::GlEnable(gl::ALPHA_TEST),
            DrawCmd::GlDisable(gl::DEPTH_TEST),
            DrawCmd::DepthMask(false),
            DrawCmd::StencilMask(0xFF),
            DrawCmd::AlphaFunc(gl::GREATER, 0.1),
            DrawCmd::StencilFunc(gl::ALWAYS, SEEN_THROUGH, 0xFF),
            DrawCmd::StencilOp(gl::KEEP, gl::KEEP, gl::REPLACE),
            DrawCmd::ColorMask(false, false, false, false),
        ]);
        let mut dl = pz_render::DrawList::default();
        for m in &self.masks {
            let [x1, y1, x2, y2] = m.rect;
            dl.render(Some(&m.texture), x1, y1, x2 - x1, y2 - y1, pz_render::Rgba(1.0, 1.0, 1.0, 1.0));
        }
        out.append(&mut dl.cmds);
        out.push(DrawCmd::PopAttrib);
    }

    /// `getObjectRenderEffectsToApply()`: what shakes the tree, and the wind
    /// with it.
    pub fn sway(&self, wind_type: u8, x: i32, y: i32, own: Option<[[f32; 2]; 4]>) -> Option<[[f32; 2]; 4]> {
        let Some(wind) = self.wind.as_ref().and_then(|w| w.at(wind_type, x, y)) else { return own };
        let own = own.unwrap_or_default();
        Some(std::array::from_fn(|i| std::array::from_fn(|j| wind[i][j] + own[i][j])))
    }

    /// `FBORenderCell.isTranslucentTree`, for a tree on `(x, y, z)`.
    fn in_front(&self, cam: &Camera, x: i32, y: i32, z: i32) -> bool {
        if !(self.aiming || self.driving.is_some() || x >= fastfloor(cam.x) && y >= fastfloor(cam.y)) {
            return false;
        }
        let sx = x_to_screen(x as f32, y as f32) - cam.off_x as f32;
        let sy = iso::y_to_screen(x as f32, y as f32, z as f32, 0) - cam.off_y as f32;
        self.masks.iter().any(|m| sx + 64.0 > m.rect[0] && sx - 64.0 < m.rect[2] && sy + 64.0 > m.rect[1] && sy - 192.0 < m.rect[3])
    }

    /// Whether a very big tree gives way altogether, trunk aside: `sees`
    /// tells if the player sees a square next to it.
    fn gives_way(&self, cam: &Camera, x: i32, y: i32, sees: impl Fn(i32, i32) -> bool) -> bool {
        let (dx, dy) = (x as f32 - cam.x, y as f32 - cam.y);
        let near = |d: f32| dx * dx + dy * dy <= d * d;
        if self.aiming {
            let around = || (-1..=1).flat_map(|i| (-1..=1).map(move |j| (i, j))).filter(|&(i, j)| sees(i, j)).count();
            if sees(0, 0) || around() >= 4 {
                return true;
            }
        }
        match self.room {
            Some([rx, ry, w, h]) => {
                if x >= rx && y >= ry && (x <= rx + w + 8 && y <= ry + h + 8 || near(24.0)) {
                    return true;
                }
            }
            None => {
                if self.near_rooms && near(9.0) {
                    return true;
                }
            }
        }
        let Some([fx, fy]) = self.driving else { return false };
        let angle = ((fx * dx + fy * dy) / (fx.hypot(fy) * dx.hypot(dy))).clamp(-1.0, 1.0).acos();
        near(22.0) && angle <= 100f32.to_radians() || near(64.0) && angle <= 30f32.to_radians()
    }

    /// `IsoTree.render`: one frame more of a tree's fading. `most` is how
    /// opaque it is when nothing is behind.
    pub fn look(&self, fades: &mut TreeFades, cam: &Camera, at: (i32, i32, i32), very_big: bool, most: f32, sees: impl Fn(i32, i32) -> bool) -> TreeLook {
        let step = if self.driving.is_some() { 0.09 } else { 0.045 } * self.step;
        let [mut fade, mut cutaway] = fades.get(&at).copied().unwrap_or([most; 2]);
        let through = self.in_front(cam, at.0, at.1, at.2);
        let stencil = through || fade < most;
        if through {
            if fade > FADED {
                fade = (fade - step).max(FADED);
            }
        } else if fade < most {
            fade = (fade + step).min(most);
        }
        let cut = very_big && self.gives_way(cam, at.0, at.1, sees);
        cutaway = if cut { (cutaway - step).max(0.0) } else { (cutaway + step).min(most) };
        if fade < most || cutaway < most {
            fades.insert(at, [fade, cutaway]);
        } else {
            fades.remove(&at);
        }
        TreeLook { stencil, fade, cut, cutaway }
    }
}

/// The pictures of a very big tree's trunk and top alone
/// (`IsoTreeJumbo.Jumbos`), by the name of the whole one's.
pub fn trunk_and_top(name: &str) -> Option<[String; 2]> {
    let (kind, picture) = name.rsplit_once("_1_")?;
    if !kind.ends_with("JUMBOXL") && !kind.ends_with("JUMBOXXL") {
        return None;
    }
    let picture: usize = picture.parse().ok().filter(|p| *p < 6)?;
    Some([format!("{kind}_1_{}", picture.min(2) + 12), format!("{kind}_1_{}", picture + 6)])
}

/// One `FBORenderTrees.Tree`.
#[derive(Clone, Debug)]
pub struct Tree {
    /// Seen through where the masks were drawn.
    pub stencil: bool,
    /// `getObjectRenderEffectsToApply()`: how far each corner is moved, in
    /// widths and heights of a small tree's picture.
    pub sway: Option<[[f32; 2]; 4]>,
    pub texture: Option<Texture>,
    pub texture2: Option<Texture>,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [f32; 4],
    pub transparent: bool,
    pub cutaway_alpha: f32,
    pub fade_alpha: f32,
    pub depth_offset: i32,
}

/// The trees of one frame (`FBORenderTrees.current` plus the shared
/// `depthStagger`/`depthDone`).
#[derive(Default)]
pub struct Trees {
    pub trees: Vec<Tree>,
    stagger: DepthStagger,
    depth_done: HashMap<i64, i32>,
}

impl Trees {
    /// `addTree`, with the tree's square position.
    #[allow(clippy::too_many_arguments)]
    pub fn add(&mut self, texture: Option<Texture>, texture2: Option<Texture>, x: f32, y: f32, z: f32, color: [f32; 4], sway: Option<[[f32; 2]; 4]>, look: TreeLook) {
        let (x, y) = (x + 1.0, y + 1.0);
        let key = fastfloor(x) as i64 + fastfloor(y) as i64 * (1 << 20);
        let depth_offset = match self.depth_done.get(&key) {
            Some(&d) => d,
            None => {
                let w = |t: &Option<Texture>| t.as_ref().map_or(0, |t| t.width_orig());
                let screen_width = w(&texture).max(w(&texture2));
                let screen_x = fastfloor(x_to_screen(x, y)) - screen_width / 2;
                let d = self.stagger.add_billboard(fastfloor(x) + fastfloor(y), screen_x, screen_width);
                self.depth_done.insert(key, d);
                d
            }
        };
        let TreeLook { stencil, fade: fade_alpha, cut: transparent, cutaway: cutaway_alpha } = look;
        self.trees.push(Tree { stencil, sway, texture, texture2, x, y, z, color, transparent, cutaway_alpha, fade_alpha, depth_offset });
    }

    /// `FBORenderTrees.render` in the per-frame pass, for a camera whose
    /// offscreen buffer is `width` x `height` (already zoomed).
    pub fn render(&self, cam: &Camera, width: f32, height: f32, out: &mut Vec<DrawCmd>) {
        let sw = width / 1920.0;
        let sh = height / 1920.0;
        let projection = Mat4::ortho(-sw / 2.0, sw / 2.0, -sh / 2.0, sh / 2.0, -10.0, 10.0);
        let mut testing = false;
        for t in &self.trees {
            out.push(DrawCmd::GlEnable(gl::DEPTH_TEST));
            out.push(DrawCmd::DepthMask(true));
            out.push(DrawCmd::DepthFunc(gl::LEQUAL));
            let mut color = t.color;
            if t.transparent {
                color[3] = t.cutaway_alpha.min(t.fade_alpha);
                out.push(DrawCmd::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA));
            }
            let mv = model_view(cam, t.x, t.y, t.z);
            let mvp = projection.mul(&mv);
            if !t.stencil {
                if testing {
                    out.push(DrawCmd::GlDisable(gl::STENCIL_TEST));
                    testing = false;
                }
                self.render_tree_textures(cam, t, &mvp, color, false, out);
                continue;
            }
            // Whole outside of the masks; inside of them faded, with the
            // outline of its leaves on top.
            testing = true;
            out.push(DrawCmd::GlEnable(gl::STENCIL_TEST));
            out.push(DrawCmd::StencilFunc(gl::NOTEQUAL, SEEN_THROUGH, SEEN_THROUGH as u32));
            out.push(DrawCmd::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA));
            self.render_tree_textures(cam, t, &mvp, color, false, out);
            out.push(DrawCmd::StencilFunc(gl::EQUAL, SEEN_THROUGH, SEEN_THROUGH as u32));
            let faded = [color[0], color[1], color[2], color[3].min(t.fade_alpha)];
            self.render_tree_textures(cam, t, &mvp, faded, false, out);
            self.render_tree_textures(cam, t, &mvp, color, !t.transparent, out);
            out.push(DrawCmd::StencilFunc(gl::ALWAYS, 0xFF, 0xFF));
        }
        if testing {
            out.push(DrawCmd::GlDisable(gl::STENCIL_TEST));
        }
    }

    fn render_tree_textures(&self, cam: &Camera, t: &Tree, mvp: &Mat4, color: [f32; 4], outline: bool, out: &mut Vec<DrawCmd>) {
        let dy_floor = (32 * iso::TILE_SCALE) as f32 / 2.0;
        if let Some(tex) = &t.texture {
            let y1 = tex.offset_y;
            let y2 = (tex.height_orig() as f32 - dy_floor).min(tex.offset_y + tex.height as f32);
            let y3 = tex.offset_y + tex.height as f32;
            render_texture(cam, t, tex, false, y1, y2, mvp, color, outline, out);
            render_texture(cam, t, tex, false, y2, y3, mvp, color, outline, out);
        }
        if let Some(tex) = &t.texture2 {
            render_texture(cam, t, tex, true, tex.offset_y, tex.offset_y + tex.height as f32, mvp, color, outline, out);
        }
    }
}

/// `FBORenderTrees.pushModelViewMatrix`.
// The original writes the angles as float literals.
#[allow(clippy::approx_constant)]
fn model_view(cam: &Camera, ox: f32, oy: f32, oz: f32) -> Mat4 {
    let (cx, cy) = cam.centre();
    let dif_x = (ox - cx) as f64;
    let dif_y = (oy - cy) as f64;
    let dif_z = ((oz - cam.z) * 2.44949) as f64;
    let use_angle = 2.356_194_5f32;
    Mat4::scaling(core_scale())
        .scale(iso::TILE_SCALE as f32 / 2.0, iso::TILE_SCALE as f32 / 2.0, iso::TILE_SCALE as f32 / 2.0)
        .rotate_x(0.523_598_8)
        .rotate_y(2.356_194_5)
        .translate(-(dif_x as f32), dif_z as f32, -(dif_y as f32))
        .scale(-1.0, 1.0, 1.0)
        .rotate_y(use_angle + std::f32::consts::PI)
        .translate(0.0, -0.719_999_97, 0.0)
}

/// `FBORenderTrees.renderTexture`: one textured slice of the billboard.
#[allow(clippy::too_many_arguments)]
fn render_texture(cam: &Camera, t: &Tree, tex: &Texture, second: bool, top: f32, bottom: f32, mvp: &Mat4, color: [f32; 4], outline: bool, out: &mut Vec<DrawCmd>) {
    let sqrt2 = std::f32::consts::SQRT_2;
    let (units_x, units_y) = match tex.width_orig() {
        w if w == JUMBO_L_WIDTH => (6, 8),
        w if w == JUMBO_XL_WIDTH => (10, 12),
        w if w == JUMBO_XXL_WIDTH => (14, 16),
        _ => (2, 4),
    };
    // calculateDepth: the square's depth less the projected origin's.
    let origin = mvp.transform([0.0, 0.0, 0.0]);
    let depth_buffer_value = origin[2];
    let mut target = iso::square_depth(fastfloor(cam.x), fastfloor(cam.y), t.x - 0.5, t.y - 0.5, t.z) - (depth_buffer_value + 1.0) / 2.0;
    if second {
        target -= 1.0e-4;
    }
    target += t.depth_offset as f32 * 2.0e-4;
    if top > tex.offset_y {
        target -= 0.0015;
    }
    let (wo, ho) = (tex.width_orig() as f32, tex.height_orig() as f32);
    let px = |p: f32| p / wo * (units_x as f32 / sqrt2);
    let py = |p: f32| p / ho * units_y as f32;
    let (x1, x2) = (tex.offset_x, tex.offset_x + tex.width as f32);
    let dx = units_x as f32 / sqrt2 / 2.0;
    let x_l = px(x1) - dx;
    let x_r = px(x2) - dx;
    let y_t = units_y as f32 - py(top);
    let y_b = py(ho - bottom);
    let y_start = tex.y_start + (top - tex.offset_y) / tex.height as f32 * (tex.y_end - tex.y_start);
    let y_end = tex.y_start + (bottom - tex.offset_y) / tex.height as f32 * (tex.y_end - tex.y_start);
    let k = 0.816_496_7f32;
    let mut corners = [[x_l, y_t * k], [x_r, y_t * k], [x_r, y_b * k], [x_l, y_b * k]];
    if let Some(sway) = &t.sway {
        let at = [[x1, top], [x2, top], [x2, bottom], [x1, bottom]];
        for (c, at) in corners.iter_mut().zip(at) {
            let [mx, my] = moved(sway, at[0] / wo, at[1] / ho);
            c[0] += px(mx * 128.0);
            c[1] -= py(my * 256.0) * k;
        }
    }
    let pos = corners.map(|[x, y]| {
        let c = mvp.transform([x, y, 0.0]);
        let clip = (c[2] + 1.0) / 2.0 + target;
        [c[0], c[1], clip]
    });
    let uv = [[tex.x_start, y_start], [tex.x_end, y_start], [tex.x_end, y_end], [tex.x_start, y_end]];
    let col = crate::color::to_abgr(color[0], color[1], color[2], color[3]);
    out.push(if outline { DrawCmd::ProjectedOutline { texture: tex.clone(), pos, uv, color: LEAVES } } else { DrawCmd::ProjectedQuad { texture: tex.clone(), pos, uv, color: col, nearest: true } });
}

/// The colour of the outline of the leaves seen through (0.1, 0.8 strong).
const LEAVES: u32 = 0xCC1A_1A1A;

/// How far a point of a picture moves (`u`, `v` from its top left corner)
/// when its corners do: each half of it, cut from the top left to the bottom
/// right, on its own.
fn moved(corners: &[[f32; 2]; 4], u: f32, v: f32) -> [f32; 2] {
    let [tl, tr, br, bl] = *corners;
    std::array::from_fn(|i| if u >= v { tl[i] * (1.0 - u) + tr[i] * (u - v) + br[i] * v } else { tl[i] * (1.0 - v) + br[i] * u + bl[i] * (v - u) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_in_front_gives_way_and_comes_back() {
        let cam = Camera::player(100.5, 100.5, 0.0, 1280, 720, 1.0);
        let mask = |r| SeenThrough { texture: Texture::empty("mask"), rect: r };
        let view = TreeView { masks: vec![mask([200.0, 100.0, 1080.0, 620.0])], step: 0.5, ..Default::default() };
        let mut fades = TreeFades::default();
        let mut look = |view: &TreeView, x, y| view.look(&mut fades, &cam, (x, y, 0), false, 1.0, |_, _| false);
        // Behind the player nothing changes.
        assert_eq!(look(&view, 99, 101), TreeLook { stencil: false, fade: 1.0, cut: false, cutaway: 1.0 });
        // In front, it fades down to almost nothing.
        assert_eq!(look(&view, 101, 102), TreeLook { stencil: true, fade: 1.0 - 0.0225, cut: false, cutaway: 1.0 });
        for _ in 0..60 {
            look(&view, 101, 102);
        }
        assert_eq!(look(&view, 101, 102).fade, FADED);
        // Far from the mask, or with none, it comes back.
        let away = TreeView { masks: vec![mask([0.0, 0.0, 10.0, 10.0])], step: 0.5, ..Default::default() };
        assert_eq!(look(&away, 101, 102), TreeLook { stencil: true, fade: FADED + 0.0225, cut: false, cutaway: 1.0 });
        for _ in 0..60 {
            look(&away, 101, 102);
        }
        assert_eq!(look(&away, 101, 102), TreeLook { stencil: false, fade: 1.0, cut: false, cutaway: 1.0 });
        assert!(fades.is_empty());
    }

    #[test]
    fn very_big_trees_give_way_near_a_house_and_ahead_of_a_car() {
        let cam = Camera::player(100.5, 100.5, 0.0, 1280, 720, 1.0);
        let gives = |v: &TreeView, x, y| v.gives_way(&cam, x, y, |_, _| false);
        let indoors = TreeView { room: Some([98, 98, 5, 5]), ..Default::default() };
        assert!(gives(&indoors, 110, 110) && gives(&indoors, 115, 99) && !gives(&indoors, 97, 110));
        let outside = TreeView { near_rooms: true, ..Default::default() };
        assert!(gives(&outside, 105, 105) && !gives(&outside, 112, 100));
        let car = TreeView { driving: Some([1.0, 0.0]), ..Default::default() };
        assert!(gives(&car, 150, 100) && gives(&car, 101, 115) && !gives(&car, 90, 100) && !gives(&car, 170, 100));
        let aiming = TreeView { aiming: true, ..Default::default() };
        assert!(!gives(&aiming, 101, 101) && aiming.gives_way(&cam, 101, 101, |x, _| x == 0));
        assert_eq!(trunk_and_top("e_redmapleJUMBOXL_1_1"), Some(["e_redmapleJUMBOXL_1_13".into(), "e_redmapleJUMBOXL_1_7".into()]));
        assert_eq!(trunk_and_top("e_redmapleJUMBOXXL_1_5").unwrap()[0], "e_redmapleJUMBOXXL_1_14");
        assert_eq!(trunk_and_top("e_redmapleJUMBO_1_1"), None);
    }

    #[test]
    fn trees_lean_with_the_wind_and_stand_still_without_it() {
        let mut wind = TreeWind::default();
        let mut most = [0f32; 3];
        for _ in 0..4000 {
            wind.update(0.9, true, 0.8);
            for (m, k) in most.iter_mut().zip(1..) {
                *m = m.max(wind.at(k, 10, 20).unwrap()[0][0]);
            }
        }
        assert!(most[0] > most[1] && most[1] > most[2] && most[2] > 0.0 && most[0] < 0.6, "{most:?}");
        assert!(wind.at(0, 1, 1).is_none() && wind.at(4, 1, 1).is_none());
        for _ in 0..2000 {
            wind.update(0.05, true, 0.8);
        }
        assert_eq!(wind.at(1, 10, 20).unwrap(), [[0.0; 2]; 4]);
        let shaken = [[1.0; 2]; 4];
        let view = TreeView::default();
        assert_eq!(view.sway(1, 0, 0, Some(shaken)), Some(shaken));
        assert_eq!(TreeView { wind: Some(wind), ..view }.sway(1, 0, 0, Some(shaken)), Some(shaken));
    }

    #[test]
    fn a_picture_moves_with_its_corners() {
        let c = [[1.0, 0.0], [2.0, 0.0], [3.0, 0.0], [4.0, 0.0]];
        for (u, v, x) in [(0.0, 0.0, 1.0), (1.0, 0.0, 2.0), (1.0, 1.0, 3.0), (0.0, 1.0, 4.0), (0.5, 0.5, 2.0)] {
            assert_eq!(moved(&c, u, v)[0], x);
        }
    }

    #[test]
    fn stagger_offsets_alternate() {
        let mut s = DepthStagger::default();
        assert_eq!(s.add_billboard(10, 0, 100), 0);
        assert_eq!(s.add_billboard(10, 50, 100), 1);
        assert_eq!(s.add_billboard(10, 60, 100), -1);
        assert_eq!(s.add_billboard(10, 500, 100), 0);
        assert_eq!(s.add_billboard(11, 0, 100), 0);
    }

    #[test]
    fn ortho_and_rotation() {
        let p = Mat4::ortho(-1.0, 1.0, -1.0, 1.0, -10.0, 10.0);
        assert_eq!(p.transform([0.5, -0.5, 0.0]), [0.5, -0.5, 0.0, 1.0]);
        let r = Mat4::identity().rotate_y(std::f32::consts::FRAC_PI_2).transform([1.0, 0.0, 0.0]);
        assert!((r[2] + 1.0).abs() < 1e-6 && r[0].abs() < 1e-6, "{r:?}");
    }
}
