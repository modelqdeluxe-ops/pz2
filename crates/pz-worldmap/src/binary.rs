//! `zombie.worldMap.WorldMapBinary`: the `worldmap*.xml.bin` reader
//! (magic `IGMB`, version 2, 256-square cells, a string table, then the
//! cells row by row).

use crate::data::{
    GeometryType, SharedProperties, WorldMapCell, WorldMapFeature, WorldMapGeometry,
    WorldMapPoints, WorldMapProperties,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn some<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let some = self.b.get(self.pos..).and_then(|b| b.first_chunk()).ok_or("EOFException")?;
        self.pos += N;
        Ok(*some)
    }
    /// `InputStream.read()`: -1 at the end.
    fn byte(&mut self) -> i32 {
        self.some().map_or(-1, |[v]| i32::from(v))
    }
    fn int(&mut self) -> Result<i32, String> {
        self.some().map(i32::from_le_bytes)
    }
    fn short(&mut self) -> Result<i16, String> {
        self.some().map(i16::from_le_bytes)
    }
}

/// The string table, and the properties made of it: a map has hundreds of
/// thousands of features and few kinds of them.
#[derive(Default)]
struct Table {
    strings: Vec<Arc<str>>,
    shared: SharedProperties,
    /// By the indices of their strings, as they are written.
    known: HashMap<Vec<(i16, i16)>, Arc<WorldMapProperties>>,
    /// Those of the feature being read.
    now: Vec<(i16, i16)>,
}

impl Table {
    fn string(&self, i: i16) -> Result<&Arc<str>, String> {
        usize::try_from(i).ok().and_then(|i| self.strings.get(i)).ok_or_else(|| format!("invalid string-table index {i}"))
    }

    fn properties(&mut self) -> Result<Arc<WorldMapProperties>, String> {
        if let Some(p) = self.known.get(&self.now) {
            return Ok(p.clone());
        }
        let mut p = WorldMapProperties::default();
        for &(k, v) in &self.now {
            p.map.insert(self.string(k)?.clone(), self.string(v)?.clone());
        }
        let p = self.shared.get_or_create(p);
        self.known.insert(self.now.clone(), p.clone());
        Ok(p)
    }
}

/// `read(filePath, data)`: the cells, or the `IOException` message.
pub fn read(path: &Path) -> Result<Vec<WorldMapCell>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    read_bytes(&bytes)
}

pub fn read_bytes(bytes: &[u8]) -> Result<Vec<WorldMapCell>, String> {
    let mut r = Reader { b: bytes, pos: 0 };
    if (r.byte(), r.byte(), r.byte(), r.byte()) != (73, 71, 77, 66) {
        return Err("invalid format (magic doesn't match)".into());
    }
    let version = r.int()?;
    if !(1..=2).contains(&version) {
        return Err(format!("unrecognized version {version}"));
    }
    if version == 1 {
        return Err("version 1 (cell size 300) is not supported".into());
    }
    let cell_size = r.int()?;
    let width = r.int()?;
    let height = r.int()?;
    if cell_size != 256 {
        return Err(format!("unsupported cell size {cell_size}"));
    }
    // readStringTable: little-endian length, then the bytes read as
    // GameWindow.ReadString (UTF-8).
    let mut table = Table::default();
    let n = r.int()?;
    for _ in 0..n {
        let len = r.short()?.max(0) as usize;
        let end = (r.pos + len).min(bytes.len());
        table.strings.push(String::from_utf8_lossy(&bytes[r.pos..end]).into());
        r.pos = end;
    }
    let mut cells = Vec::new();
    for _ in 0..height {
        for _ in 0..width {
            if let Some(c) = parse_cell(&mut r, &mut table)? {
                cells.push(c);
            }
        }
    }
    Ok(cells)
}

fn parse_cell(r: &mut Reader, table: &mut Table) -> Result<Option<WorldMapCell>, String> {
    let x = r.int()?;
    if x == -1 {
        return Ok(None);
    }
    let y = r.int()?;
    let mut cell = WorldMapCell::new(x, y);
    let n = r.int()?;
    for _ in 0..n {
        // parseGeometry
        let kind = GeometryType::value_of(table.string(r.short()?)?).ok_or("No enum constant")?;
        let mut g = WorldMapGeometry::new(kind);
        let rings = r.byte();
        for _ in 0..rings {
            let np = r.short()? as i32;
            let first = cell.points.len();
            for _ in 0..np {
                let px = r.short()?;
                let py = r.short()?;
                cell.points.push(px);
                cell.points.push(py);
            }
            g.points.push(WorldMapPoints {
                first_point: first,
                point_count: np.max(0) as usize,
                min_x: 0,
                min_y: 0,
                max_x: 0,
                max_y: 0,
            });
        }
        g.calculate_bounds(&cell.points);
        // parseFeatureProperties
        let np = r.byte();
        table.now.clear();
        for _ in 0..np {
            table.now.push((r.short()?, r.short()?));
        }
        let properties = table.properties()?;
        cell.features.push(WorldMapFeature {
            geometry: Some(g),
            properties,
        });
    }
    Ok(Some(cell))
}
