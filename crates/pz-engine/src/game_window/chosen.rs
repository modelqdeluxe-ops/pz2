//! What the player chose ([`pz_core::majestic`]), in the launcher or in the
//! game's menu, put into effect: when the window opens, and at once whenever
//! it changes.

use pz_core::majestic::{self, get, is_on, number};

use super::*;

impl Display {
    pub fn chosen() -> Self {
        let upscale = match get("upscale") {
            Some("quality") => Some(UpscaleQuality::Quality),
            Some("balanced") => Some(UpscaleQuality::Balanced),
            Some("performance") => Some(UpscaleQuality::Performance),
            Some("ultra") => Some(UpscaleQuality::UltraPerformance),
            // At the screen's own size it only makes the edges better.
            _ => (get("smoothing") == Some("taa")).then_some(UpscaleQuality::Native),
        };
        let size = get("size").and_then(majestic::size_of).map(|[w, h, _]| (w, h));
        Self {
            images_per_frame: number("images"),
            world_scale: number("world_scale").unwrap_or(100) as f32 / 100.0,
            dynamic_scale: is_on("dynamic_scale"),
            upscaling: upscale.map(Upscaling::Best),
            // Where nothing better can be done they are at least softened.
            soft_edges: get("smoothing") != Some("off"),
            show_fps: is_on("show_fps"),
            fullscreen: is_on("fullscreen"),
            resolution: get("resolution").and_then(majestic::size_of),
            size,
            vsync: Some(is_on("vsync")),
            max_fps: if get("max_fps") == Some("none") { Some(0) } else { number("max_fps") },
            follow_monitor: get("max_fps") == Some("screen"),
            idle_fps: number("idle_fps"),
            full_view: get("view") == Some("all"),
        }
    }
}

/// The profile chosen in the launcher is followed the first time the engine
/// starts after it.
pub(super) fn follow_pending_profile(core: &mut Core) {
    if !majestic::follow_pending(core) {
        return;
    }
    majestic::save();
    if let Err(e) = core.save_options() {
        eprintln!("options.ini: {e}");
    }
}

/// Does what the menu's own options ask of the pictures.
pub(super) fn limit_pictures(core: &Core) {
    let limits = [core.get_max_texture_size(), core.get_max_vehicle_texture_size()];
    pz_lua_api::bind_render::textures().borrow_mut().size_limits = limits;
}

impl App {
    /// The card does as chosen from the next frame on.
    pub(super) fn draw_as_chosen(&mut self) {
        let Some(g) = self.gpu.as_mut() else { return };
        let card = g.card();
        crate::settings_menu::drawn_with(&card);
        let usual = if card.discrete { 2 } else { 1 };
        let asked = self.display.images_per_frame.map(|n| n.min(card.most_images()));
        let mut images = asked.unwrap_or(usual);
        if self.display.follow_monitor {
            let monitor = self.window.as_ref().and_then(|w| w.current_monitor().or_else(|| w.primary_monitor()));
            let hertz = monitor.and_then(|m| m.refresh_rate_millihertz()).map_or(60, |m| (m + 500) / 1000).max(24);
            let frames;
            (images, frames) = for_monitor(hertz, asked, usual);
            println!("monitor: {hertz} Hz, {frames} frames drawn");
            self.core.borrow_mut().limit_frame_rate(frames);
        }
        println!("images per frame: {images}");
        g.set_frame_generation(images);
        g.set_world_scale(self.display.world_scale);
        g.set_soft_edges(self.display.soft_edges);
        let (w, h) = g.size();
        println!("drawn at {w}x{h}, world at {:.0} %, vsync {}", self.display.world_scale * 100.0, if self.display.vsync == Some(true) { "on" } else { "off" });
    }

    /// Follows what has changed since the last frame.
    pub(super) fn follow_choices(&mut self) {
        let changes = majestic::changes();
        if std::mem::replace(&mut self.seen_changes, changes) == changes || self.window.is_none() {
            return;
        }
        let before = std::mem::replace(&mut self.display, Display::chosen());
        let now = self.display;
        // The window tells its size when it changes.
        Display { size: None, ..now }.apply(&mut self.core.borrow_mut());
        if let Some(gpu) = self.gpu.as_mut() {
            if before.quality() != now.quality() {
                gpu.set_upscaling(now.quality());
            }
        }
        self.draw_as_chosen();
        let Some(window) = &self.window else { return };
        if (before.fullscreen, before.resolution) != (now.fullscreen, now.resolution) {
            screen_mode::put(window, &now);
        }
        if let (false, Some((w, h))) = (now.fullscreen, now.size) {
            if before.fullscreen || before.size != now.size {
                let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(w, h));
            }
        }
        if before.show_fps && !now.show_fps {
            window.set_title(WINDOW_TITLE);
            self.rates = None;
        }
    }

    /// Another window has the keyboard now, or this one again.
    pub(super) fn focus(&mut self, focused: bool) {
        self.focused = focused;
        if let (Some(window), true) = (&self.window, self.display.fullscreen && self.display.resolution.is_some()) {
            screen_mode::follow_focus(window, &self.display, focused);
        }
        let alone = crate::net::plan().is_none() && !crate::net::is_guest();
        let playing = self.states.current_name() == Some("zombie.gameStates.IngameState");
        // `IngameState.onDisplayFocusLost`. The original leaves it paused
        // for ever; here what was going on goes on when one comes back.
        if focused {
            if std::mem::take(&mut self.paused_away) && playing {
                pz_lua_api::hud::resume_game();
            }
        } else if alone && playing && self.core.borrow().get_option_pause_on_focusloss() && pz_lua_api::hud::is_running() {
            self.paused_away = true;
            pz_lua_api::hud::set_game_speed(0);
        }
    }

    /// The window has another size: none while it is minimised, and then
    /// the screen is still what it was for all who draw on it.
    pub(super) fn resized(&mut self, width: u32, height: u32) {
        self.away = width == 0 || height == 0;
        if let Some(g) = self.gpu.as_mut() {
            g.set_away(self.away);
            if !self.away {
                g.resize(width, height);
            }
        }
        if !self.away {
            self.core.borrow_mut().set_screen_size(width as i32, height as i32);
        }
    }

    /// The frame rate to keep, that nobody looks at in the background.
    pub(super) fn pace(&self) -> pz_core::core::PerformanceSettings {
        let mut settings = self.core.borrow().performance.clone();
        if let (false, Some(idle)) = (self.focused, self.display.idle_fps) {
            settings.lock_fps = if settings.uncapped_fps { idle as i32 } else { settings.lock_fps.min(idle as i32) };
            settings.uncapped_fps = false;
        }
        settings
    }
}

/// The frame rate on the screen, over everything.
pub(super) fn draw_rates(rates: Option<&str>, dl: &mut pz_render::DrawList) {
    let Some(rates) = rates else { return };
    let Some(text) = pz_lua_api::bind_text::text_manager() else { return };
    let text = text.borrow();
    let font = Some(pz_text::UIFont::Small);
    let width = text.measure_string_x(font, Some(rates)) + 12;
    dl.render_rect(6, 6, width, text.get_font_height(font) + 6, pz_render::Rgba(0.0, 0.0, 0.0, 0.55));
    text.draw_string(dl, font, 12.0, 9.0, rates, 0.95, 0.95, 0.95, 1.0);
}

impl Display {
    fn quality(&self) -> Option<UpscaleQuality> {
        self.upscaling.map(|how| match how {
            Upscaling::Dlss(q) | Upscaling::Fsr(q) | Upscaling::Best(q) => q,
        })
    }
}
