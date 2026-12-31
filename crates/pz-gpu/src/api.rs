//! What the card is driven through: Vulkan, DirectX 12 or OpenGL. By itself
//! the best there is for the card is taken; the player can choose another,
//! and one that is not there, or does not start, is as if none was chosen.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Api {
    #[default]
    Best,
    Vulkan,
    DirectX12,
    OpenGl,
}

static CHOSEN: AtomicU8 = AtomicU8::new(Api::Best as u8);

/// Those there can be, and what each is called where one is chosen.
pub const NAMES: [(Api, &str); 3] = [(Api::Vulkan, "vulkan"), (Api::DirectX12, "dx12"), (Api::OpenGl, "opengl")];

impl Api {
    /// The one called `name`; the best there is for any other name.
    pub fn named(name: &str) -> Api {
        NAMES.iter().find(|n| n.1 == name).map_or(Api::Best, |n| n.0)
    }

    pub fn name(self) -> &'static str {
        NAMES.iter().find(|n| n.0 == self).map_or("auto", |n| n.1)
    }

    pub(crate) fn of(backend: wgpu::Backend) -> Api {
        match backend {
            wgpu::Backend::Vulkan => Api::Vulkan,
            wgpu::Backend::Dx12 => Api::DirectX12,
            wgpu::Backend::Gl => Api::OpenGl,
            _ => Api::Best,
        }
    }

    /// `asked` with no more than this one.
    pub(crate) fn only(self, mut asked: wgpu::InstanceDescriptor) -> wgpu::InstanceDescriptor {
        match self {
            Api::Best => {}
            Api::Vulkan => asked.backends = wgpu::Backends::VULKAN,
            Api::DirectX12 => asked.backends = wgpu::Backends::DX12,
            Api::OpenGl => asked.backends = wgpu::Backends::GL,
        }
        asked
    }

    /// The card it would drive.
    pub(crate) fn card(self) -> Result<wgpu::AdapterInfo, crate::GpuError> {
        let instance = wgpu::Instance::new(self.only(wgpu::InstanceDescriptor::new_without_display_handle_from_env()));
        let options = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options)).map_err(|e| crate::GpuError::NoAdapter(e.to_string()))?;
        Ok(adapter.get_info())
    }
}

/// From here on the card is driven through `api`, where it can be.
pub fn choose(api: Api) {
    CHOSEN.store(api as u8, Ordering::Relaxed);
}

pub fn chosen() -> Api {
    let n = CHOSEN.load(Ordering::Relaxed);
    NAMES.iter().map(|n| n.0).find(|a| *a as u8 == n).unwrap_or_default()
}

/// What to try, in order: the one chosen, unless it would draw with the
/// processor on a computer that has a card, and the best there is.
pub(crate) fn to_try() -> Vec<Api> {
    let api = chosen();
    // Asking opens every driver there is, and closes it again.
    if api == Api::Best {
        return vec![api];
    }
    let drawn = |a: Api| a.card().map(|c| c.device_type != wgpu::DeviceType::Cpu);
    let good = match drawn(api) {
        Err(_) => false,
        Ok(true) => true,
        Ok(false) => !drawn(Api::Best).unwrap_or(false),
    };
    if good { vec![api, Api::Best] } else { vec![Api::Best] }
}

/// Those this computer can draw with, with its own card.
pub fn there_are() -> Vec<Api> {
    let mut there: Vec<Api> = Vec::new();
    std::thread::scope(|s| {
        // Each one asks its driver, which takes its time.
        let asked = NAMES.map(|(api, _)| s.spawn(move || api.card().is_ok_and(|c| c.device_type != wgpu::DeviceType::Cpu).then_some(api)));
        there.extend(asked.into_iter().filter_map(|a| a.join().ok().flatten()));
    });
    there
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_of_those_there_are() {
        for (api, name) in NAMES {
            assert_eq!((Api::named(name), api.name()), (api, name));
            let asked = api.only(wgpu::InstanceDescriptor::new_without_display_handle());
            assert_eq!(asked.backends.bits().count_ones(), 1);
        }
        assert_eq!((Api::named("auto"), Api::named("glide"), Api::Best.name()), (Api::Best, Api::Best, "auto"));
        let every = wgpu::InstanceDescriptor::new_without_display_handle;
        assert_eq!(Api::Best.only(every()).backends, every().backends);
    }

    /// Whatever the computer that runs this has, it draws with it; one that
    /// it has not leaves it with another. Windows draws with DirectX 12
    /// even without a card.
    #[test]
    fn each_one_there_is_draws() {
        for (api, name) in NAMES {
            let Ok(card) = api.card() else {
                println!("{name}: not here");
                assert!(!(cfg!(windows) && api == Api::DirectX12), "DirectX 12 is part of Windows");
                continue;
            };
            assert_eq!(Api::of(card.backend), api);
            let mut gpu = crate::Gpu::from(crate::Drawer::headless_through(api, 32, 32).unwrap());
            println!("{name}: {}", gpu.adapter());
            assert_eq!(Api::of(gpu.device.adapter_info().backend), api);
            let mut list = pz_render::DrawList::default();
            list.render_rect(0, 0, 16, 32, pz_render::Rgba(1.0, 0.0, 0.0, 1.0));
            let whole = crate::FrameParams { clear: Some([0.0, 0.0, 0.0, 1.0]), ..crate::FrameParams::ui(32, 32) };
            gpu.render_frame(&[(whole, &list)], &mut crate::TextureManager::new());
            let seen = gpu.read_pixels();
            assert_eq!((&seen[..4], &seen[31 * 4..32 * 4]), (&[255, 0, 0, 255][..], &[0, 0, 0, 255][..]), "{name}");
        }
    }
}
