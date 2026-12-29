//! The clock and the weather of a shared world: the host's, which the
//! others follow (`GameTime` and `ClimateManager` as clients have them).

use pz_core::game_time::GameTime;
use pz_core::weather::color::ClimateColorInfo;

use super::wire::wire_struct;

thread_local! {
    static FAR: std::cell::RefCell<Vec<(String, (f32, f32))>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A shot or a cry far away in this world, for the others.
pub(crate) fn heard_far(name: &str, at: (f32, f32)) {
    if super::has_others() {
        FAR.with(|f| f.borrow_mut().push((name.to_string(), at)));
    }
}

pub(super) fn take_far() -> Vec<(String, (f32, f32))> {
    FAR.with(|f| std::mem::take(&mut *f.borrow_mut()))
}

wire_struct! {
    #[derive(Clone, Debug, PartialEq)]
    pub struct Clock {
        pub time_of_day: f32,
        pub nights: i32,
        /// Day, month and year.
        pub date: (i32, i32, i32),
    }
}

wire_struct! {
    /// `ClimateManager.writePacketContents(connection, 0)`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Sky {
        pub floats: Vec<f32>,
        /// Interior and exterior of each.
        pub colors: Vec<f32>,
        pub bools: Vec<bool>,
        /// `airMass`, `airMassDaily`, `airMassTemperature`.
        pub air: (f32, f32, f32),
        /// `snowFracNow`, `snowStrength`.
        pub snow: (f32, f32),
        pub wind: f32,
        pub fog: Option<f32>,
        pub fog_strength: f32,
        pub winter: bool,
        pub period: Option<Period>,
    }
}

wire_struct! {
    /// `WeatherPeriod.writeNetWeatherData`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Period {
        /// Thunderstorm, tropical storm, blizzard.
        pub kind: (bool, bool, bool),
        pub strength: f32,
        pub duration: f64,
        pub total: f32,
        pub stage: f32,
    }
}

wire_struct! {
    /// `ThunderStorm.writeNetThunderEvent`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Thunder {
        pub at: (i32, i32),
        pub strike: bool,
        pub lightning: bool,
        pub rumble: bool,
    }
}

/// How far ahead of the host's a clock may go before it is put back, in
/// hours: less than that it waits.
const AHEAD: f64 = 2.0 / 60.0;

impl Clock {
    pub fn of(g: &GameTime) -> Clock {
        Clock { time_of_day: g.time_of_day, nights: g.nights_survived, date: (g.day, g.month, g.year) }
    }

    fn age(time_of_day: f32, nights: i32) -> f64 {
        let hours = if time_of_day >= 7.0 { time_of_day - 7.0 } else { time_of_day + 17.0 };
        f64::from(nights) * 24.0 + f64::from(hours)
    }

    /// Puts `g` in time.
    pub fn set(&self, g: &mut GameTime) {
        let late = Self::age(self.time_of_day, self.nights) - Self::age(g.time_of_day, g.nights_survived);
        if late > 0.0 || late < -AHEAD {
            (g.time_of_day, g.nights_survived) = (self.time_of_day, self.nights);
        }
        if g.server_new_days == 0 && self.date != (g.day, g.month, g.year) {
            g.server_new_days = 1;
        }
    }
}

impl Sky {
    pub fn of(g: &GameTime) -> Sky {
        let c = &g.climate;
        let p = &c.weather_period;
        Sky {
            floats: c.vars.floats.iter().map(|f| f.final_value).collect(),
            colors: c
                .vars
                .colors
                .iter()
                .flat_map(|c| {
                    let c = *c.final_value.borrow();
                    c.interior.into_iter().chain(c.exterior)
                })
                .collect(),
            bools: c.vars.bools.iter().map(|b| b.final_value).collect(),
            air: (c.air_mass, c.air_mass_daily, c.air_mass_temperature),
            snow: (c.snow_frac_now, c.snow_strength),
            wind: c.wind_power,
            fog: c.day_do_fog.then_some(c.day_fog_strength),
            fog_strength: c.day_fog_strength,
            winter: c.can_do_winter_sprites,
            period: p.is_running.then(|| Period {
                kind: (p.is_thunder_storm, p.is_tropical_storm, p.is_blizzard),
                strength: p.current_strength,
                duration: p.duration,
                total: p.total_progress,
                stage: p.stage_progress,
            }),
        }
    }

    /// `ClimateManager.readPacketContents`, type 0. `at_once`: there is
    /// nothing to go on from.
    pub fn set(&self, g: &mut GameTime, now: i64, at_once: bool) {
        let c = &mut g.climate;
        for (f, v) in c.vars.floats.iter_mut().zip(&self.floats) {
            f.internal_value = f.final_value;
            f.set_override(*v, 0.0);
        }
        for (color, v) in c.vars.colors.iter_mut().zip(self.colors.chunks_exact(8)) {
            let last = *color.final_value.borrow();
            *color.internal_value.borrow_mut() = last;
            let new = ClimateColorInfo { interior: [v[0], v[1], v[2], v[3]], exterior: [v[4], v[5], v[6], v[7]] };
            color.set_override(&new, 0.0);
        }
        for (b, v) in c.vars.bools.iter_mut().zip(&self.bools) {
            b.set_override(*v);
        }
        (c.air_mass, c.air_mass_daily, c.air_mass_temperature) = self.air;
        (c.snow_frac_now, c.snow_strength) = self.snow;
        c.wind_power = self.wind;
        (c.day_do_fog, c.day_fog_strength) = (self.fog.is_some(), self.fog_strength);
        c.can_do_winter_sprites = self.winter;
        c.network_lerp_time = if at_once { 1.0 } else { SKY.as_millis() as f32 * 1.2 };
        c.network_update_stamp = now;
        let p = &mut c.weather_period;
        p.is_running = self.period.is_some();
        let none = Period { kind: (false, false, false), strength: 0.0, duration: 0.0, total: 0.0, stage: 0.0 };
        let is = self.period.as_ref().unwrap_or(&none);
        (p.is_thunder_storm, p.is_tropical_storm, p.is_blizzard) = is.kind;
        (p.current_strength, p.duration, p.total_progress, p.stage_progress) = (is.strength, is.duration, is.total, is.stage);
    }
}

/// How often the weather is told.
pub(super) const SKY: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::super::wire::Wire;
    use super::*;

    fn game_time() -> GameTime {
        let mut g = GameTime::default();
        (g.time_of_day, g.nights_survived) = (9.0, 3);
        g
    }

    #[test]
    fn a_clock_goes_forward_and_waits() {
        let mut g = game_time();
        let mut c = Clock::of(&g);
        c.time_of_day = 9.5;
        c.set(&mut g);
        assert_eq!(g.time_of_day, 9.5);
        // A little ahead, it goes on by itself.
        g.time_of_day = 9.51;
        c.set(&mut g);
        assert_eq!(g.time_of_day, 9.51);
        // Much ahead, it is put back.
        g.time_of_day = 11.0;
        c.set(&mut g);
        assert_eq!(g.time_of_day, 9.5);
        // Past seven a night more has gone by.
        (g.time_of_day, g.nights_survived) = (6.99, 3);
        (c.time_of_day, c.nights) = (7.01, 4);
        c.set(&mut g);
        assert_eq!((g.time_of_day, g.nights_survived), (7.01, 4));
    }

    #[test]
    fn the_sky_travels() {
        let mut g = game_time();
        g.climate.vars.floats[0].final_value = 0.75;
        g.climate.weather_period.is_running = true;
        g.climate.weather_period.is_blizzard = true;
        g.climate.weather_period.current_strength = 0.5;
        let sky = Sky::of(&g);
        assert_eq!(Sky::from_bytes(&sky.to_bytes()), Some(sky.clone()));
        let mut there = game_time();
        sky.set(&mut there, 1000, true);
        assert_eq!(there.climate.vars.floats[0].override_value, 0.75);
        assert!(there.climate.weather_period.is_blizzard);
        assert_eq!(there.climate.weather_period.current_strength, 0.5);
    }
}
