//! What a graphics card can be asked for: the launcher offers no more than
//! this, and the engine does no more whatever it is asked.

use crate::api::Api;
use crate::{GpuError, MAX_MULTIPLIER};

const NVIDIA: u32 = 0x10DE;

/// The card the game would use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub vendor: u32,
    /// One of its own, not part of the processor.
    pub discrete: bool,
    /// Driven through OpenGL: an old one, without compute shaders.
    pub old: bool,
    /// What it is driven through.
    pub api: Api,
}

impl Card {
    pub fn find() -> Result<Card, GpuError> {
        Api::Best.card().map(|info| Card::of(&info))
    }

    pub(crate) fn of(info: &wgpu::AdapterInfo) -> Card {
        Card {
            name: info.name.clone(),
            vendor: info.vendor,
            discrete: info.device_type == wgpu::DeviceType::DiscreteGpu,
            old: info.backend == wgpu::Backend::Gl,
            api: Api::of(info.backend),
        }
    }

    /// Which generation of NVIDIA's RTX it is: 20, 30, 40, 50...
    pub fn rtx(&self) -> Option<u32> {
        let (_, after) = self.name.split_once("RTX")?;
        // What driver names the card tells the brand too, through OpenGL.
        if self.vendor != NVIDIA && !self.name.contains("NVIDIA") {
            return None;
        }
        // The ones of workstations are numbered in their own way.
        for (family, series) in [("Blackwell", 50), ("Ada", 40)] {
            if after.contains(family) {
                return Some(series);
            }
        }
        let digits: String = after.trim_start().chars().take_while(char::is_ascii_digit).collect();
        match digits.parse::<u32>() {
            Ok(n) if self.name.contains("GeForce") && digits.len() == 4 => Some(n / 100),
            _ => Some(20),
        }
    }

    /// Whether NVIDIA's DLSS is for it: through Vulkan.
    pub fn dlss(&self) -> bool {
        self.rtx().is_some() && self.api == Api::Vulkan
    }

    /// Whether AMD's FSR 3.1 is for it.
    pub fn fsr(&self) -> bool {
        !self.old
    }

    /// The most images shown for each one drawn: as NVIDIA has it, up to
    /// four from the RTX 50 on and two on the RTX 40; two on the rest too, as
    /// with FSR.
    pub fn most_images(&self) -> u32 {
        if self.rtx().is_some_and(|series| series >= 50) {
            MAX_MULTIPLIER
        } else {
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, vendor: u32) -> Card {
        Card { name: name.into(), vendor, discrete: true, old: false, api: Api::Vulkan }
    }

    #[test]
    fn each_card_gets_what_is_for_it() {
        let of = |name: &str, vendor| {
            let c = card(name, vendor);
            (c.rtx(), c.dlss(), c.most_images())
        };
        assert_eq!(of("NVIDIA GeForce RTX 5090", NVIDIA), (Some(50), true, 4));
        assert_eq!(of("NVIDIA GeForce RTX 5070 Laptop GPU", NVIDIA), (Some(50), true, 4));
        assert_eq!(of("NVIDIA GeForce RTX 4070 Laptop GPU", NVIDIA), (Some(40), true, 2));
        assert_eq!(of("NVIDIA GeForce RTX 4090", NVIDIA), (Some(40), true, 2));
        assert_eq!(of("NVIDIA GeForce RTX 3060 Ti", NVIDIA), (Some(30), true, 2));
        assert_eq!(of("NVIDIA GeForce RTX 2060", NVIDIA), (Some(20), true, 2));
        assert_eq!(of("NVIDIA RTX 5000 Ada Generation Laptop GPU", NVIDIA), (Some(40), true, 2));
        assert_eq!(of("NVIDIA RTX PRO 6000 Blackwell", NVIDIA), (Some(50), true, 4));
        assert_eq!(of("NVIDIA RTX A2000", NVIDIA), (Some(20), true, 2));
        assert_eq!(of("NVIDIA GeForce GTX 1660 SUPER", NVIDIA), (None, false, 2));
        assert_eq!(of("AMD Radeon RX 7800 XT", 0x1002), (None, false, 2));
        assert_eq!(of("Intel(R) HD Graphics 2500", 0x8086), (None, false, 2));
        let through_gl = Card { old: true, api: Api::OpenGl, ..card("NVIDIA GeForce RTX 4070/PCIe/SSE2", 0) };
        assert_eq!((through_gl.rtx(), through_gl.dlss(), through_gl.fsr()), (Some(40), false, false));
        let through_dx = Card { api: Api::DirectX12, ..card("NVIDIA GeForce RTX 4070", NVIDIA) };
        assert_eq!((through_dx.rtx(), through_dx.dlss(), through_dx.fsr()), (Some(40), false, true));
    }
}
