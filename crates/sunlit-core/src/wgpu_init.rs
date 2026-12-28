use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::{info, warn};

/// The process's one and only wgpu instance.
///
/// A `wgpu::Instance` is not a per-engine resource, it is a per-process one: it
/// owns the dynamically loaded driver libraries, and on Linux dropping the last
/// one `dlclose`s the Vulkan loader. Mesa registers pthread TLS destructors
/// that outlive that unload, so the next thread to exit calls a destructor
/// pointer into an unmapped page and the process dies with SIGSEGV inside
/// `__nptl_deallocate_tsd`.
///
/// Keeping the instance in a `static` fixes it by construction: the loader is
/// never unloaded, because the instance is never dropped. It also stops the
/// suite from opening one Vulkan instance per engine, which was wasteful
/// regardless of the crash. Windows never showed this because unloading the
/// D3D12 runtime is safe; the defect was always in the code, only the platform
/// was forgiving.
static INSTANCE: OnceLock<wgpu::Instance> = OnceLock::new();

static WITHOUT_VALIDATION: AtomicBool = AtomicBool::new(false);
static WITHOUT_LABELS: AtomicBool = AtomicBool::new(false);

/// Create the instance without the backend validation a debug build turns on.
///
/// For a process that shows a Slint window. On Windows validation loads the
/// D3D12 debug layer, and once a device exists beside it the OpenGL driver
/// (seen with AMD's) refuses to create a context, so Slint's renderer cannot
/// open the window. `WGPU_VALIDATION=1` turns it back on. Only a call before
/// the first `instance()` has any effect.
pub fn without_validation() {
    debug_assert!(
        INSTANCE.get().is_none(),
        "the wgpu instance already exists, so its flags are settled"
    );
    WITHOUT_VALIDATION.store(true, Ordering::Relaxed);
}

/// Create the instance without the debug labels a debug build passes on to the
/// driver.
///
/// For a process that opens and drops devices while others draw. Vulkan loaders
/// before 1.3.231 or so, Ubuntu 22.04's among them, look a label's device up in
/// a list they do not lock, and read a device that is gone. `WGPU_DEBUG=1`
/// turns the labels back on. Only a call before the first `instance()` has any
/// effect.
pub fn without_labels() {
    debug_assert!(
        INSTANCE.get().is_none(),
        "the wgpu instance already exists, so its flags are settled"
    );
    WITHOUT_LABELS.store(true, Ordering::Relaxed);
}

fn instance_flags(
    base: wgpu::InstanceFlags,
    without_validation: bool,
    without_labels: bool,
) -> wgpu::InstanceFlags {
    let mut flags = base;
    if without_validation {
        flags -= wgpu::InstanceFlags::VALIDATION | wgpu::InstanceFlags::GPU_BASED_VALIDATION;
    }
    if without_labels {
        flags -= wgpu::InstanceFlags::DEBUG;
    }
    flags
}

/// FXC on Direct3D 12 whatever the machine has. wgpu's default picks DXC
/// when a `dxcompiler.dll` is on the search path, so two users of one build
/// would get different shader translations, and the WARP goldens are FXC's.
fn backend_options() -> wgpu::BackendOptions {
    wgpu::BackendOptions {
        dx12: wgpu::Dx12BackendOptions {
            shader_compiler: wgpu::Dx12Compiler::Fxc,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The process's wgpu instance, created on first use.
///
/// Public so the integration-test harnesses go through the same one; every
/// place that would otherwise write `wgpu::Instance::new` should call this
/// instead, so the invariant in `INSTANCE` holds for the whole process rather
/// than only for the engine.
pub fn instance() -> &'static wgpu::Instance {
    INSTANCE.get_or_init(|| {
        // The one call site. `clippy.toml` disallows the method everywhere so
        // that a second one has to be written on purpose.
        #[expect(
            clippy::disallowed_methods,
            reason = "the one call site the rule exists to protect"
        )]
        wgpu::Instance::new(wgpu::InstanceDescriptor {
            flags: instance_flags(
                wgpu::InstanceFlags::default(),
                WITHOUT_VALIDATION.load(Ordering::Relaxed),
                WITHOUT_LABELS.load(Ordering::Relaxed),
            )
            .with_env(),
            backend_options: backend_options(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        })
    })
}

/// Result of initializing wgpu manually.
///
/// The adapter is not returned: the device keeps alive whatever it needs from
/// it, and the instance behind both is the process-wide `INSTANCE` above.
pub(crate) struct WgpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_info: String,
    /// Short slug identifying which implementation rendered a frame.
    ///
    /// Golden references are per adapter, so they need a stable directory name;
    /// see `adapter_key`.
    pub adapter_key: String,
    /// Supported MSAA sample counts for the color format (always includes 1).
    ///
    /// Every requested count is resolved against this list before it can reach
    /// a render target; see `sample_count::resolve_sample_count`.
    pub supported_sample_counts: Vec<u32>,
    /// What kind of adapter it is. A CPU adapter gets its surfaces decoded to
    /// plain texels and sampled without anisotropy; `docs/rendering.md` says
    /// why.
    pub device_type: wgpu::DeviceType,
}

/// Initialize wgpu manually: create instance, select adapter, request device.
/// This gives us full control over adapter selection and accurate adapter info.
///
/// Adapter selection priority (when `force_software` is false):
/// 1. `WGPU_ADAPTER_NAME` env var (substring match, case-insensitive)
/// 2. Best available GPU (`DiscreteGpu` > `IntegratedGpu` > others)
/// 3. CPU/software fallback as last resort
///
/// A machine with no adapter at all, or one whose driver refuses a device, is
/// an ordinary thing to run into rather than a bug in this program, so both
/// come back as an error for the caller to report.
pub(crate) fn init(force_software: bool) -> Result<WgpuContext, String> {
    let adapters = pollster::block_on(instance().enumerate_adapters(wgpu::Backends::all()));

    let adapter = select_adapter(&adapters, force_software)
        .ok_or("no graphics adapter is available on this system")?;
    let info = adapter.get_info();
    let adapter_info = format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type);
    let adapter_key = adapter_key(&info.name, info.backend);
    info!(adapter = %adapter_info, key = %adapter_key, "selected GPU adapter");

    // Adapter-specific format features for broader MSAA support, and block
    // compression for the surfaces, each where the adapter has it.
    let desired_features = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
        | wgpu::Features::TEXTURE_COMPRESSION_BC;
    let features = adapter.features() & desired_features;

    // The resolution limits, and as many layers as the adapter has for the
    // surface's tile array.
    let required_limits = wgpu::Limits {
        max_texture_array_layers: adapter.limits().max_texture_array_layers,
        ..wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("sunlit-earth"),
        required_features: features,
        required_limits,
        // Blocks of 8 to 64 MiB rather than the default's 128 to 256, on every
        // adapter: on a CPU adapter, and on a GPU whose driver commits device
        // memory to the process, a block is private bytes whether or not
        // anything lives in it (research sections 27 and 28).
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .map_err(|e| format!("the graphics adapter \"{adapter_info}\" refused a device: {e}"))?;

    let supported_sample_counts = adapter
        .get_texture_format_features(wgpu::TextureFormat::Rgba8Unorm)
        .flags
        .supported_sample_counts();

    Ok(WgpuContext {
        device,
        queue,
        adapter_info,
        adapter_key,
        supported_sample_counts,
        device_type: info.device_type,
    })
}

/// Short, filesystem-safe slug naming the implementation behind an adapter.
///
/// Golden references live one directory per adapter, and this names the
/// directory. The reason is margin, not raw incompatibility: one shared set
/// would pass on every adapter the project generates for, but a large part of
/// the mean budget would go on the difference between two correct
/// implementations, leaving a regression that size able to hide on one platform
/// while failing on another. Per-adapter references give each platform the whole
/// tolerance to spend on detecting real change. The measured per-adapter
/// differences are tabulated in `docs/testing.md`.
///
/// Software rasterizers are keyed by name rather than by backend, because the
/// backend is the wrong granularity for them: two CPU implementations can sit
/// behind the same backend (lavapipe and `SwiftShader` are both Vulkan) and there
/// is no reason to expect their pixels to match. Hardware adapters are keyed by
/// backend, which is the right granularity there: what moves the pixels is the
/// shader translation target and the driver, and one directory per vendor and
/// model would produce a reference set nobody could regenerate.
///
/// The Mesa match is deliberately backend-blind and that is a known coarseness:
/// "llvmpipe" is the name reported by both Mesa's Vulkan software driver
/// (lavapipe) and its GL one, so the two would share the `lavapipe` directory
/// despite translating shaders to different targets. Nothing generates
/// references through the GL path today, because the tests force the software
/// adapter and CI installs `mesa-vulkan-drivers`; if something ever does, the
/// GL case needs the backend appended to its key.
pub(crate) fn adapter_key(name: &str, backend: wgpu::Backend) -> String {
    let lower = name.to_lowercase();

    // Mesa's Vulkan software driver is called lavapipe; it reports itself with
    // the name of the LLVM rasterizer underneath it, "llvmpipe".
    if lower.contains("lavapipe") || lower.contains("llvmpipe") {
        return "lavapipe".to_owned();
    }
    // Direct3D's software rasterizer, which reports as "Microsoft Basic Render
    // Driver" rather than by its WARP codename.
    if lower.contains("warp") || lower.contains("basic render driver") {
        return "warp".to_owned();
    }
    if lower.contains("swiftshader") {
        return "swiftshader".to_owned();
    }

    // `to_str` rather than the `Debug` output: wgpu documents these strings
    // ("vulkan", "metal", "dx12", "gl"), while `Debug` carries no stability
    // guarantee at all, and a directory name is a thing this repository commits.
    backend.to_str().to_owned()
}

/// Rank a GPU device type for adapter selection priority.
/// Lower is better: discrete GPU is preferred, CPU is last resort.
fn adapter_type_rank(device_type: wgpu::DeviceType) -> u32 {
    match device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    }
}

/// The first adapter whose name contains what `WGPU_ADAPTER_NAME` asks for,
/// in any case. A blank request is none.
fn adapter_named(
    requested: Option<&str>,
    mut names: impl Iterator<Item = String>,
) -> Option<usize> {
    let requested = requested.filter(|name| !name.trim().is_empty())?;
    let lower = requested.to_lowercase();
    let index = names.position(|name| name.to_lowercase().contains(&lower));
    if index.is_none() {
        warn!(name = %requested, "WGPU_ADAPTER_NAME not found, using default selection");
    }
    index
}

fn select_adapter(adapters: &[wgpu::Adapter], force_software: bool) -> Option<&wgpu::Adapter> {
    if force_software {
        if let Some(adapter) = adapters
            .iter()
            .find(|a| a.get_info().device_type == wgpu::DeviceType::Cpu)
        {
            return Some(adapter);
        }
        warn!("no software adapter found, using default selection");
    }

    let requested = std::env::var("WGPU_ADAPTER_NAME").ok();
    let names = adapters.iter().map(|a| a.get_info().name);
    if let Some(index) = adapter_named(requested.as_deref(), names) {
        return adapters.get(index);
    }

    adapters
        .iter()
        .min_by_key(|a| adapter_type_rank(a.get_info().device_type))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_validation_drops_only_the_validation_flags() {
        let base = wgpu::InstanceFlags::debugging();
        let flags = instance_flags(base, true, false);

        assert!(!flags.intersects(
            wgpu::InstanceFlags::VALIDATION | wgpu::InstanceFlags::GPU_BASED_VALIDATION
        ));
        assert_eq!(
            flags | wgpu::InstanceFlags::VALIDATION | wgpu::InstanceFlags::GPU_BASED_VALIDATION,
            base | wgpu::InstanceFlags::VALIDATION | wgpu::InstanceFlags::GPU_BASED_VALIDATION
        );
        assert_eq!(instance_flags(base, false, false), base);
    }

    #[test]
    fn without_labels_drops_only_the_debug_flag() {
        let base = wgpu::InstanceFlags::debugging();
        let flags = instance_flags(base, false, true);

        assert!(!flags.contains(wgpu::InstanceFlags::DEBUG));
        assert_eq!(flags | wgpu::InstanceFlags::DEBUG, base);
    }

    #[test]
    fn direct3d_12_compiles_shaders_with_fxc() {
        assert!(matches!(
            backend_options().dx12.shader_compiler,
            wgpu::Dx12Compiler::Fxc
        ));
    }

    #[test]
    fn an_adapter_is_requested_by_part_of_its_name_and_never_by_a_blank_one() {
        let named = |requested| {
            let names = ["Intel(R) UHD Graphics", "NVIDIA GeForce RTX 4080"];
            adapter_named(requested, names.into_iter().map(str::to_owned))
        };
        assert_eq!(named(Some("geforce")), Some(1));
        assert_eq!(named(Some("Radeon")), None);
        for blank in [None, Some(""), Some("  ")] {
            assert_eq!(named(blank), None, "{blank:?}");
        }
    }

    #[test]
    fn no_adapter_is_an_answer_rather_than_a_panic() {
        assert!(select_adapter(&[], false).is_none());
        assert!(select_adapter(&[], true).is_none());
    }

    #[test]
    fn software_rasterizers_are_keyed_by_name() {
        // The names are the ones the drivers actually report.
        assert_eq!(
            adapter_key("llvmpipe (LLVM 15.0.7, 256 bits)", wgpu::Backend::Vulkan),
            "lavapipe"
        );
        assert_eq!(
            adapter_key("Microsoft Basic Render Driver", wgpu::Backend::Dx12),
            "warp"
        );
        assert_eq!(
            adapter_key("SwiftShader Device (LLVM 16.0.0)", wgpu::Backend::Vulkan),
            "swiftshader"
        );
    }

    #[test]
    fn two_software_rasterizers_on_one_backend_differ() {
        assert_ne!(
            adapter_key("llvmpipe (LLVM 15.0.7, 256 bits)", wgpu::Backend::Vulkan),
            adapter_key("SwiftShader Device", wgpu::Backend::Vulkan)
        );
    }

    #[test]
    fn hardware_adapters_are_keyed_by_backend() {
        assert_eq!(adapter_key("Apple M2 Pro", wgpu::Backend::Metal), "metal");
        assert_eq!(
            adapter_key("Apple Paravirtual device", wgpu::Backend::Metal),
            "metal"
        );
        assert_eq!(
            adapter_key("NVIDIA GeForce RTX 4080", wgpu::Backend::Vulkan),
            "vulkan"
        );
        // The ordinary Windows case, and the one with a digit in its key.
        assert_eq!(
            adapter_key("NVIDIA GeForce RTX 4080", wgpu::Backend::Dx12),
            "dx12"
        );
    }

    #[test]
    fn keys_are_filesystem_safe() {
        for (name, backend) in [
            ("llvmpipe (LLVM 15.0.7, 256 bits)", wgpu::Backend::Vulkan),
            ("Microsoft Basic Render Driver", wgpu::Backend::Dx12),
            ("Apple Paravirtual device", wgpu::Backend::Metal),
            ("Intel(R) Arc(tm) A770", wgpu::Backend::Vulkan),
            // Hardware on D3D12, which is what most Windows machines report and
            // the reason digits are allowed below: its key is "dx12".
            ("AMD Radeon RX 7900 XTX", wgpu::Backend::Dx12),
            ("Mesa Intel(R) UHD Graphics", wgpu::Backend::Gl),
        ] {
            let key = adapter_key(name, backend);
            assert!(!key.is_empty(), "{name} produced an empty key");
            assert!(
                key.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{name} produced {key}, which is not a plain directory name"
            );
        }
    }

    #[test]
    fn discrete_gpu_ranks_best() {
        assert!(
            adapter_type_rank(wgpu::DeviceType::DiscreteGpu)
                < adapter_type_rank(wgpu::DeviceType::IntegratedGpu)
        );
        assert!(
            adapter_type_rank(wgpu::DeviceType::DiscreteGpu)
                < adapter_type_rank(wgpu::DeviceType::VirtualGpu)
        );
        assert!(
            adapter_type_rank(wgpu::DeviceType::DiscreteGpu)
                < adapter_type_rank(wgpu::DeviceType::Other)
        );
        assert!(
            adapter_type_rank(wgpu::DeviceType::DiscreteGpu)
                < adapter_type_rank(wgpu::DeviceType::Cpu)
        );
    }

    #[test]
    fn cpu_ranks_worst() {
        assert!(
            adapter_type_rank(wgpu::DeviceType::Cpu)
                > adapter_type_rank(wgpu::DeviceType::DiscreteGpu)
        );
        assert!(
            adapter_type_rank(wgpu::DeviceType::Cpu)
                > adapter_type_rank(wgpu::DeviceType::IntegratedGpu)
        );
        assert!(
            adapter_type_rank(wgpu::DeviceType::Cpu)
                > adapter_type_rank(wgpu::DeviceType::VirtualGpu)
        );
        assert!(
            adapter_type_rank(wgpu::DeviceType::Cpu) > adapter_type_rank(wgpu::DeviceType::Other)
        );
    }

    #[test]
    fn full_ordering() {
        let ranks: Vec<u32> = [
            wgpu::DeviceType::DiscreteGpu,
            wgpu::DeviceType::IntegratedGpu,
            wgpu::DeviceType::VirtualGpu,
            wgpu::DeviceType::Other,
            wgpu::DeviceType::Cpu,
        ]
        .iter()
        .map(|&dt| adapter_type_rank(dt))
        .collect();
        for w in ranks.windows(2) {
            assert!(w[0] < w[1], "Expected {}<{}", w[0], w[1]);
        }
    }
}
