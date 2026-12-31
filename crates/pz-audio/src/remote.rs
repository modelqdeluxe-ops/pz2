//! The studio as the game reaches it, which never waits for it.
//!
//! The mixer holds the studio while it makes a block: a good part of a frame
//! when much plays. What the game asks meanwhile is left as an order, done
//! in the same order before the next block, and what it wants to know is
//! answered with what was so when the last one ended and what it has ordered
//! since. With the studio free all goes straight to it.

use crate::channels::{ChannelId, SoundId};
use crate::reader::{Guid, GuidSet, IdHasher};
use crate::studio::{hold, InstanceId, PlaybackState, Studio};
use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

pub type Order = Box<dyn FnOnce(&mut Studio) + Send>;
type Map<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;

/// What the mixer left said at the end of a block.
#[derive(Default)]
pub(crate) struct Told {
    /// How each instance is and where, in milliseconds.
    pub instances: Map<InstanceId, (PlaybackState, i64)>,
    /// Where each channel that plays is.
    pub channels: Map<ChannelId, u32>,
}

/// What passes between the game and the mixer without the studio.
#[derive(Default)]
pub struct Post {
    /// The next instance and channel: they have their number before they
    /// are made.
    next_instance: AtomicUsize,
    next_channel: AtomicU64,
    waiting: AtomicBool,
    orders: Mutex<Vec<Order>>,
    told: Mutex<Told>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Post {
    pub(crate) fn instance(&self) -> InstanceId {
        self.next_instance.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn channel(&self) -> ChannelId {
        self.next_channel.fetch_add(1, Ordering::Relaxed)
    }

    /// The orders given since the last time.
    pub(crate) fn take(&self) -> Vec<Order> {
        if !self.waiting.swap(false, Ordering::Acquire) { return Vec::new(); }
        std::mem::take(&mut lock(&self.orders))
    }

    pub(crate) fn tell(&self, tell: impl FnOnce(&mut Told)) {
        tell(&mut lock(&self.told));
    }

    fn put(&self, order: Order) {
        lock(&self.orders).push(order);
        self.waiting.store(true, Ordering::Release);
    }
}

/// The game's end. There is one: orders are done in the order it gives them.
pub struct Remote {
    studio: Arc<Mutex<Studio>>,
    post: Arc<Post>,
    /// The events there are.
    events: GuidSet,
    /// What has been ordered since the studio was last reached makes of these.
    instances: Map<InstanceId, PlaybackState>,
    channels: Map<ChannelId, bool>,
}

impl Remote {
    pub fn new(studio: Arc<Mutex<Studio>>) -> Remote {
        let (post, events) = {
            let s = hold(&studio);
            (s.post().clone(), s.events().collect())
        };
        Remote { studio, post, events, instances: Map::default(), channels: Map::default() }
    }

    /// The studio, waiting for it if it is being mixed: for what is asked
    /// once, as a game begins.
    pub fn wait(&mut self) -> MutexGuard<'_, Studio> {
        let mut s = hold(&self.studio);
        s.obey_orders();
        self.instances.clear();
        self.channels.clear();
        s
    }

    /// The studio, if nobody is using it, with all that was ordered done.
    fn reach(&mut self) -> Option<MutexGuard<'_, Studio>> {
        let mut s = match self.studio.try_lock() {
            Ok(s) => s,
            Err(TryLockError::Poisoned(s)) => s.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        s.obey_orders();
        self.instances.clear();
        self.channels.clear();
        Some(s)
    }

    /// Does `order` now, or as soon as the studio can.
    pub fn tell(&mut self, order: impl FnOnce(&mut Studio) + Send + 'static) {
        if let Some(mut s) = self.reach() { return order(&mut s); }
        self.post.put(Box::new(order));
    }

    pub fn create_instance(&mut self, event: Guid) -> Option<InstanceId> {
        if let Some(mut s) = self.reach() { return s.create_instance(event); }
        if !self.events.contains(&event) { return None; }
        let id = self.post.instance();
        self.instances.insert(id, PlaybackState::Stopped);
        self.post.put(Box::new(move |s| s.create_as(id, event)));
        Some(id)
    }

    pub fn start(&mut self, id: InstanceId) {
        if let Some(mut s) = self.reach() { return s.start(id); }
        self.instances.insert(id, PlaybackState::Playing);
        self.post.put(Box::new(move |s| s.start(id)));
    }

    pub fn stop(&mut self, id: InstanceId, immediate: bool) {
        if let Some(mut s) = self.reach() { return s.stop(id, immediate); }
        self.instances.insert(id, PlaybackState::Stopped);
        self.post.put(Box::new(move |s| s.stop(id, immediate)));
    }

    pub fn state(&mut self, id: InstanceId) -> PlaybackState {
        if let Some(s) = self.reach() { return s.state(id); }
        if let Some(state) = self.instances.get(&id) { return *state; }
        lock(&self.post.told).instances.get(&id).map_or(PlaybackState::Stopped, |i| i.0)
    }

    pub fn timeline_position_ms(&mut self, id: InstanceId) -> i64 {
        if let Some(s) = self.reach() { return s.timeline_position_ms(id); }
        lock(&self.post.told).instances.get(&id).map_or(0, |i| i.1)
    }

    pub fn set_parameter_by_name(&mut self, id: InstanceId, name: &str, value: f32) {
        if let Some(mut s) = self.reach() {
            s.set_parameter_by_name(id, name, value);
            return;
        }
        let name = name.to_string();
        self.post.put(Box::new(move |s| { s.set_parameter_by_name(id, &name, value); }));
    }

    /// The markers passed since the last time; none while a block is made,
    /// which leaves them for the next.
    pub fn take_timeline_markers(&mut self) -> Vec<(InstanceId, String, i32)> {
        self.reach().map(|mut s| s.take_timeline_markers()).unwrap_or_default()
    }

    /// Plays a sound that was loaded from a file.
    pub fn play(&mut self, sound: SoundId, paused: bool) -> Option<ChannelId> {
        if let Some(mut s) = self.reach() {
            let id = s.post().channel();
            return s.channels.play(id, sound, paused).then_some(id);
        }
        let id = self.post.channel();
        self.channels.insert(id, true);
        self.post.put(Box::new(move |s| { s.channels.play(id, sound, paused); }));
        Some(id)
    }

    pub fn stop_channel(&mut self, id: ChannelId) {
        if let Some(mut s) = self.reach() { return s.channels.stop(id); }
        self.channels.insert(id, false);
        self.post.put(Box::new(move |s| s.channels.stop(id)));
    }

    pub fn is_playing(&mut self, id: ChannelId) -> bool {
        if let Some(s) = self.reach() { return s.channels.is_playing(id); }
        if let Some(playing) = self.channels.get(&id) { return *playing; }
        lock(&self.post.told).channels.contains_key(&id)
    }

    pub fn position_ms(&mut self, id: ChannelId) -> u32 {
        if let Some(s) = self.reach() { return s.channels.position_ms(id); }
        lock(&self.post.told).channels.get(&id).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// While somebody holds the studio every call returns, answers what it
    /// will be, and is done in order once it is let go.
    #[test]
    fn nothing_waits_for_the_studio_and_nothing_is_lost() {
        let event = Guid([7; 16]);
        let mut studio = Studio::new(Default::default());
        studio.add_empty_event(event);
        let studio = Arc::new(Mutex::new(studio));
        let mut remote = Remote::new(studio.clone());
        let early = remote.create_instance(event).unwrap();
        let guard = hold(&studio);
        assert_eq!(remote.create_instance(Guid([9; 16])), None);
        let id = remote.create_instance(event).unwrap();
        assert!(id > early);
        assert_eq!(remote.state(id), PlaybackState::Stopped);
        remote.start(id);
        assert_eq!(remote.state(id), PlaybackState::Playing);
        remote.tell(move |s| s.set_volume(id, 0.25));
        remote.start(early);
        remote.stop(early, true);
        assert_eq!(remote.state(early), PlaybackState::Stopped);
        drop(guard);
        // The mixer comes to them first.
        hold(&studio).mix(&mut [0.0; 256]);
        let guard = hold(&studio);
        assert_eq!(guard.volume(id), Some(0.25));
        assert_eq!(remote.state(early), PlaybackState::Stopped);
        drop(guard);
        assert_eq!(remote.state(early), PlaybackState::Stopped);
    }

    /// The channels too: one is known by its number before it is made.
    #[test]
    fn a_file_played_during_a_block_starts_with_the_next() {
        let studio = Arc::new(Mutex::new(Studio::new(Default::default())));
        let mut remote = Remote::new(studio.clone());
        let pcm = crate::studio::Pcm { channels: 1, data: vec![0.5; 48000] };
        let sound = remote.wait().channels.add_sound(crate::sound_file::SoundFile { pcm, rate: 48000 }, false, false);
        let guard = hold(&studio);
        let channel = remote.play(sound, false).unwrap();
        assert!(remote.is_playing(channel));
        remote.tell(move |s| s.channels.set_volume(channel, 0.5));
        drop(guard);
        let mut out = [0.0; 2048];
        hold(&studio).mix(&mut out);
        assert!((out[2000] - 0.25).abs() < 1.0e-4, "{}", out[2000]);
        let guard = hold(&studio);
        assert_eq!(remote.position_ms(channel), 21);
        remote.stop_channel(channel);
        assert!(!remote.is_playing(channel));
        drop(guard);
        assert!(!remote.is_playing(channel));
    }
}
