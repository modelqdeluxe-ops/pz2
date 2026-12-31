//! `zombie.iso.worldgen.maps.BiomeMap` / `BiomeRaster`: the per-cell
//! `biomemap_X_Y.png` images of a map, whose red channel names the biome of
//! each square (through `biome_map_config`) and whose green channel names
//! a zone.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use pz_fs::GameFs;

use crate::defs::BiomeMapEntry;

/// `BiomeMap.Type`: the image band read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BiomeBand {
    Biome = 0,
    Zone = 1,
}

/// `BiomeRaster`: the first two channels of each pixel.
#[derive(Clone, Debug)]
pub struct BiomeRaster {
    pub width: usize,
    pub height: usize,
    /// `x * 2 + band + y * width * 2`.
    pixels: Vec<u8>,
}

impl BiomeRaster {
    /// Decodes a PNG the way `NativeImage` + `ImageData` see it: 8-bit
    /// RGBA, of which the red and green channels are kept.
    pub fn from_png(path: &Path) -> Result<Self, String> {
        let f = std::io::Cursor::new(pz_fs::kept::read(path).map_err(|e| e.to_string())?);
        let mut dec = png::Decoder::new(std::io::BufReader::new(f));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let (w, h) = (info.width as usize, info.height as usize);
        let ch = match info.color_type {
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Indexed => return Err("palette not expanded".into()),
        };
        let mut pixels = vec![0u8; w * h * 2];
        for y in 0..h {
            for x in 0..w {
                let p = &buf[y * info.line_size + x * ch..];
                let (r, g) = if ch < 3 { (p[0], p[0]) } else { (p[0], p[1]) };
                pixels[x * 2 + y * w * 2] = r;
                pixels[x * 2 + 1 + y * w * 2] = g;
            }
        }
        Ok(BiomeRaster {
            width: w,
            height: h,
            pixels,
        })
    }

    /// `getSamples(x, y, w, h, band)`; `None` where the original throws.
    pub fn samples(
        &self,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        band: BiomeBand,
    ) -> Option<Vec<i32>> {
        if x + w > self.width || y + h > self.height {
            return None;
        }
        let mut out = Vec::with_capacity(w * h);
        for i in y..y + h {
            for j in x..x + w {
                out.push(self.pixels[j * 2 + band as usize + i * self.width * 2] as i32);
            }
        }
        Some(out)
    }
}

type RasterCache = HashMap<(i32, i32), Option<std::rc::Rc<BiomeRaster>>>;

/// `BiomeMap`: the pixel-value table and a cache of cell rasters.
pub struct BiomeMap {
    pub entries: HashMap<i32, BiomeMapEntry>,
    maps: Vec<String>,
    fs: std::rc::Rc<GameFs>,
    cache: RefCell<RasterCache>,
    /// Those of the cells next to one that was asked for, which another
    /// thread reads: the game does not wait for them when somebody gets there.
    coming: RefCell<HashMap<(i32, i32), pz_jobs::Job<Option<BiomeRaster>>>>,
}

impl BiomeMap {
    /// `new BiomeMap()` for the maps of `IsoWorld.getMap()` (split on
    /// `;`), searched in order.
    pub fn new(
        fs: std::rc::Rc<GameFs>,
        maps: &[&str],
        entries: HashMap<i32, BiomeMapEntry>,
    ) -> Self {
        BiomeMap {
            entries,
            maps: maps.iter().map(|s| s.to_string()).collect(),
            fs,
            cache: RefCell::new(HashMap::new()),
            coming: RefCell::new(HashMap::new()),
        }
    }

    /// What reads a cell's raster, from the first map that has it.
    fn reading(&self, (cx, cy): (i32, i32)) -> impl FnOnce() -> Option<BiomeRaster> + Send + 'static {
        let of_map = |m: &String| self.fs.resolve(&format!("media/maps/{m}/maps/biomemap_{cx}_{cy}.png"));
        let files: Vec<_> = self.maps.iter().filter_map(of_map).collect();
        move || BiomeRaster::from_png(files.iter().find(|p| p.exists())?).ok()
    }

    /// `getRaster(cell)`: the first map's `biomemap_X_Y.png`, or `None`.
    pub fn raster(&self, cx: i32, cy: i32) -> Option<std::rc::Rc<BiomeRaster>> {
        if let Some(r) = self.cache.borrow().get(&(cx, cy)) {
            return r.clone();
        }
        let began = self.coming.borrow_mut().remove(&(cx, cy));
        let r = match began.map(|job| job.wait()) {
            Some(Some(read)) => read,
            _ => self.reading((cx, cy))(),
        }
        .map(std::rc::Rc::new);
        self.cache.borrow_mut().insert((cx, cy), r.clone());
        let (cache, mut coming) = (self.cache.borrow(), self.coming.borrow_mut());
        for next in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (cx + dx, cy + dy))) {
            if !cache.contains_key(&next) {
                coming.entry(next).or_insert_with(|| pz_jobs::background(self.reading(next)));
            }
        }
        r
    }

    /// `getZones(chunkX, chunkY, type)`: the chunk's 64 pixel values
    /// (`[y * 8 + x]`), or `None`.
    pub fn zones(&self, chunk_x: i32, chunk_y: i32, band: BiomeBand) -> Option<Vec<i32>> {
        let cell_x = chunk_x / 32;
        let cell_y = chunk_y / 32;
        let (dx, dy) = (chunk_x - cell_x * 32, chunk_y - cell_y * 32);
        if dx < 0 || dy < 0 {
            return None;
        }
        let r = self.raster(cell_x, cell_y)?;
        r.samples(dx as usize * 8, dy as usize * 8, 8, 8, band)
    }

    /// `getEntry(pixel)`.
    pub fn entry(&self, pixel: i32) -> Option<&BiomeMapEntry> {
        self.entries.get(&pixel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cells_next_to_one_are_read_before_they_are_asked_for() {
        let dir = std::env::temp_dir().join(format!("pz-biomes-{}", std::process::id()));
        let maps = dir.join("media/maps/Here/maps");
        std::fs::create_dir_all(&maps).unwrap();
        for (x, red) in [(4, 10), (5, 20)] {
            let file = std::fs::File::create(maps.join(format!("biomemap_{x}_7.png"))).unwrap();
            let mut png = png::Encoder::new(file, 256, 256);
            png.set_color(png::ColorType::Rgb);
            png.write_header().unwrap().write_image_data(&[red, 1, 2].repeat(256 * 256)).unwrap();
        }
        let fs = std::rc::Rc::new(GameFs::new(&dir));
        let map = BiomeMap::new(fs, &["Missing", "Here"], HashMap::new());
        assert_eq!(map.zones(4 * 32 + 1, 7 * 32, BiomeBand::Biome), Some(vec![10; 64]));
        assert_eq!(map.coming.borrow().len(), 8);
        assert_eq!(map.zones(5 * 32, 7 * 32 + 3, BiomeBand::Biome), Some(vec![20; 64]));
        assert_eq!(map.zones(5 * 32, 7 * 32 + 3, BiomeBand::Zone), Some(vec![1; 64]));
        assert_eq!(map.zones(6 * 32, 7 * 32, BiomeBand::Biome), None);
        assert!(map.cache.borrow().keys().all(|c| !map.coming.borrow().contains_key(c)));
        drop(map);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
