//! What each may do (`zombie.characters.Role`): among friends everybody is a
//! plain player, with no powers over the rest.

use std::any::Any;

use pz_kahlua::{LuaObject, Thread, Value};

use crate::expose::expose_class;

const ROLE: &str = "zombie.characters.Role";

struct Role;

impl LuaObject for Role {
    fn class_name(&self) -> &str {
        ROLE
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

thread_local! {
    static PLAIN: std::rc::Rc<Role> = std::rc::Rc::new(Role);
}

pub(crate) fn plain() -> Value {
    PLAIN.with(|r| Value::Object(r.clone()))
}

pub(crate) fn register(thread: &mut Thread) {
    let b = expose_class(thread, ROLE, None);
    b.method("getName", |c| Ok(c.push(Value::str("user"))));
    b.method("getDescription", |c| Ok(c.push(Value::str(""))));
    b.method("getPosition", |c| Ok(c.push(2000.0)));
    b.method("getColor", |c| Ok(c.push(crate::bind_misc_classes::color_value_of(0.9, 0.9, 0.9, 1.0))));
    for name in ["hasCapability", "hasAdminTool", "hasAdminPower"] {
        b.method(name, |c| Ok(c.push(false)));
    }
}
