//! Compiled Lua as bytes: what a start compiled, the next one only reads
//! (`pz_jobs::kept`), and the threads that have nothing to do compile what
//! the one of the game is going to ask for.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use pz_jobs::ahead::Ahead;
use pz_jobs::kept;

use crate::compiler::compile;
use crate::value::Value;
use crate::vm::Prototype;
use crate::LuaError;

/// What [`pack`] writes: another number when it or the compiler change.
const FORM: &str = "lua1";

/// Files being compiled before anybody asks ([`begin`]).
static AHEAD: Ahead<Option<Vec<u8>>> = Ahead::new();

/// The name in messages: what follows the last `/`.
fn base_of(filename: &str) -> &str {
    filename.rsplit('/').next().unwrap_or(filename)
}

fn compile_file(path: &Path, filename: &str) -> io::Result<Result<Prototype, LuaError>> {
    let bytes = kept::read_once(path)?;
    let base = base_of(filename);
    Ok(compile(&String::from_utf8_lossy(&bytes), Some(base), Some(base), Some(filename)))
}

/// Whether another start compiled `file`.
fn is_kept(file: &Path) -> bool {
    kept::has_made(file, FORM)
}

/// Compiles `files`, those not kept from another start, on the other threads.
/// One that cannot be says so when [`compiled`] is asked for it.
pub fn begin(files: impl IntoIterator<Item = PathBuf>) {
    for path in files.into_iter().filter(|f| !is_kept(f)) {
        let of = path.clone();
        AHEAD.begin(path, move || {
            let packed = pack(&compile_file(&of, &of.to_string_lossy().replace('\\', "/")).ok()?.ok()?);
            kept::keep_made(&of, FORM, packed.clone());
            Some(packed)
        });
    }
}

/// The file `filename` compiled, with its base name as the name of the chunk;
/// and as bytes, for who reads it elsewhere.
pub fn compiled(filename: &str) -> io::Result<Result<(Prototype, Vec<u8>), LuaError>> {
    let path = Path::new(filename);
    let known = AHEAD.take(path).flatten().or_else(|| kept::made(path, FORM));
    if let Some((packed, p)) = known.and_then(|k| unpack(&k, Some(base_of(filename)), Some(filename)).map(|p| (k, p))) {
        return Ok(Ok((p, packed)));
    }
    Ok(compile_file(path, filename)?.map(|p| {
        let packed = pack(&p);
        kept::keep_made(path, FORM, packed.clone());
        (p, packed)
    }))
}

struct Writer<'a> {
    out: Vec<u8>,
    /// Every text, once.
    texts: Vec<&'a str>,
    known: HashMap<&'a str, u64>,
}

fn number(out: &mut Vec<u8>, mut n: u64) {
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

impl<'a> Writer<'a> {
    fn text(&mut self, s: &'a str) {
        let texts = &mut self.texts;
        let n = *self.known.entry(s).or_insert_with(|| {
            texts.push(s);
            texts.len() as u64 - 1
        });
        number(&mut self.out, n);
    }

    fn prototype(&mut self, p: &'a Prototype) {
        let flags = u8::from(p.is_vararg) | u8::from(p.name.is_some()) << 1 | u8::from(p.file.is_some()) << 2 | u8::from(p.filename.is_some()) << 3;
        self.out.extend([flags, p.num_params, p.num_upvalues, p.max_stack_size]);
        if let Some(name) = &p.name {
            self.text(name);
        }
        number(&mut self.out, p.code.len() as u64);
        self.out.extend(p.code.iter().flat_map(|op| op.to_le_bytes()));
        number(&mut self.out, p.lines.len() as u64);
        let mut last = 0i32;
        for &line in &p.lines {
            let by = line.wrapping_sub(last);
            number(&mut self.out, u64::from((by << 1 ^ by >> 31) as u32));
            last = line;
        }
        number(&mut self.out, p.constants.len() as u64);
        for c in &p.constants {
            match c {
                Value::Bool(b) => self.out.push(1 + u8::from(*b)),
                Value::Num(n) => {
                    self.out.push(3);
                    self.out.extend(n.to_bits().to_le_bytes());
                }
                Value::Str(s) => {
                    self.out.push(4);
                    self.text(s);
                }
                // The compiler makes no other.
                _ => self.out.push(0),
            }
        }
        number(&mut self.out, p.locvars.len() as u64);
        p.locvars.iter().for_each(|v| self.text(v));
        number(&mut self.out, p.prototypes.len() as u64);
        p.prototypes.iter().for_each(|p| self.prototype(p));
    }
}

/// `p` and all inside it, but for the names of its file.
pub fn pack(p: &Prototype) -> Vec<u8> {
    let mut w = Writer { out: Vec::new(), texts: Vec::new(), known: HashMap::new() };
    w.prototype(p);
    let mut out = Vec::with_capacity(w.out.len() + w.texts.iter().map(|t| t.len() + 2).sum::<usize>());
    number(&mut out, w.texts.len() as u64);
    for t in &w.texts {
        number(&mut out, t.len() as u64);
        out.extend(t.as_bytes());
    }
    out.extend(w.out);
    out
}

struct Reader<'a> {
    left: &'a [u8],
    texts: Vec<Rc<str>>,
    file: Option<Rc<str>>,
    filename: Option<Rc<str>>,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (now, left) = self.left.split_at_checked(n)?;
        self.left = left;
        Some(now)
    }

    fn number(&mut self) -> Option<usize> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let (&b, left) = self.left.split_first()?;
            self.left = left;
            n |= u64::from(b & 127) << shift;
            if b < 128 {
                return usize::try_from(n).ok();
            }
        }
        None
    }

    /// How many of something that takes a byte or more there are.
    fn count(&mut self) -> Option<usize> {
        self.number().filter(|n| *n <= self.left.len())
    }

    fn text(&mut self) -> Option<Rc<str>> {
        let n = self.number()?;
        self.texts.get(n).cloned()
    }

    fn prototype(&mut self) -> Option<Prototype> {
        let &[flags, num_params, num_upvalues, max_stack_size] = self.bytes(4)? else { return None };
        let name = if flags & 2 != 0 { Some(self.text()?) } else { None };
        let n = self.count()?;
        let code = self.bytes(n * 4)?.chunks_exact(4).map(|op| u32::from_le_bytes([op[0], op[1], op[2], op[3]])).collect();
        let mut line = 0i32;
        let lines = (0..self.count()?)
            .map(|_| {
                let by = self.number()? as u32;
                line = line.wrapping_add((by >> 1) as i32 ^ -((by & 1) as i32));
                Some(line)
            })
            .collect::<Option<_>>()?;
        let constants = (0..self.count()?)
            .map(|_| {
                Some(match self.bytes(1)?[0] {
                    0 => Value::Nil,
                    1 => Value::Bool(false),
                    2 => Value::Bool(true),
                    3 => Value::Num(f64::from_bits(u64::from_le_bytes(self.bytes(8)?.try_into().ok()?))),
                    4 => Value::Str(self.text()?),
                    _ => return None,
                })
            })
            .collect::<Option<_>>()?;
        let locvars = (0..self.count()?).map(|_| self.text()).collect::<Option<_>>()?;
        let prototypes = (0..self.count()?).map(|_| self.prototype().map(Rc::new)).collect::<Option<_>>()?;
        Some(Prototype {
            code,
            constants,
            prototypes,
            num_params,
            is_vararg: flags & 1 != 0,
            name,
            lines,
            num_upvalues,
            max_stack_size,
            file: self.file.clone().filter(|_| flags & 4 != 0),
            filename: self.filename.clone().filter(|_| flags & 8 != 0),
            locvars,
            wanted: Default::default(),
        })
    }
}

/// What [`pack`] put in `data`, of the file `filename`; nothing when it is
/// not whole.
pub fn unpack(data: &[u8], file: Option<&str>, filename: Option<&str>) -> Option<Prototype> {
    let mut r = Reader { left: data, texts: Vec::new(), file: file.map(Rc::from), filename: filename.map(Rc::from) };
    r.texts = (0..r.count()?)
        .map(|_| {
            let n = r.count()?;
            std::str::from_utf8(r.bytes(n)?).ok().map(Rc::from)
        })
        .collect::<Option<_>>()?;
    r.prototype().filter(|_| r.left.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "local a, b = 1, -2.5\nT = { x = 'ñu', [3] = true, false }\n\n\nfunction T.f(p, ...)\n  local s = ''\n  \
                       for i = 1, 10 do s = s .. i end\n  return function() a = a + 1 return s, a, p, ... == nil end\nend\nreturn T";

    fn there_and_back(src: &str, file: &str) {
        let p = compile(src, Some(file), Some(file), Some(file)).unwrap();
        let data = pack(&p);
        let q = unpack(&data, Some(file), Some(file)).unwrap();
        assert_eq!(format!("{p:?}"), format!("{q:?}"));
        for end in [0, 1, data.len() / 2, data.len() - 1] {
            assert!(unpack(&data[..end], None, None).is_none());
        }
        assert!(unpack(&[&data[..], &[0]].concat(), None, None).is_none());
    }

    #[test]
    fn what_comes_back_is_what_was_compiled() {
        there_and_back(SRC.replace("... == nil", "nil").as_str(), "t.lua");
        there_and_back("", "empty.lua");
    }

    /// `PZ_LUA=<folder>`: with every file of a real game.
    #[test]
    fn a_whole_game_comes_back() {
        let Some(dir) = std::env::var_os("PZ_LUA") else { return };
        let (mut left, mut files) = (vec![PathBuf::from(dir)], 0);
        while let Some(d) = left.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let path = e.path();
                if path.is_dir() {
                    left.push(path);
                } else if path.extension().is_some_and(|e| e == "lua") {
                    let src = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                    let Ok(p) = compile(&src, Some("f"), Some("f"), Some("d/f")) else { continue };
                    let q = unpack(&pack(&p), Some("f"), Some("d/f")).unwrap();
                    assert!(format!("{p:?}") == format!("{q:?}"), "{}", path.display());
                    files += 1;
                }
            }
        }
        println!("{files} files");
    }

    #[test]
    fn one_compiled_ahead_is_the_same_one() {
        let dir = std::env::temp_dir().join(format!("pz-lua-pack-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (good, bad) = (dir.join("good.lua"), dir.join("bad.lua"));
        std::fs::write(&good, "return 1 + 2").unwrap();
        std::fs::write(&bad, "return (").unwrap();
        // With `/`, as the game always asks.
        let of = |f: &Path| compiled(&f.to_string_lossy().replace('\\', "/")).unwrap().map(|(p, _)| format!("{p:?}")).map_err(|e| e.to_string());
        let alone = (of(&good), of(&bad));
        begin([good.clone(), bad.clone()]);
        assert_eq!((of(&good), of(&bad)), alone);
        assert!(alone.0.is_ok() && alone.1.is_err());
        assert!(compiled(&dir.join("none.lua").to_string_lossy()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
