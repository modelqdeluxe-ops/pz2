//! The methods of the classes, remembered.
//!
//! `object:method()` goes from the class to its table, from there to those
//! of the classes it comes from, and asks each for the name. Scripts call
//! methods all the time, and a mod that goes over everything around the
//! player calls tens of thousands in a row, always the same few. What a class
//! gave for a name is kept here until somebody changes one of the tables the
//! answer went through, as a mod that replaces a method does.

use std::rc::Rc;

use crate::gc::changes;
use crate::table::Wanted;
use crate::{TableRef, Value};

/// A power of two.
const PLACES: usize = 2048;
/// More than classes come one from another.
const DEEPEST: usize = 32;

struct Known {
    /// [`changes`] when it was looked up.
    at: u64,
    class: Box<str>,
    name: Rc<str>,
    /// Nothing if the tables alone do not tell.
    method: Option<Value>,
}

#[derive(Default)]
pub(crate) struct Methods(Vec<Option<Known>>);

impl Methods {
    /// What `object:name` gives for an object of `class`, if it is something
    /// found in tables alone.
    #[inline]
    pub(crate) fn get(&mut self, classes: &TableRef, class: &str, name: &Rc<str>, wanted: &Wanted) -> Option<Value> {
        // Where the texts are tells them apart; which they are, their letters.
        let (a, b) = (class.as_ptr() as usize as u64, Rc::as_ptr(name) as *const u8 as usize as u64);
        let place = (a.rotate_left(32) ^ b).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
        let place = place as usize & (PLACES - 1);
        if let Some(Some(known)) = self.0.get(place) {
            if known.at == changes() && Rc::ptr_eq(&known.name, name) && *known.class == *class {
                return known.method.clone();
            }
        }
        self.look_up(place, classes, class, name, wanted)
    }

    #[cold]
    fn look_up(&mut self, place: usize, classes: &TableRef, class: &str, name: &Rc<str>, wanted: &Wanted) -> Option<Value> {
        let method = find(classes, class, name, wanted);
        if self.0.is_empty() {
            self.0.resize_with(PLACES, || None);
        }
        let known = Known { at: changes(), class: class.into(), name: name.clone(), method: method.clone() };
        if let Some(old) = self.0[place].replace(known) {
            crate::gc::retire_value(old.method.unwrap_or_default());
        }
        method
    }
}

/// As `Thread::table_get` goes, through tables only: a class of which only
/// the ones it comes from have a table, a field that a function answers for
/// and a name nobody has are left to it.
fn find(classes: &TableRef, class: &str, name: &Rc<str>, wanted: &Wanted) -> Option<Value> {
    classes.watch();
    let key = Value::Str(name.clone());
    let mut meta = classes.try_rawget_name(class).ok()?.as_table()?.clone();
    for _ in 0..DEEPEST {
        meta.watch();
        let index = meta.try_rawget_name("__index").ok()?;
        let methods = index.as_table()?;
        methods.watch();
        let found = methods.try_rawget_constant(&key, wanted).ok()?;
        if !found.is_nil() {
            return Some(found);
        }
        meta = methods.try_metatable().ok()??;
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::{NativeFunction, TableRef, Value};

    fn class(thread: &mut crate::Thread, name: &str, parent: Option<&TableRef>) -> (TableRef, TableRef) {
        let (meta, methods) = (TableRef::new(), TableRef::new());
        meta.set_str("__index", methods.clone());
        methods.set_metatable(parent.cloned());
        thread.class_metatables.set_str(name, meta.clone());
        (meta, methods)
    }

    fn says(what: &'static str) -> Value {
        Value::Native(NativeFunction::new(what, move |c: &mut crate::NativeCall<'_>| Ok(c.push(Value::str(what)))))
    }

    struct Tree;
    impl crate::LuaObject for Tree {
        fn class_name(&self) -> &str {
            "Tree"
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// A method that is replaced, added to the class or taken away while the
    /// script that calls it goes on is the new one at the next call.
    #[test]
    fn a_method_somebody_changes_is_not_the_old_one() {
        let mut thread = crate::Thread::new(TableRef::new());
        crate::stdlib::install(&mut thread, None).unwrap();
        let (parent, inherited) = class(&mut thread, "Thing", None);
        let (_, own) = class(&mut thread, "Tree", Some(&parent));
        inherited.set_str("what", says("thing"));
        let env = thread.globals().clone();
        env.set_str("tree", Value::Object(std::rc::Rc::new(Tree)));
        env.set_str("own", own);
        env.set_str("inherited", inherited);
        env.set_str("another", says("another"));
        env.set_str("mine", says("mine"));
        let script = r#"
            local said = {}
            local function ask() said[#said + 1] = tree:what() end
            for i = 1, 5 do
                ask() ask()
                if i == 1 then inherited.what = another end
                if i == 2 then own.what = mine end
                if i == 3 then own.what = nil end
                if i == 4 then inherited.what = function(self) return self == tree and "script" end end
            end
            return table.concat(said, " ")
        "#;
        let script = crate::stdlib::load_string(script, Some("test"), env).unwrap();
        let said = thread.call(&script, &[]).unwrap();
        assert_eq!(said[0].as_str(), Some("thing thing another another mine mine another another script script"));
    }
}
