//! What some mods bring in Java, answered by the engine itself.
//!
//! «Exhaustive Power Rework» works without it, and better when it finds
//! `EPRBridge`: the power of each region reaches the lights, the fridges and
//! the fumes. It is there only when that mod is on.

use pz_core::supply;
use pz_kahlua::Thread;

use crate::expose::{bool_arg, expose_class, num_arg};

/// The mods of `active` that this engine answers for.
pub fn register(thread: &mut Thread, active: &[String]) {
    let on = |id: &str| active.iter().any(|m| m.trim_start_matches('\\') == id);
    supply::set_in_use(on("ExhaustivePowerRework"));
    if supply::in_use() {
        power_rework(thread);
    }
}

fn power_rework(thread: &mut Thread) {
    const BRIDGE: &str = "pz.mods.EPRBridge";
    const DIP: &str = "pz.mods.EPRAmbientDip";
    let b = expose_class(thread, BRIDGE, Some("java.lang.Object"));
    for (name, set) in [
        ("setPowerGrid", supply::set_grid as fn(bool)),
        ("setWaterSupply", supply::set_water),
        ("setRoomLighting", supply::set_room_lighting),
    ] {
        b.static_fn(name, move |c| {
            set(bool_arg(c, 0));
            Ok(0)
        });
    }
    b.static_fn("setFumeFree", |c| {
        supply::set_fume_free(num_arg(c, 0) as i32, num_arg(c, 1) as i32, bool_arg(c, 2));
        Ok(0)
    });
    // The water and the power are asked for in one place here, always.
    b.static_fn("patchSandbox", |_| Ok(0));
    b.static_fn("reset", |_| {
        supply::reset();
        Ok(0)
    });
    expose_class(thread, DIP, Some("java.lang.Object")).static_fn("setScale", |c| {
        supply::set_ambient_scale(num_arg(c, 0) as f32);
        Ok(0)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_is_there_with_its_mod() {
        let mut t = Thread::new(pz_kahlua::TableRef::new());
        pz_kahlua::stdlib::install(&mut t, None).unwrap();
        register(&mut t, &["\\Other".into()]);
        assert!(t.globals().get_str("EPRBridge").is_nil() && !supply::in_use());
        register(&mut t, &["\\ExhaustivePowerRework".into()]);
        let run = pz_kahlua::stdlib::load_string("EPRBridge.setPowerGrid(true) EPRBridge.setFumeFree(10.0, 20.0, true) EPRAmbientDip.setScale(0.5)", Some("t"), t.globals().clone()).unwrap();
        t.call(&run, &[]).unwrap();
        assert!(supply::grid() && supply::is_fume_free(10, 20));
        assert_eq!(supply::dimmed(1.0), 0.5);
        supply::set_in_use(false);
    }
}
