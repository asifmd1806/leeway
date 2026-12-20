//! Where Studio draws: the person's "Render on" choice in Settings > Studio, for the Edit panel's playback, looks and
//! exports alike.
//!
//! - GPU: a real graphics card draws every frame, effect clips included, and the platform's own decoders and encoders
//!   (VideoToolbox on a Mac, Media Foundation on Windows) read and write the movies where they can. When the computer
//!   has no GPU, the CPU draws and each picture says so.
//! - CPU: Cutlass's software renderer draws every frame on the processor, with Cutlass's own codecs. Effect clips are
//!   GPU shaders; a frame that has one draws it on a software GPU (Mesa's llvmpipe or lavapipe on Linux, WARP on
//!   Windows) when one is installed, and leaves it out, saying so, when none is.
//! - Automatic: the GPU when there is one, else the CPU.

use std::sync::{Arc, OnceLock};

use cutlass_render::Renderer;

/// The person's choice of where to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RenderOn {
    /// The GPU when there is one, else the CPU.
    #[default]
    Automatic,
    /// The GPU; the CPU, saying so, when there is none.
    Gpu,
    /// The CPU, with a software GPU for effect clips.
    Cpu,
}

impl RenderOn {
    pub const ALL: [RenderOn; 3] = [RenderOn::Automatic, RenderOn::Gpu, RenderOn::Cpu];

    /// The word Settings shows and stores.
    pub fn label(self) -> &'static str {
        match self {
            RenderOn::Automatic => "Automatic",
            RenderOn::Gpu => "GPU",
            RenderOn::Cpu => "CPU",
        }
    }

    /// The choice a stored word names; anything else is Automatic.
    pub fn from_label(s: &str) -> RenderOn {
        RenderOn::ALL.into_iter().find(|r| r.label().eq_ignore_ascii_case(s.trim())).unwrap_or_default()
    }
}

/// What a choice opened.
pub struct Device {
    /// The GPU that draws every frame, or None to draw on the CPU.
    pub gpu: Option<Arc<Renderer>>,
    /// Said with each picture: the GPU was chosen and there is none. Empty otherwise.
    pub note: String,
}

/// Open what `on` asks for. Never fails: with no GPU, the CPU draws.
pub fn open(on: RenderOn) -> Device {
    let cpu = |note: String| Device { gpu: None, note };
    match on {
        RenderOn::Cpu => cpu(String::new()),
        RenderOn::Automatic => {
            hardware().map_or_else(|_| cpu(String::new()), |r| Device { gpu: Some(r), note: String::new() })
        }
        RenderOn::Gpu => match hardware() {
            Ok(r) => Device { gpu: Some(r), note: String::new() },
            Err(why) => cpu(format!("Drawn on the CPU: {why}")),
        },
    }
}

/// The software GPU effect clips are drawn on when the CPU draws, opened the first time one is needed.
pub fn software() -> Result<Arc<Renderer>, String> {
    static SOFTWARE: OnceLock<Result<Arc<Renderer>, String>> = OnceLock::new();
    SOFTWARE.get_or_init(|| open_software().map(Arc::new)).clone()
}

/// The computer's GPU, opened once and kept: a real graphics card, never a software one.
fn hardware() -> Result<Arc<Renderer>, String> {
    static HARDWARE: OnceLock<Result<Arc<Renderer>, String>> = OnceLock::new();
    HARDWARE.get_or_init(|| open_hardware().map(Arc::new)).clone()
}

fn open_hardware() -> Result<Renderer, String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    // A card of its own first, then one built into the processor, then any other that is not the CPU.
    let rank = |t: wgpu::DeviceType| match t {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        _ => 3,
    };
    let mut cards: Vec<wgpu::Adapter> =
        adapters.into_iter().filter(|a| a.get_info().device_type != wgpu::DeviceType::Cpu && able(a)).collect();
    cards.sort_by_key(|a| rank(a.get_info().device_type));
    let adapter = cards.into_iter().next().ok_or("no GPU was found")?;
    renderer_on(&adapter).map_err(|e| format!("the GPU did not open ({e})"))
}

fn open_software() -> Result<Renderer, String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: true,
        ..wgpu::RequestAdapterOptions::default()
    }))
    .map_err(|e| format!("no software GPU is installed ({e})"))?;
    if !able(&adapter) {
        return Err("the software GPU runs no compute shaders".into());
    }
    renderer_on(&adapter).map_err(|e| format!("the software GPU did not open ({e})"))
}

/// Whether Cutlass's renderer can run on `adapter`: it needs compute shaders that write textures.
fn able(adapter: &wgpu::Adapter) -> bool {
    adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
        && adapter.limits().max_storage_textures_per_shader_stage > 0
}

fn renderer_on(adapter: &wgpu::Adapter) -> Result<Renderer, wgpu::RequestDeviceError> {
    // What this adapter has, not wgpu's desktop defaults, as Cutlass opens its own.
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("leeway-studio"),
        required_limits: adapter.limits(),
        ..wgpu::DeviceDescriptor::default()
    }))?;
    Ok(Renderer::new(device, queue))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_round_trip_and_unknown_words_are_automatic() {
        for r in RenderOn::ALL {
            assert_eq!(RenderOn::from_label(r.label()), r);
        }
        assert_eq!(RenderOn::from_label("gpu"), RenderOn::Gpu);
        assert_eq!(RenderOn::from_label("quantum"), RenderOn::Automatic);
    }

    #[test]
    fn the_cpu_never_opens_a_gpu() {
        let device = open(RenderOn::Cpu);
        assert!(device.gpu.is_none());
        assert!(device.note.is_empty());
    }

    #[test]
    fn a_gpu_choice_with_no_gpu_says_the_cpu_draws() {
        let device = open(RenderOn::Gpu);
        assert_eq!(device.gpu.is_none(), !device.note.is_empty());
    }
}
