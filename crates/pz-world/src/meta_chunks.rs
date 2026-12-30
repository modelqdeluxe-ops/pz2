//! The chunks of an `IsoMetaCell`. The map has more than four million and
//! nearly all of them are only their number of zombies, so that is what one
//! takes: a byte. Of the others, those next to each other are in the same
//! zones, and what they say is kept once.

use std::sync::Arc;

use rustc_hash::FxHashSet;

use crate::defs::RoomIdx;
use crate::zones::ZoneId;

const CHUNKS: usize = 32 * 32;

/// The rooms and the zones of a chunk that has any.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Lists {
    rooms: Vec<RoomIdx>,
    zones: Vec<ZoneId>,
}

/// `IsoMetaCell.chunkMap`.
#[derive(Debug, Default)]
pub(crate) struct ChunkTable {
    /// A bit for each chunk that exists.
    made: [u64; CHUNKS / 64],
    /// By chunk; empty until there is one.
    intensity: Vec<u8>,
    /// One more than the place in `lists`, or 0; empty until there is one.
    place: Vec<u16>,
    lists: Vec<Arc<Lists>>,
}

/// What chunks of the map say, once each.
pub(crate) type Said = FxHashSet<Arc<Lists>>;

impl ChunkTable {
    pub fn has(&self, i: usize) -> bool {
        self.made[i / 64] >> (i % 64) & 1 != 0
    }

    pub fn get(&self, i: usize) -> Option<IsoMetaChunk<'_>> {
        self.has(i).then(|| {
            let lists = self.place.get(i).and_then(|&p| self.lists.get((p as usize).checked_sub(1)?));
            IsoMetaChunk {
                zombie_intensity: self.intensity[i],
                rooms: lists.map_or(&[], |l| &l.rooms),
                zones: lists.map_or(&[], |l| &l.zones),
            }
        })
    }

    pub fn get_mut(&mut self, i: usize) -> Option<IsoMetaChunkMut<'_>> {
        self.has(i).then(|| IsoMetaChunkMut { table: self, i })
    }

    /// A new chunk without rooms or zones, if there was none.
    pub fn make(&mut self, i: usize, zombie_intensity: u8) {
        if !self.has(i) {
            self.intensity.resize(CHUNKS, 0);
            self.intensity[i] = zombie_intensity;
            self.made[i / 64] |= 1 << (i % 64);
        }
    }

    /// `clearChunk`: one left with neither rooms nor zones is no more.
    pub fn drop_if_empty(&mut self, i: usize) {
        if self.get(i).is_some_and(|c| c.rooms.is_empty() && c.zones.is_empty()) {
            self.made[i / 64] &= !(1 << (i % 64));
        }
    }

    /// Those that exist, in order.
    pub fn iter(&self) -> impl Iterator<Item = IsoMetaChunk<'_>> {
        (0..CHUNKS).filter_map(|i| self.get(i))
    }

    /// `loadZone`: no chunk is in any zone.
    pub fn clear_zones(&mut self) {
        self.lists.iter_mut().filter(|l| !l.zones.is_empty()).for_each(|l| Arc::make_mut(l).zones = Vec::new());
        (0..CHUNKS).for_each(|i| self.drop_if_empty(i));
    }

    /// `compactZoneArray()` of each.
    pub fn compact(&mut self, said: &mut Said) {
        for l in &mut self.lists {
            if let Some(same) = said.get(l) {
                *l = same.clone();
                continue;
            }
            let own = Arc::make_mut(l);
            own.zones.shrink_to_fit();
            own.rooms.shrink_to_fit();
            said.insert(l.clone());
        }
        self.lists.shrink_to_fit();
    }

    fn lists(&mut self, i: usize) -> &mut Lists {
        self.place.resize(CHUNKS, 0);
        if self.place[i] == 0 {
            self.lists.push(Arc::default());
            self.place[i] = self.lists.len() as u16;
        }
        Arc::make_mut(&mut self.lists[self.place[i] as usize - 1])
    }
}

/// `IsoMetaChunk` (rooms, zones and zombie intensity). What is asked of the
/// rooms is in [`crate::meta_grid`], and of the zones in
/// [`crate::meta_zones`].
#[derive(Clone, Copy, Debug)]
pub struct IsoMetaChunk<'a> {
    zombie_intensity: u8,
    pub(crate) rooms: &'a [RoomIdx],
    pub(crate) zones: &'a [ZoneId],
}

impl<'a> IsoMetaChunk<'a> {
    pub fn get_zombie_intensity(&self) -> u8 {
        self.zombie_intensity
    }
    pub fn rooms(&self) -> &'a [RoomIdx] {
        self.rooms
    }
    pub fn zones(&self) -> &'a [ZoneId] {
        self.zones
    }
}

/// An [`IsoMetaChunk`] to be changed.
#[derive(Debug)]
pub struct IsoMetaChunkMut<'a> {
    table: &'a mut ChunkTable,
    i: usize,
}

impl IsoMetaChunkMut<'_> {
    pub fn get_zombie_intensity(&self) -> u8 {
        self.table.intensity[self.i]
    }
    pub fn set_zombie_intensity(&mut self, v: u8) {
        self.table.intensity[self.i] = v;
    }
    pub fn add_room(&mut self, room: RoomIdx) {
        self.table.lists(self.i).rooms.push(room);
    }
    /// Removes the first occurrence.
    pub fn remove_room(&mut self, room: RoomIdx) {
        if self.table.get(self.i).is_some_and(|c| c.rooms.contains(&room)) {
            remove_first(&mut self.table.lists(self.i).rooms, room);
        }
    }
    pub fn clear_rooms(&mut self) {
        if self.table.get(self.i).is_some_and(|c| !c.rooms.is_empty()) {
            self.table.lists(self.i).rooms = Vec::new();
        }
    }
    pub fn add_zone(&mut self, zone: ZoneId) {
        self.table.lists(self.i).zones.push(zone);
    }
    /// Removes the first occurrence.
    pub fn remove_zone(&mut self, zone: ZoneId) {
        if self.table.get(self.i).is_some_and(|c| c.zones.contains(&zone)) {
            remove_first(&mut self.table.lists(self.i).zones, zone);
        }
    }
}

fn remove_first<T: PartialEq>(list: &mut Vec<T>, it: T) {
    if let Some(i) = list.iter().position(|x| *x == it) {
        list.remove(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chunk_is_a_byte_until_it_has_a_room_or_a_zone() {
        let mut t = ChunkTable::default();
        assert!(t.get(1023).is_none() && t.get_mut(1023).is_none());
        t.make(1023, 7);
        t.make(1023, 9);
        t.make(64, 200);
        assert_eq!(t.get(1023).unwrap().get_zombie_intensity(), 7);
        assert_eq!((t.intensity.len(), t.place.len(), t.lists.len()), (CHUNKS, 0, 0));

        let mut c = t.get_mut(64).unwrap();
        c.set_zombie_intensity(3);
        c.add_zone(ZoneId(5));
        c.add_zone(ZoneId(6));
        c.add_zone(ZoneId(5));
        c.add_room(RoomIdx(1));
        c.remove_zone(ZoneId(5));
        c.remove_zone(ZoneId(40));
        let c = t.get(64).unwrap();
        assert_eq!((c.get_zombie_intensity(), c.zones(), c.rooms()), (3, &[ZoneId(6), ZoneId(5)][..], &[RoomIdx(1)][..]));
        assert_eq!(t.iter().map(|c| c.zones().len()).collect::<Vec<_>>(), [2, 0]);
        assert_eq!(t.lists.len(), 1);
    }

    #[test]
    fn one_with_nothing_left_goes() {
        let mut t = ChunkTable::default();
        for i in 0..3 {
            t.make(i, 1);
            t.get_mut(i).unwrap().add_zone(ZoneId(i as u32));
        }
        t.get_mut(1).unwrap().add_room(RoomIdx(4));
        t.drop_if_empty(0);
        assert!(t.has(0));
        t.clear_zones();
        assert!(!t.has(0) && t.has(1) && !t.has(2));
        t.compact(&mut Said::default());
        assert_eq!(t.get(1).unwrap().rooms(), [RoomIdx(4)]);
        // And comes back without what it had.
        t.make(0, 8);
        assert_eq!((t.get(0).unwrap().get_zombie_intensity(), t.get(0).unwrap().zones()), (8, &[][..]));
    }

    #[test]
    fn what_several_say_is_kept_once_until_one_changes() {
        let (mut a, mut b, mut said) = (ChunkTable::default(), ChunkTable::default(), Said::default());
        for i in 0..4 {
            for t in [&mut a, &mut b] {
                t.make(i, 1);
                t.get_mut(i).unwrap().add_zone(ZoneId(7));
            }
        }
        a.compact(&mut said);
        b.compact(&mut said);
        assert_eq!(said.len(), 1);
        assert!(a.lists.iter().chain(&b.lists).all(|l| Arc::ptr_eq(l, &a.lists[0])));
        b.get_mut(2).unwrap().add_zone(ZoneId(8));
        a.get_mut(1).unwrap().remove_zone(ZoneId(7));
        assert_eq!(b.get(2).unwrap().zones(), [ZoneId(7), ZoneId(8)]);
        assert!(a.get(1).unwrap().zones().is_empty());
        assert!([(&a, 0), (&a, 3), (&b, 1)].iter().all(|(t, i)| t.get(*i).unwrap().zones() == [ZoneId(7)]));
    }
}
