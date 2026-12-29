//! Vehicles that another copy of the game moves: here they go where they
//! are told, and nothing about them is worked out.

use crate::engine::{EngineReason, EngineState, Transmission};
use crate::jmath::{Quaternionf, Vector3f};
use crate::vehicle::{BaseVehicle, WheelInfo};
use crate::env;
use crate::physics::Bullet;

/// How a vehicle moves at a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// The world's `x` and `y`, and the height of the simulation.
    pub at: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    pub kmh: f32,
    /// `EngineState::VALUES`, and why it stops.
    pub engine: u8,
    pub reason: u8,
    pub rpm: f32,
    pub throttle: f32,
    pub gear: i8,
    pub pedals: Pedals,
    pub wheels: [[f32; 4]; 4],
}

/// What the driver's feet do, and what is seen and heard of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pedals {
    pub gas: bool,
    pub gas_back: bool,
    pub brake: bool,
    pub hand_brake: bool,
    pub stoplights: bool,
    pub braking: bool,
    /// The alarm sounds.
    pub alarm: bool,
}

const REASONS: [EngineReason; 7] = [
    EngineReason::EngineConditionLow,
    EngineReason::EngineNotWorking,
    EngineReason::EngineQualityLow,
    EngineReason::NoPower,
    EngineReason::OutOfFuel,
    EngineReason::ScriptReloaded,
    EngineReason::TurnedOff,
];

/// Further than this from where it should be, a vehicle jumps there.
const JUMP: f32 = 12.0;

/// On the way from where it was to where it was last told to be.
#[derive(Clone, Copy, Debug)]
pub struct Follow {
    from: ([f32; 3], [f32; 4]),
    to: Motion,
    since: f32,
    span: f32,
}

impl Follow {
    fn now(&self) -> ([f32; 3], [f32; 4]) {
        let part = (self.since / self.span).clamp(0.0, 1.0);
        let on = |a: f32, b: f32| a + (b - a) * part;
        let (p, q) = self.from;
        let r = self.to.rotation;
        let at = std::array::from_fn(|i| on(p[i], self.to.at[i]));
        // The short way round; they are never far from each other.
        let same = if q.iter().zip(&r).map(|(a, b)| a * b).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
        let mut turned: [f32; 4] = std::array::from_fn(|i| on(q[i], r[i] * same));
        let long = turned.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0e-6);
        turned.iter_mut().for_each(|v| *v /= long);
        (at, turned)
    }
}

impl BaseVehicle {
    /// Whether another copy of the game moves it.
    pub fn is_elsewhere(&self) -> bool {
        self.st().elsewhere.is_some()
    }

    /// How it moves now.
    pub fn motion(&self) -> Motion {
        let (ox, oy) = env::offset();
        let (engine, reason, rpm) = match self.engine_part() {
            Some(_) => self.with_engine(|e| {
                let why = REASONS.iter().position(|r| Some(*r) == e.reason);
                (e.state as u8, why.map_or(255, |w| w as u8), e.speed as f32)
            }),
            None => (0, 255, 0.0),
        };
        let st = self.st();
        let (o, q, v) = (st.jni_transform.origin, st.jni_transform.rotation(), st.jni_linear_velocity);
        let ctrl = st.ctrl.as_ref();
        Motion {
            at: [o.x + ox, o.z + oy, o.y],
            rotation: [q.x, q.y, q.z, q.w],
            velocity: [v.x, v.y, v.z],
            kmh: st.jni_speed,
            engine,
            reason,
            rpm,
            throttle: st.throttle,
            gear: st.transmission_number.index() as i8,
            pedals: Pedals {
                gas: ctrl.is_some_and(|c| c.is_gas),
                gas_back: ctrl.is_some_and(|c| c.is_gas_r),
                brake: ctrl.is_some_and(|c| c.is_break),
                hand_brake: ctrl.is_some_and(|c| c.client_controls.brake),
                stoplights: st.stoplights_on,
                braking: st.is_braking,
                alarm: st.alarm.sound_on,
            },
            wheels: st.wheel_info.map(|w| [w.steering, w.rotation, w.skid_info, w.suspension_length]),
        }
    }

    /// How it moves, as it was last told if another copy moves it.
    pub fn last_motion(&self) -> Motion {
        let told = self.st().elsewhere.map(|f| f.to);
        told.unwrap_or_else(|| self.motion())
    }

    /// From now on another copy moves it, or this one does.
    pub fn set_elsewhere(&self, elsewhere: bool) {
        if elsewhere == self.is_elsewhere() {
            return;
        }
        if elsewhere {
            let to = self.motion();
            self.set_physics_active(false, true);
            self.st_mut().elsewhere = Some(Follow { from: (to.at, to.rotation), to, since: 0.0, span: 0.1 });
            return;
        }
        let was = self.st_mut().elsewhere.take();
        if let Some(f) = was {
            // It goes on as it was going.
            self.put(f.now(), &f.to);
        }
        self.set_physics_active(true, true);
    }

    /// Its copy tells how it moves now. Nothing for one that is moved here.
    pub fn told_motion(&self, to: Motion) {
        {
            let mut st = self.st_mut();
            let Some(f) = st.elsewhere.as_mut() else { return };
            let now = f.now();
            let far = (0..3).any(|i| (now.0[i] - to.at[i]).abs() > JUMP);
            *f = Follow {
                from: if far { (to.at, to.rotation) } else { now },
                to,
                span: f.since.clamp(0.05, 0.3),
                since: 0.0,
            };
            st.throttle = to.throttle;
            st.transmission_number = Transmission::from_index(i32::from(to.gear));
            st.stoplights_on = to.pedals.stoplights;
            st.is_braking = to.pedals.braking;
            st.alarm.sound_on = to.pedals.alarm;
            if let Some(c) = st.ctrl.as_mut() {
                (c.is_gas, c.is_gas_r, c.is_break) = (to.pedals.gas, to.pedals.gas_back, to.pedals.brake);
                c.client_controls.brake = to.pedals.hand_brake;
            }
        }
        self.told_engine(&to);
    }

    fn told_engine(&self, to: &Motion) {
        if self.engine_part().is_none() {
            return;
        }
        let state = EngineState::VALUES.get(usize::from(to.engine)).copied().unwrap_or_default();
        let reason = REASONS.get(usize::from(to.reason)).copied();
        let old = self.with_engine_mut(|e| {
            e.speed = f64::from(to.rpm);
            e.reason = reason;
            if e.state == state { state } else { e.transition(state) }
        });
        if old != state {
            self.engine_heard(state, reason);
        }
    }

    /// `seconds` further on its way.
    pub(crate) fn follow(&self, seconds: f32) {
        let next = {
            let mut st = self.st_mut();
            let Some(f) = st.elsewhere.as_mut() else { return };
            if f.since > f.span + 1.0 {
                return;
            }
            f.since += seconds;
            (f.now(), f.to)
        };
        self.put(next.0, &next.1);
    }

    fn put(&self, (at, q): ([f32; 3], [f32; 4]), to: &Motion) {
        let (ox, oy) = env::offset();
        let wheels = self.script().map_or(0, |s| s.borrow().wheel_count()).min(4);
        let id = {
            let mut st = self.st_mut();
            let t = &mut st.jni_transform;
            t.origin = Vector3f::new(at[0] - ox, at[2], at[1] - oy);
            t.set_rotation(&Quaternionf::new(q[0], q[1], q[2], q[3]));
            st.jni_linear_velocity = Vector3f::new(to.velocity[0], to.velocity[1], to.velocity[2]);
            st.jni_speed = to.kmh;
            st.jni_is_collide = false;
            for (w, is) in st.wheel_info.iter_mut().zip(&to.wheels) {
                *w = WheelInfo { steering: is[0], rotation: is[1], skid_info: is[2], suspension_length: is[3] };
            }
            if st.poly.t != st.jni_transform {
                st.poly_dirty = true;
            }
            i32::from(st.vehicle_id)
        };
        let mut all = [0.0f32; crate::physics::PHYSICS_PARAM_COUNT];
        all[..3].copy_from_slice(&at);
        all[3..7].copy_from_slice(&q);
        all[7..10].copy_from_slice(&to.velocity);
        all[10] = wheels as f32 + 0.1;
        for (i, w) in to.wheels.iter().enumerate() {
            all[11 + 4 * i..15 + 4 * i].copy_from_slice(w);
        }
        Bullet::call(|b| b.set_own_vehicle_physics(id, &mut all, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(at: [f32; 3], kmh: f32, engine: EngineState) -> Motion {
        Motion {
            at,
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [kmh / 3.6, 0.0, 0.0],
            kmh,
            engine: engine as u8,
            reason: 255,
            rpm: 2000.0,
            throttle: 0.5,
            gear: 2,
            pedals: Pedals { gas: true, ..Default::default() },
            wheels: [[0.1, 0.2, 1.0, 0.3]; 4],
        }
    }

    #[test]
    fn it_goes_where_it_is_told_little_by_little() {
        let v = BaseVehicle::new();
        v.set_elsewhere(true);
        v.told_motion(told([100.0, 200.0, 0.5], 36.0, EngineState::Idle));
        // The first time it is far: it jumps.
        v.follow(0.0);
        assert_eq!(v.motion().at, [100.0, 200.0, 0.5]);
        v.follow(0.1);
        v.told_motion(told([102.0, 200.0, 0.5], 36.0, EngineState::Idle));
        v.follow(0.05);
        let at = v.motion().at;
        assert!((at[0] - 101.0).abs() < 0.01, "{at:?}");
        v.follow(0.2);
        let now = v.motion();
        assert!((now.at[0] - 102.0).abs() < 0.01 && now.kmh == 36.0 && now.gear == 2, "{now:?}");
        assert_eq!(now.wheels[3], [0.1, 0.2, 1.0, 0.3]);
        // It is ours again, and goes on.
        v.set_elsewhere(false);
        assert!(!v.is_elsewhere() && v.motion().kmh == 36.0);
        v.told_motion(told([0.0, 0.0, 0.0], 0.0, EngineState::Idle));
        assert_eq!(v.motion().kmh, 36.0, "one of ours is not told");
    }

    #[test]
    fn it_turns_the_short_way() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let mut to = told([0.0; 3], 0.0, EngineState::Idle);
        to.rotation = [0.0, -half, 0.0, -half];
        let f = Follow { from: ([0.0; 3], [0.0, 0.0, 0.0, 1.0]), to, since: 0.05, span: 0.1 };
        let (_, q) = f.now();
        // A quarter turn is an eighth half way, not three.
        assert!((q[1] - 0.3827).abs() < 0.001 && (q[3] - 0.9239).abs() < 0.001, "{q:?}");
    }
}
