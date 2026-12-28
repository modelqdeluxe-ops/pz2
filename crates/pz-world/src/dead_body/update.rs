//! `IsoDeadBody.updateBodies()`: how the corpses of the loaded map rot,
//! feign death, turn to bones and go, and which of them rise.

use super::corpses::{chunks_with_corpses, none_in};
use crate::save::visual::{CorpseVisual, DeadBodyRef, IsoDeadBody};
use crate::IsoCell;

/// Inputs to [`update_bodies`] from the live world clock and sandbox.
#[derive(Clone, Copy)]
pub struct DeadBodyUpdateConfig<'a> {
    /// `GameTime.getInstance().getWorldAgeHours()`.
    pub world_age_hours: f32,
    /// Sandbox `HoursForCorpseRemoval` (hours until a corpse is removed;
    /// `<= 0.0` and they stay as they fell).
    pub hours_for_corpse_removal: f32,
    /// Sandbox `ZombieLore.DisableFakeDead`: 1, the ones that feigned it
    /// when they fell; 2, any corpse may start to; 3, none wakes up.
    pub fake_dead: i32,
    /// How often maggots come, one in so many; `None` in winter or without
    /// them.
    pub maggots: Option<i32>,
    /// Sandbox `MaggotSpawn`: 1, also on the ground around.
    pub maggots_around: bool,
    /// Whether a player on foot is near enough to a corpse lying there, and
    /// sees it, for one that feigns to wake up.
    pub player_near: &'a dyn Fn(f32, f32, (i32, i32, i32)) -> bool,
    /// `Rand.Next(n)`.
    pub rand: &'a dyn Fn(i32) -> i32,
}

/// Burn duration (seconds) after which a burning corpse is destroyed
/// (`IsoDeadBody.burnTimer` threshold).
pub const BURN_REMOVAL_SECONDS: f32 = 40.0;

/// Where maggots come out.
#[derive(Debug)]
pub enum Maggots {
    /// Among what the corpse carries.
    In(DeadBodyRef),
    /// On the ground of its square.
    Around((i32, i32, i32)),
}

/// What one [`update_bodies`] tick changed across the loaded cell.
#[derive(Debug, Default)]
pub struct DeadBodyUpdateReport {
    /// Squares from which a decomposed or burnt corpse was removed.
    pub removed: Vec<(i32, i32, i32)>,
    /// Corpses whose `reanimate_time` elapsed and were removed from their
    /// square so the engine can spawn a live reanimated zombie.
    pub reanimated: Vec<DeadBodyRef>,
    /// The maggots, and whether what they come from makes them poisonous.
    pub maggots: Vec<(Maggots, bool)>,
}

enum Fate {
    Stays,
    Goes,
    Rises,
}

/// `updateAnimalRotting`: fresh, rotten, bloody bones, clean bones.
fn animal_rots(body: &mut IsoDeadBody, now: f32, per_stage: f32) -> Fate {
    let age = now - body.death_time;
    let stages = (age / per_stage) as i32;
    let mut stage = stages + body.animal_rot_stage_at_death;
    if stages < 4 {
        stage = stage.clamp(-1, 4);
    }
    let CorpseVisual::Animal { rot_stage, .. } = &mut body.visual else { return Fate::Stays };
    let changes = stage != i32::from(*rot_stage);
    if changes && stage > 4 {
        return Fate::Goes;
    }
    if changes {
        *rot_stage = stage as i8;
        if stage >= 2 {
            body.say("parts", false);
            body.say("skeleton", true);
        }
        body.say("animalRotStage", f64::from(stage));
    }
    body.say("deathAge", f64::from(age));
    Fate::Stays
}

/// `updateRotting`.
fn human_rots(
    body_ref: &DeadBodyRef,
    body: &mut IsoDeadBody,
    at: (i32, i32, i32),
    cfg: &DeadBodyUpdateConfig<'_>,
    per_stage: f32,
    maggots: &mut Vec<(Maggots, bool)>,
) {
    if body.was_skeleton {
        return;
    }
    let one_in = |n: i32| (cfg.rand)(n) == 0;
    let stages = ((cfg.world_age_hours - body.death_time) / per_stage) as i32;
    let mut stage = body.zombie_rot_stage_at_death + stages;
    if stages < 3 {
        stage = stage.clamp(1, 3);
    }
    let CorpseVisual::Human(look) = &mut body.visual else { return };
    let steps = stage - i32::from(look.zombie_rot_stage);
    if stage <= 3 && steps != 0 {
        look.zombie_rot_stage = stage as i8;
        if one_in(100) && body.was_zombie && cfg.fake_dead == 2 {
            body.fake_dead = true;
            if one_in(5) {
                body.crawling = true;
            }
        }
        let Some(chance) = cfg.maggots else { return };
        for _ in 0..steps {
            if one_in(chance) {
                maggots.push((Maggots::In(body_ref.clone()), body.was_zombie));
            }
            if one_in(chance * 2) && cfg.maggots_around {
                maggots.push((Maggots::Around(at), body.was_zombie));
            }
        }
    } else if stages == 3 && one_in(7) {
        look.beard_model = Some(String::new());
        look.hair_model = Some(String::new());
        look.skin_texture = ((cfg.rand)(2) + 1) as i8;
        body.was_skeleton = true;
        body.leave_nothing();
    }
}

/// `updateFakeDead`: one that feigned it gets up half an hour later at the
/// earliest, once somebody comes near.
fn wakes_up(body: &IsoDeadBody, at: (i32, i32, i32), cfg: &DeadBodyUpdateConfig<'_>) -> bool {
    body.fake_dead
        && !body.is_skeleton()
        && cfg.fake_dead != 3
        && body.death_time + 0.5 <= cfg.world_age_hours
        && (cfg.player_near)(body.base.x, body.base.y, at)
}

fn fate(
    body_ref: &DeadBodyRef,
    at: (i32, i32, i32),
    cfg: &DeadBodyUpdateConfig<'_>,
    maggots: &mut Vec<(Maggots, bool)>,
) -> Fate {
    let Ok(mut body) = body_ref.try_borrow_mut() else { return Fate::Stays };
    let body = &mut *body;
    let now = cfg.world_age_hours;
    if body.burn_timer >= BURN_REMOVAL_SECONDS {
        return Fate::Goes;
    }
    if body.animal.is_none() && body.reanimate_time > 0.0 && now >= body.reanimate_time {
        return Fate::Rises;
    }
    let hours = cfg.hours_for_corpse_removal;
    if hours <= 0.0 {
        return Fate::Stays;
    }
    if body.animal.is_some() {
        return animal_rots(body, now, hours / 4.0);
    }
    let per_stage = hours / 3.0;
    if body.death_time > now {
        body.death_time = now;
        if let CorpseVisual::Human(look) = &mut body.visual {
            look.zombie_rot_stage = body.zombie_rot_stage_at_death as i8;
        }
    }
    if wakes_up(body, at, cfg) {
        return Fate::Rises;
    }
    // Those who were never zombies stay (a server may have them removed).
    if !body.was_zombie {
        return Fate::Stays;
    }
    human_rots(body_ref, body, at, cfg, per_stage, maggots);
    let lasts = hours + if body.was_skeleton { per_stage } else { 0.0 };
    if now - body.death_time < lasts {
        Fate::Stays
    } else {
        Fate::Goes
    }
}

/// Runs one `IsoDeadBody.updateBodies()` pass over the corpses in `cell`.
pub fn update_bodies(cell: &mut IsoCell, cfg: DeadBodyUpdateConfig<'_>) -> DeadBodyUpdateReport {
    let mut report = DeadBodyUpdateReport::default();
    for (wx, wy) in chunks_with_corpses(cell) {
        let Some(chunk) = cell.chunks.get(&(wx, wy)) else { continue };
        let mut bodies_left = false;
        for sq_ref in chunk.squares() {
            let has_bodies = sq_ref
                .try_borrow()
                .map(|sq| !sq.static_moving.is_empty());
            if !has_bodies.unwrap_or(true) {
                continue;
            }
            let Ok(mut sq) = sq_ref.try_borrow_mut() else {
                bodies_left = true;
                continue;
            };
            let at = (sq.x, sq.y, sq.z);
            let mut i = 0;
            while i < sq.static_moving.len() {
                let body_ref = sq.static_moving[i].clone();
                match fate(&body_ref, at, &cfg, &mut report.maggots) {
                    Fate::Stays => i += 1,
                    Fate::Goes => {
                        sq.static_moving.remove(i);
                        report.removed.push(at);
                    }
                    Fate::Rises => {
                        sq.static_moving.remove(i);
                        report.removed.push(at);
                        report.reanimated.push(body_ref);
                    }
                }
            }
            bodies_left |= !sq.static_moving.is_empty();
        }
        if !bodies_left {
            none_in((wx, wy));
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save::visual::{HumanVisual, IsoDeadBody};
    use crate::{IsoChunk, IsoGridSquare};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn cell_with_body(body: IsoDeadBody) -> (IsoCell, DeadBodyRef) {
        let mut cell = IsoCell::default();
        let mut chunk = IsoChunk::new(0, 0);
        let mut sq = IsoGridSquare::new(3, 4, 0);
        let body_ref = Rc::new(RefCell::new(body));
        sq.push_corpse(body_ref.clone());
        chunk.set_square(3, 4, 0, Some(sq.into()));
        cell.chunks.insert((0, 0), chunk);
        (cell, body_ref)
    }

    /// At `now`, with a hundred hours until they go; `rand` answers every
    /// draw.
    fn after<'a>(now: f32, rand: &'a dyn Fn(i32) -> i32) -> DeadBodyUpdateConfig<'a> {
        DeadBodyUpdateConfig {
            world_age_hours: now,
            hours_for_corpse_removal: 100.0,
            fake_dead: 1,
            maggots: None,
            maggots_around: true,
            player_near: &|_, _, _| false,
            rand,
        }
    }

    fn zombie() -> IsoDeadBody {
        let mut body = IsoDeadBody::for_tests(3.5, 4.5, 0.0);
        body.death_time = 10.0;
        body.reanimate_time = -1.0;
        body.was_zombie = true;
        body.zombie_rot_stage_at_death = 1;
        body.visual = CorpseVisual::Human(Box::new(HumanVisual::new(17)));
        body
    }

    fn stage(body: &DeadBodyRef) -> i8 {
        match &body.borrow().visual {
            CorpseVisual::Human(look) => look.zombie_rot_stage,
            CorpseVisual::Animal { rot_stage, .. } => *rot_stage,
        }
    }

    fn lies(cell: &IsoCell) -> bool {
        !cell.get_grid_square(3, 4, 0).unwrap().borrow().static_moving.is_empty()
    }

    #[test]
    fn a_zombie_rots_in_three_stages_turns_to_bones_and_goes() {
        let (mut cell, body) = cell_with_body(zombie());
        let last = |n: i32| n - 1;
        for (now, is) in [(20.0, 1), (50.0, 2), (80.0, 3)] {
            let r = update_bodies(&mut cell, after(now, &last));
            assert!(r.removed.is_empty() && r.maggots.is_empty());
            assert_eq!(stage(&body), is, "{now}");
            assert!(!body.borrow().was_skeleton);
        }
        // A hundred hours after it died it goes, unless it turned to bones.
        update_bodies(&mut cell, after(111.0, &last));
        assert!(!lies(&cell));

        let (mut cell, body) = cell_with_body(zombie());
        update_bodies(&mut cell, after(80.0, &last));
        update_bodies(&mut cell, after(111.0, &|_| 0));
        assert!(lies(&cell) && body.borrow().was_skeleton);
        update_bodies(&mut cell, after(144.0, &|_| 0));
        assert!(!lies(&cell));
    }

    #[test]
    fn maggots_come_out_when_it_rots() {
        let (mut cell, body) = cell_with_body(zombie());
        let first = |_: i32| 0;
        update_bodies(&mut cell, after(20.0, &|n| n - 1));
        let cfg = DeadBodyUpdateConfig { maggots: Some(5), ..after(50.0, &first) };
        let r = update_bodies(&mut cell, cfg);
        assert!(matches!(&r.maggots[..], [(Maggots::In(b), true), (Maggots::Around((3, 4, 0)), true)] if Rc::ptr_eq(b, &body)));
        assert!(!body.borrow().fake_dead, "only with that option");
        assert!(update_bodies(&mut cell, cfg).maggots.is_empty());
    }

    #[test]
    fn one_that_feigns_wakes_up_when_somebody_comes() {
        let mut z = zombie();
        z.fake_dead = true;
        let (mut cell, body) = cell_with_body(z);
        let last = |n: i32| n - 1;
        assert!(update_bodies(&mut cell, after(11.0, &last)).reanimated.is_empty());
        let near = DeadBodyUpdateConfig { player_near: &|x, y, at| (x, y, at) == (3.5, 4.5, (3, 4, 0)), ..after(10.4, &last) };
        assert!(update_bodies(&mut cell, near).reanimated.is_empty(), "too soon");
        assert!(update_bodies(&mut cell, DeadBodyUpdateConfig { fake_dead: 3, world_age_hours: 11.0, ..near }).reanimated.is_empty());
        let r = update_bodies(&mut cell, DeadBodyUpdateConfig { world_age_hours: 11.0, ..near });
        assert!(Rc::ptr_eq(&r.reanimated[0], &body) && r.removed == [(3, 4, 0)] && !lies(&cell));
    }

    #[test]
    fn an_animal_turns_to_bones_and_says_so() {
        let mut body = zombie();
        body.was_zombie = false;
        body.animal = Some(Default::default());
        body.visual = CorpseVisual::Animal { skin_texture_name: "cow".into(), rot_stage: 0 };
        let (mut cell, body) = cell_with_body(body);
        let last = |n: i32| n - 1;
        update_bodies(&mut cell, after(20.0, &last));
        assert_eq!(stage(&body), 0);
        assert_eq!(body.borrow_mut().install_runtime_mod_data().unwrap().get_str("deathAge").as_num(), Some(10.0));
        update_bodies(&mut cell, after(40.0, &last));
        assert!(stage(&body) == 1 && !body.borrow().is_skeleton());
        update_bodies(&mut cell, after(61.0, &last));
        assert!(stage(&body) == 2 && body.borrow().is_skeleton());
        update_bodies(&mut cell, after(120.0, &last));
        assert!(stage(&body) == 4 && lies(&cell));
        update_bodies(&mut cell, after(136.0, &last));
        assert!(!lies(&cell));
    }

    /// The pass goes by the chunks that were given a corpse: it finds those
    /// of chunks that come and go, and archive copies' own.
    #[test]
    fn corpses_are_found_wherever_their_chunk_is() {
        let last = |n: i32| n - 1;
        let (mut cell, body) = cell_with_body(zombie());
        let chunk = cell.chunks.remove(&(0, 0)).unwrap();
        update_bodies(&mut cell, after(50.0, &last));
        assert_eq!(stage(&body), -1);
        let copy = {
            let sq = chunk.get_grid_square(3, 4, 0).unwrap();
            let copy = sq.borrow().try_archive_copy().unwrap();
            copy
        };
        cell.chunks.insert((0, 0), chunk);
        update_bodies(&mut cell, after(50.0, &last));
        assert_eq!(stage(&body), 2);
        // The corpse goes: the chunk is no longer looked at, until it is
        // given another.
        cell.get_grid_square(3, 4, 0).unwrap().borrow_mut().static_moving.remove(0);
        update_bodies(&mut cell, after(80.0, &last));
        assert!(chunks_with_corpses(&cell).is_empty());
        let body = copy.static_moving[0].clone();
        cell.get_grid_square(3, 4, 0).unwrap().borrow_mut().push_corpse(body.clone());
        update_bodies(&mut cell, after(80.0, &last));
        assert_eq!(stage(&body), 3);
        assert_eq!(chunks_with_corpses(&cell), vec![(0, 0)]);
    }

    #[test]
    fn one_due_to_rise_does() {
        let mut body = zombie();
        body.reanimate_time = 16.5;
        body.was_zombie = false;
        let (mut cell, body) = cell_with_body(body);
        assert!(update_bodies(&mut cell, after(16.0, &|_| 0)).reanimated.is_empty());
        let due = update_bodies(&mut cell, after(16.5, &|_| 0));
        assert!(due.reanimated.len() == 1 && Rc::ptr_eq(&due.reanimated[0], &body) && !lies(&cell));
    }

    #[test]
    fn one_burnt_goes_even_when_none_rots() {
        let mut body = zombie();
        body.burn_timer = BURN_REMOVAL_SECONDS;
        let (mut cell, _) = cell_with_body(body);
        let cfg = DeadBodyUpdateConfig { hours_for_corpse_removal: -1.0, ..after(1.0, &|_| 0) };
        assert_eq!(update_bodies(&mut cell, cfg).removed, vec![(3, 4, 0)]);
        assert!(!lies(&cell));
    }
}
