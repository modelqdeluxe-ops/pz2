//! The card, and the thread that writes its frames down.
//!
//! Of a frame the game is only needed for reading its lists and uploading
//! what they draw. Telling the card what to do with it takes longer than
//! that, and twice as long with frame generation, which draws the world once
//! for each image. So the [`Drawer`], which has all that is the card's, goes
//! to a thread of its own with each frame and is back before the next one:
//! whoever needs it meanwhile waits for it.

use std::any::Any;
use std::cell::{Cell, OnceCell};
use std::ops::{Deref, DerefMut};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pz_render::{DrawList, TextureManager};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use super::combiner::Pool;
use super::sending::Queue;
use super::{Begun, Drawer, Faults, FrameParams, GpuError, Upscaling};

/// Why a frame was not finished: what panicked.
type Trouble = Box<dyn Any + Send>;

pub struct Gpu {
    /// Empty while the thread has it.
    drawer: OnceCell<Box<Drawer>>,
    back: Receiver<(Box<Drawer>, Option<Trouble>)>,
    trouble: Cell<Option<Trouble>>,
    /// `None` if there can be no thread.
    frames: Option<Sender<(Box<Drawer>, Begun)>>,
    thread: Option<std::thread::JoinHandle<()>>,
    // What is asked while the drawer may be away.
    faults: Faults,
    shown: Arc<AtomicU64>,
    queue: Queue,
    /// Nanoseconds that writing the last frame down took.
    wrote: Arc<AtomicU64>,
    /// What [`Drawer::set_dynamic_scale`] was asked last and said.
    budget: Option<(Duration, bool)>,
    pub(crate) pool: Pool,
}

impl From<Drawer> for Gpu {
    fn from(drawer: Drawer) -> Self {
        let (frames, todo) = channel::<(Box<Drawer>, Begun)>();
        let (done, back) = channel();
        let wrote = Arc::new(AtomicU64::new(0));
        let took = wrote.clone();
        let thread = std::thread::Builder::new().name("frame writer".into()).spawn(move || {
            while let Ok((mut drawer, begun)) = todo.recv() {
                let start = Instant::now();
                let trouble = catch_unwind(AssertUnwindSafe(|| drawer.finish(begun))).err();
                took.store(start.elapsed().as_nanos() as u64, Relaxed);
                if done.send((drawer, trouble)).is_err() {
                    break;
                }
            }
        });
        Gpu {
            back,
            trouble: Cell::new(None),
            frames: thread.is_ok().then_some(frames),
            thread: thread.ok(),
            faults: drawer.faults.clone(),
            shown: drawer.shown.clone(),
            queue: drawer.queue.clone(),
            wrote,
            budget: None,
            pool: Pool::default(),
            drawer: OnceCell::from(Box::new(drawer)),
        }
    }
}

impl Gpu {
    /// [`Drawer::new`].
    pub fn new<W>(window: Arc<W>, width: u32, height: u32) -> Result<Self, GpuError>
    where
        W: HasWindowHandle + HasDisplayHandle + std::fmt::Debug + Send + Sync + 'static,
    {
        Drawer::new(window, width, height).map(Gpu::from)
    }

    /// [`Drawer::with_upscaling`].
    pub fn with_upscaling<W>(window: Arc<W>, width: u32, height: u32, how: Upscaling) -> Result<Self, GpuError>
    where
        W: HasWindowHandle + HasDisplayHandle + std::fmt::Debug + Send + Sync + 'static,
    {
        Drawer::with_upscaling(window, width, height, how).map(Gpu::from)
    }

    /// [`Drawer::new_headless`].
    pub fn new_headless(width: u32, height: u32) -> Result<Self, GpuError> {
        Drawer::new_headless(width, height).map(Gpu::from)
    }

    /// [`Drawer::prepare_pipelines`].
    pub fn prepare_pipelines(file: std::path::PathBuf) -> Result<usize, GpuError> {
        Drawer::prepare_pipelines(file)
    }

    /// Draws one frame and presents it. Nothing is drawn once the device
    /// is lost; check [`Gpu::error`].
    pub fn render_frame(&mut self, segments: &[(FrameParams, &DrawList)], textures: &mut TextureManager) {
        let begun = self.begin(segments, textures);
        // What went wrong with the last one is this one's trouble.
        if let Some(trouble) = self.trouble.take() {
            resume_unwind(trouble);
        }
        let Some(begun) = begun else { return };
        let Some(frames) = &self.frames else { return self.finish(begun) };
        let Some(drawer) = self.drawer.take() else { return };
        if let Err(back) = frames.send((drawer, begun)) {
            let (mut drawer, begun) = back.0;
            drawer.finish(begun);
            self.drawer = OnceCell::from(drawer);
        }
    }

    /// The first device loss or out-of-memory error, or a texture target
    /// that could not be allocated (its draws are skipped). After a loss
    /// frames are no longer drawn and [`Drawer::try_read_pixels`] fails.
    pub fn error(&self) -> Option<GpuError> {
        self.faults.get()
    }

    /// Images shown on the window so far, the generated ones included.
    pub fn images_shown(&self) -> u64 {
        self.shown.load(Relaxed)
    }

    /// What a frame takes the processor besides reading its lists: other
    /// threads do it, while the game does the next.
    pub fn sending(&self) -> Duration {
        Duration::from_nanos(self.wrote.load(Relaxed)) + self.queue.took()
    }

    /// [`Drawer::set_dynamic_scale`], asked again with each frame.
    pub fn set_dynamic_scale(&mut self, budget: Duration) -> bool {
        if let Some((_, can)) = self.budget.filter(|b| b.0 == budget) {
            return can;
        }
        let can = self.deref_mut().set_dynamic_scale(budget);
        self.budget = Some((budget, can));
        can
    }

    /// [`Drawer::set_world_scale`].
    pub fn set_world_scale(&mut self, scale: f32) {
        self.budget = None;
        self.deref_mut().set_world_scale(scale);
    }
}

impl Deref for Gpu {
    type Target = Drawer;

    fn deref(&self) -> &Drawer {
        self.drawer.get_or_init(|| {
            let (drawer, trouble) = super::cost::for_the_writer(|| self.back.recv()).expect("the thread gives it back whatever happens");
            if trouble.is_some() {
                self.trouble.set(trouble);
            }
            drawer
        })
    }
}

impl DerefMut for Gpu {
    fn deref_mut(&mut self) -> &mut Drawer {
        let _: &Drawer = &*self;
        self.drawer.get_mut().expect("it is here")
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        self.frames = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_render::Rgba;

    fn painted(gpu: &mut Gpu, red: f32) {
        let mut list = DrawList::default();
        list.render_rect(0, 0, 8, 8, Rgba(red, 0.0, 0.0, 1.0));
        gpu.render_frame(&[(FrameParams { clear: Some([0.0; 4]), ..FrameParams::ui(8, 8) }, &list)], &mut TextureManager::new());
    }

    #[test]
    fn each_frame_is_the_last_one_when_it_is_read() {
        let mut gpu = Gpu::new_headless(8, 8).unwrap();
        for n in 1..=40u8 {
            painted(&mut gpu, f32::from(n) / 255.0);
            // Most are asked for at once and some when more were drawn.
            if n % 3 != 0 {
                assert_eq!(gpu.read_pixels()[..4], [n, 0, 0, 255]);
            }
        }
        assert!(gpu.sending() > Duration::ZERO && gpu.error().is_none());
    }

    #[test]
    fn a_frame_that_goes_wrong_is_the_next_ones_trouble() {
        let mut gpu = Gpu::new_headless(8, 8).unwrap();
        painted(&mut gpu, 1.0);
        // Nothing it draws with is there.
        let white = gpu.white.take();
        painted(&mut gpu, 1.0);
        gpu.white = white;
        assert!(catch_unwind(AssertUnwindSafe(|| painted(&mut gpu, 1.0))).is_err());
        painted(&mut gpu, 1.0);
        assert_eq!(gpu.read_pixels()[..4], [255, 0, 0, 255]);
    }
}
