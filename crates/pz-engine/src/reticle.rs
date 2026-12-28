//! What a player who aims sees where the mouse is (`IsoReticle` and
//! `IsoCursor`): the cross of a firearm, open or closed as the shot is, or
//! the plain cursor.

use pz_characters::character::player::reticle::Reticle;
use pz_core::core::ColorInfo;
use pz_core::core::Core;
use pz_render::{DrawCmd, Rgba, Texture};

/// GL_BLEND, GL_SRC_ALPHA and GL_ONE_MINUS_SRC_ALPHA.
const BLEND: (u32, u32, u32) = (0x0BE2, 770, 771);

/// Draws `player`'s over the world just shown in `screen` (left, top,
/// width, height).
pub fn draw(player: usize, screen: [u32; 4], out: &mut Vec<DrawCmd>) {
    let Some(who) = pz_lua_api::bind_players::player(player) else { return };
    let Ok(mut who) = who.try_borrow_mut() else { return };
    if who.is_dead() || !who.is_aiming() || pz_lua_api::bind_climate::is_game_paused() {
        return;
    }
    let (mx, my) = if who.player.input.joypad_bind != -1 {
        let (x, y) = who.player.aiming_position;
        (x as i32, y as i32)
    } else {
        pz_lua_api::bind_input::mouse_in_window()
    };
    // Last: the pause and the mouse read the options too.
    let core = pz_lua_api::bind_core::shared_core();
    let Ok(mut core) = core.try_borrow_mut() else { return };
    if !core.display_cursor {
        return;
    }
    let [left, top, width, height] = screen;
    let at = (left as f32 + mx as f32, top as f32 + my as f32);
    let zoom = core.get_zoom(player as i32);
    out.push(DrawCmd::Clip(Some([left as i32, top as i32, width as i32, height as i32])));
    out.push(DrawCmd::GlEnable(BLEND.0));
    out.push(DrawCmd::BlendFunc(BLEND.1, BLEND.2));
    let texture = |name: &str| pz_render::get_shared_texture(&format!("media/ui/{name}.png"));
    if who.player.reticle.cross {
        cross(&mut who.player.reticle, &mut core, at, width as f32, zoom, &texture, out);
    } else if let Some(texture) = texture("isocursor") {
        let (w, h) = ((texture.width as f32 / zoom).trunc(), (texture.height as f32 / zoom).trunc());
        let (x, y) = (at.0 - (w / 2.0).trunc(), at.1 - (h / 2.0).trunc());
        out.push(DrawCmd::WorldCursor { texture, x, y, w, h, alpha: core.get_iso_cursor_alpha() });
    }
    out.push(DrawCmd::Clip(None));
}

fn cross(
    reticle: &mut Reticle,
    core: &mut Core,
    at: (f32, f32),
    screen_width: f32,
    zoom: f32,
    texture: &dyn Fn(&str) -> Option<Texture>,
    out: &mut Vec<DrawCmd>,
) {
    let alpha = core.get_iso_cursor_alpha();
    let circle = texture(&format!("Reticle/aimCircle{:02}", core.get_option_aim_texture_index()));
    let scale = if core.get_option_reticle_camera_zoom() { 1.0 / zoom } else { 1.0 };
    let size = |v: u32| (v as f32 / 16.0 * scale).trunc();
    let (w, h) = circle.as_ref().map_or((16.0, 16.0), |t| (size(t.width), size(t.height)));
    let (x, y) = ((at.0 - w / 2.0).trunc(), (at.1 - h / 2.0).trunc());
    let mut put = |texture: Option<Texture>, dx: f32, dy: f32, [r, g, b]: [f32; 3]| {
        if texture.is_some() {
            out.push(DrawCmd::Quad { texture, x: x + dx, y: y + dy, w, h, color: Rgba(r, g, b, alpha) });
        }
    };
    let widest = screen_width * (core.get_option_max_crosshair_offset() as f32 / 100.0);
    let open = reticle.close_in(widest, core.get_option_reticle_mode() == 1).trunc();
    let arms = [(0, -open, 0.0), (2, open, 0.0), (1, 0.0, -open), (3, 0.0, open)];
    for (arm, dx, dy) in arms {
        let name = format!("Reticle/crosshair{}{arm}", core.get_option_crosshair_texture_index());
        put(texture(&name), dx, dy, [1.0; 3]);
    }
    let rgb = |c: ColorInfo| [c.r, c.g, c.b];
    let promise = reticle.promise();
    let mark = rgb(if promise.is_some() { core.get_target_color() } else { core.get_no_target_color() });
    if core.get_option_show_aim_texture() {
        let (bad, good) = (rgb(core.get_bad_highlited_color()), rgb(core.get_good_highlited_color()));
        let colour = promise.map_or([0.5; 3], |p| std::array::from_fn(|i| bad[i] + (good[i] - bad[i]) * p));
        put(circle, 0.0, 0.0, colour);
    }
    if core.get_option_show_valid_target_reticle_texture() && reticle.has_target {
        put(texture(&format!("Reticle/targetReticle{:02}", core.get_option_valid_target_reticle_texture_index())), 0.0, 0.0, mark);
    }
    if core.get_option_show_reticle_texture() {
        put(texture(&format!("Reticle/targetReticle{:02}", core.get_option_reticle_texture_index())), 0.0, 0.0, mark);
    }
}
