//! Where Studio draws: the person's "Render on" choice in Settings > Studio. Pictures, titles, transitions and
//! colour are drawn on the CPU either way; effect clips are drawn with GPU shaders. On a computer with no GPU, the
//! same shaders run on a software GPU (Mesa's llvmpipe or lavapipe on Linux, WARP on Windows) when one is
//! installed, so nothing is left out of a frame; only when there is none are effect clips left out, and the
//! answer says so.

use std::sync::Arc;

use cutlass_render::Renderer;

/// The person's choice of where to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RenderOn {
    /// The GPU when there is one, else the CPU.
    #[default]
    Automatic,
    /// Only a GPU: a frame with effects fails when there is none.
    Gpu,
    /// Only the CPU, with a software GPU for effect clips.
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

/// The device effect clips are drawn on, or why there is none.
pub struct Device {
    pub renderer: Option<Arc<Renderer>>,
    /// What it is ("the GPU", "a software GPU"), or why there is none.
    pub about: String,
}

/// Open the device `on` asks for. Never fails: with no device, `renderer` is None and `about` says why.
pub fn open(on: RenderOn) -> Device {
    let hardware = || adapter(false).map(|r| Device { renderer: Some(Arc::new(r)), about: "the GPU".into() });
    let software = || adapter(true).map(|r| Device { renderer: Some(Arc::new(r)), about: "a software GPU on the CPU".into() });
    let none = |why: String| Device { renderer: None, about: why };
    match on {
        RenderOn::Automatic => hardware().or_else(|gpu| software().map_err(|cpu| format!("{gpu}; {cpu}"))).unwrap_or_else(none),
        RenderOn::Gpu => hardware().unwrap_or_else(none),
        RenderOn::Cpu => software().unwrap_or_else(none),
    }
}

/// A renderer on a device of its own: a real GPU, or with `software`, a software one.
fn adapter(software: bool) -> Result<Renderer, String> {
    if !software {
        return Renderer::headless().map_err(|e| format!("no GPU could be opened ({e})"));
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: true,
        ..wgpu::RequestAdapterOptions::default()
    }))
    .map_err(|e| format!("no software GPU is installed ({e})"))?;
    let limits = adapter.limits();
    if !adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS) || limits.max_storage_textures_per_shader_stage == 0 {
        return Err("the software GPU runs no compute shaders".into());
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("leeway-studio"),
        required_limits: limits,
        ..wgpu::DeviceDescriptor::default()
    }))
    .map_err(|e| format!("the software GPU did not open ({e})"))?;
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
}
