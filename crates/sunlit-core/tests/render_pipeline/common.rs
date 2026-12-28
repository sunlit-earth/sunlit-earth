//! Shared GPU test infrastructure for integration tests.
//!
//! Provides `GpuContext` with device/queue creation (with software fallback),
//! the turn a case takes to use one, and buffer readback helpers.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError, mpsc};

/// Shared GPU device and queue for integration tests.
pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// Whether the adapter is a CPU, which the renderer samples the surface
    /// on without anisotropy.
    pub cpu_adapter: bool,
}

/// Whether this platform exposes a software adapter at all.
///
/// Windows has WARP and Linux has lavapipe. Metal has neither: wgpu reports it
/// as `no_fallback_backends: METAL`, so on macOS the honest answer is that
/// there is nothing to ask for, and a test that needs one has to say so rather
/// than fail.
pub fn software_adapter_available() -> bool {
    pollster::block_on(sunlit_core::wgpu_init::instance().request_adapter(
        &wgpu::RequestAdapterOptions {
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        },
    ))
    .is_ok()
}

/// Create a GPU context, optionally forcing the software adapter.
///
/// Panics when `force_software` is set on a platform that has none; call
/// `software_adapter_available` first if that is a possibility.
///
/// The instance comes from `sunlit_core::wgpu_init::instance` rather than from
/// a fresh `wgpu::Instance`: there is one per process, and dropping the last
/// one unloads the Vulkan loader out from under Mesa's TLS destructors. See the
/// comment on `INSTANCE` there.
pub fn create_gpu_context(force_software: bool) -> GpuContext {
    pollster::block_on(async {
        let instance = sunlit_core::wgpu_init::instance();

        let adapter: wgpu::Adapter = if force_software {
            instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    compatible_surface: None,
                    force_fallback_adapter: true,
                    ..Default::default()
                })
                .await
                .expect("no software adapter available")
        } else {
            instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    compatible_surface: None,
                    force_fallback_adapter: false,
                    ..Default::default()
                })
                .await
                .or_else(|_| {
                    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                        compatible_surface: None,
                        force_fallback_adapter: true,
                        ..Default::default()
                    }))
                })
                .expect("no wgpu adapter available (tried hardware and software)")
        };

        let (device, queue): (wgpu::Device, wgpu::Queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .expect("failed to create wgpu device");
        let cpu_adapter = adapter.get_info().device_type == wgpu::DeviceType::Cpu;

        GpuContext {
            device,
            queue,
            cpu_adapter,
        }
    })
}

static TURN: Mutex<()> = Mutex::new(());

/// A shared context, and the turn to use it.
///
/// This target opens four devices, one for each of the renderer's cases and
/// the BC7 ones and two for the shading ones, and one turn covers them all: no
/// device is opened while another case draws, and no two are opened at once,
/// both of which have crashed or failed in drivers this suite runs on. So a
/// case takes its turn once and holds it to its end.
pub(crate) struct Turn<T: 'static> {
    context: &'static T,
    _turn: MutexGuard<'static, ()>,
}

impl<T> std::ops::Deref for Turn<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.context
    }
}

/// Wait for this case's turn, then open `context` if no case has yet.
pub(crate) fn take_turn<T>(context: &'static LazyLock<T>) -> Turn<T> {
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    Turn {
        context: LazyLock::force(context),
        _turn: turn,
    }
}

/// Read back a GPU buffer's contents as a `Vec<u8>`.
pub fn read_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    size: u64,
) -> Vec<u8> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("staging"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, size);
    queue.submit(std::iter::once(encoder.finish()));

    let slice = staging.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        tx.send(result).unwrap();
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().expect("buffer mapping failed");

    let mapped = slice
        .get_mapped_range()
        .expect("the mapped buffer is readable");
    let data = mapped.to_vec();
    drop(mapped);
    staging.unmap();

    data
}

pub use sunlit_core::renderer::read_texture_rgba8;

/// The scratch-directory helper, shared with the library's own unit tests.
#[path = "../../src/test_support.rs"]
pub mod test_support;
