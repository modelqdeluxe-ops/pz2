//! What a system keeps of each cell of the map. There are a quarter of a
//! million and a session goes through some tens: each is made the first time
//! somebody looks at it.

use std::cell::OnceCell;
use std::ops::{Index, IndexMut};

/// A cell as it is before anything happens in it.
pub trait MapCell {
    fn at(x: i32, y: i32) -> Self;
}

/// The cells, by rows.
pub struct CellGrid<T> {
    min_x: i32,
    min_y: i32,
    width: usize,
    cells: Vec<OnceCell<Box<T>>>,
}

impl<T> Default for CellGrid<T> {
    fn default() -> Self {
        CellGrid { min_x: 0, min_y: 0, width: 0, cells: Vec::new() }
    }
}

impl<T> std::fmt::Debug for CellGrid<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} cells", self.cells.len())
    }
}

impl<T> CellGrid<T> {
    pub fn new(min_x: i32, min_y: i32, width: i32, height: i32) -> Self {
        let (width, height) = (width.max(0) as usize, height.max(0) as usize);
        CellGrid { min_x, min_y, width, cells: std::iter::repeat_with(OnceCell::new).take(width * height).collect() }
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn clear(&mut self) {
        self.cells = Vec::new();
    }

    /// The cell, if it was made.
    pub fn made(&self, i: usize) -> Option<&T> {
        self.cells.get(i)?.get().map(|c| &**c)
    }
}

impl<T: MapCell> CellGrid<T> {
    fn position(&self, i: usize) -> (i32, i32) {
        (self.min_x + (i % self.width) as i32, self.min_y + (i / self.width) as i32)
    }
}

impl<T: MapCell> Index<usize> for CellGrid<T> {
    type Output = T;

    fn index(&self, i: usize) -> &T {
        self.cells[i].get_or_init(|| {
            let (x, y) = self.position(i);
            Box::new(T::at(x, y))
        })
    }
}

impl<T: MapCell> IndexMut<usize> for CellGrid<T> {
    fn index_mut(&mut self, i: usize) -> &mut T {
        let _ = &self[i];
        self.cells[i].get_mut().expect("just made")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Cell(i32, i32, u32);
    impl MapCell for Cell {
        fn at(x: i32, y: i32) -> Self {
            Cell(x, y, 0)
        }
    }

    #[test]
    fn a_cell_is_made_when_it_is_looked_at() {
        let mut g = CellGrid::<Cell>::new(-3, 10, 4, 5);
        assert_eq!(g.len(), 20);
        assert!((0..20).all(|i| g.made(i).is_none()));
        g[6].2 = 7;
        assert_eq!((g[6].0, g[6].1, g[6].2), (-1, 11, 7));
        assert_eq!((g[19].0, g[19].1), (0, 14));
        assert_eq!((0..25).filter(|&i| g.made(i).is_some()).count(), 2);
        g.clear();
        assert!(g.is_empty());
        assert!(CellGrid::<Cell>::new(0, 0, -1, 4).is_empty());
    }
}
