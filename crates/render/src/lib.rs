//! The compositor: draws one output frame of a project on the GPU (wgpu: Metal, Direct3D 12 or
//! Vulkan, with a software adapter as a last resort) and reads it back as RGBA (preview) or NV12
//! (export). The editor preview and the exporter share this code, so the preview is the export.

pub mod atlas;
pub mod backgrounds;
pub mod cursors;
pub mod gpu;
pub mod text;

use std::path::{Path, PathBuf};

use effects::{Composition, FrameState};
use model::{Background, CameraShape, OverlayPosition};

use atlas::{ATLAS_SIZE, Atlas};
use cursors::CursorArt;
pub use gpu::{Gpu, GpuError};
use text::Text;

/// A borrowed NV12 picture (tightly packed planes).
#[derive(Debug, Clone, Copy)]
pub struct Nv12<'a> {
    pub width: u32,
    pub height: u32,
    pub y: &'a [u8],
    pub uv: &'a [u8],
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Sources<'a> {
    pub screen: Option<Nv12<'a>>,
    pub webcam: Option<Nv12<'a>>,
}

/// Optional monotonic frame IDs corresponding to [`Sources`] so [`Renderer::render_with_ids`]
/// can skip re-uploading unchanged NV12 frames and skip recomputing the blurred backdrop.
/// `None` forces an upload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameIds {
    pub screen: Option<u64>,
    pub webcam: Option<u64>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Inst {
    rect: [f32; 4],
    uv: [f32; 4],
    color: [f32; 4],
    p: [f32; 4],
    q: [f32; 4],
    kind: u32,
    _pad: [u32; 3],
}

const KIND_BG: u32 = 0;
const KIND_CARD: u32 = 1;
const KIND_SHADOW: u32 = 2;
const KIND_SPRITE: u32 = 3;
const KIND_RING: u32 = 4;
const KIND_CAM: u32 = 5;
const KIND_RECT: u32 = 6;

impl Inst {
    fn new(kind: u32, rect: [f32; 4]) -> Self {
        Self { rect, uv: [0.0, 0.0, 1.0, 1.0], color: [1.0; 4], p: [0.0; 4], q: [0.0; 4], kind, _pad: [0; 3] }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    d: [u32; 4],
    base: [f32; 4],
    img: [f32; 4],
    stops: [[f32; 4]; 8],
    blobs: [[f32; 4]; 8],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PassParams {
    a: [f32; 4],
    b: [f32; 4],
}

fn premul(c: [f32; 4]) -> [f32; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

/// An NV12 texture pair plus its cached views and bind group.
struct Nv12Tex {
    tex_id: u64,
    w: u32,
    h: u32,
    y: wgpu::Texture,
    uv: wgpu::Texture,
    y_view: wgpu::TextureView,
    uv_view: wgpu::TextureView,
    group: wgpu::BindGroup,
}

/// Persistent GPU→CPU staging buffer reused across frames of the same output size.
struct ReadbackBuf {
    buf: wgpu::Buffer,
    row: u32,
    padded: u32,
    h: u32,
}

impl ReadbackBuf {
    fn new(device: &wgpu::Device, label: &str, w: u32, h: u32, bpp: u32) -> Self {
        let row = w * bpp;
        let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self { buf, row, padded, h }
    }

    fn encode_copy(&self, enc: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, w: u32) {
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(self.padded), rows_per_image: Some(self.h) },
            },
            wgpu::Extent3d { width: w, height: self.h, depth_or_array_layers: 1 },
        );
    }

    fn copy_mapped_into(&self, out: &mut Vec<u8>) {
        let slice = self.buf.slice(..);
        let data = slice.get_mapped_range().expect("mapped readback");
        let total = (self.row * self.h) as usize;
        out.clear();
        out.reserve(total);
        if self.row == self.padded {
            out.extend_from_slice(&data[..total]);
        } else {
            let row = self.row as usize;
            let padded = self.padded as usize;
            for src_row in data.chunks_exact(padded).take(self.h as usize) {
                out.extend_from_slice(&src_row[..row]);
            }
        }
        drop(data);
        self.buf.unmap();
    }
}

struct Target {
    w: u32,
    h: u32,
    rgba: wgpu::Texture,
    rgba_view: wgpu::TextureView,
    y: wgpu::Texture,
    y_view: wgpu::TextureView,
    uv: wgpu::Texture,
    uv_view: wgpu::TextureView,
    nv12_groups: wgpu::BindGroup,
    rgba_readback: Option<ReadbackBuf>,
    nv12_readback: Option<(ReadbackBuf, ReadbackBuf)>,
}

struct BlurState {
    _a: wgpu::Texture,
    _b: wgpu::Texture,
    a_view: wgpu::TextureView,
    b_view: wgpu::TextureView,
    g_h: wgpu::BindGroup,
    g_v: wgpu::BindGroup,
    g_cover: Option<(u64, wgpu::BindGroup)>,
    w: u32,
    h: u32,
    last_key: Option<(u64, u64, u32)>,
}

pub struct Renderer {
    gpu: Gpu,
    pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    sampler: wgpu::Sampler,
    layout0: wgpu::BindGroupLayout,
    layout_nv12: wgpu::BindGroupLayout,
    group0: Option<(u64, wgpu::BindGroup)>,
    next_tex_id: u64,
    screen: Option<Nv12Tex>,
    screen_gen: Option<u64>,
    screen_upload_serial: u64,
    cam: Option<Nv12Tex>,
    cam_gen: Option<u64>,
    blank_nv12: Nv12Tex,
    atlas_tex: wgpu::Texture,
    atlas_group: wgpu::BindGroup,
    atlas: Atlas,
    text: Text,
    cursors: Vec<Option<CursorArt>>,
    cursors_key: Option<(PathBuf, usize, bool)>,
    bg_image: Option<(String, wgpu::Texture, wgpu::TextureView, u32, u32)>,
    blur: Option<BlurState>,
    _blank_rgba: wgpu::Texture,
    blank_rgba_view: wgpu::TextureView,
    pass_layout: wgpu::BindGroupLayout,
    pass_cover: wgpu::RenderPipeline,
    pass_blur: wgpu::RenderPipeline,
    pass_y: wgpu::RenderPipeline,
    pass_uv: wgpu::RenderPipeline,
    pass_params: Vec<wgpu::Buffer>,
    target: Option<Target>,
    instances: Vec<Inst>,
    inst_buf: wgpu::Buffer,
    inst_cap: usize,
    frame_seed: u32,
}

fn tex(device: &wgpu::Device, label: &str, w: u32, h: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn write_tex(queue: &wgpu::Queue, t: &wgpu::Texture, data: &[u8], bytes_per_row: u32, w: u32, h: u32, origin: (u32, u32)) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: t, mip_level: 0, origin: wgpu::Origin3d { x: origin.0, y: origin.1, z: 0 }, aspect: wgpu::TextureAspect::All },
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

fn tex_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

const TEX_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING.union(wgpu::TextureUsages::COPY_DST);

impl Renderer {
    pub fn new() -> Result<Self, GpuError> {
        Ok(Self::with_gpu(Gpu::new()?))
    }

    pub fn with_gpu(gpu: Gpu) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("compositor"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let passes = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("passes"), source: wgpu::ShaderSource::Wgsl(include_str!("passes.wgsl").into()) });

        let layout0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(2),
            ],
        });
        let layout_nv12 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("nv12"), entries: &[tex_entry(0), tex_entry(1)] });
        let layout_atlas = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("atlas"), entries: &[tex_entry(0)] });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("compositor"),
            bind_group_layouts: &[Some(&layout0), Some(&layout_nv12), Some(&layout_nv12), Some(&layout_atlas)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Uint32];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("compositor"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Inst>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attrs,
                })],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let pass_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pass"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(2),
                tex_entry(3),
            ],
        });
        let pass_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pass"),
            bind_group_layouts: &[Some(&pass_layout)],
            immediate_size: 0,
        });
        let make_pass = |entry: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pass_pl),
                vertex: wgpu::VertexState { module: &passes, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &passes,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pass_cover = make_pass("fs_cover", wgpu::TextureFormat::Rgba8Unorm);
        let pass_blur = make_pass("fs_blur", wgpu::TextureFormat::Rgba8Unorm);
        let pass_y = make_pass("fs_y", wgpu::TextureFormat::R8Unorm);
        let pass_uv = make_pass("fs_uv", wgpu::TextureFormat::Rg8Unorm);
        let pass_params = (0..6)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("pass params"),
                    size: 32,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let atlas_tex = tex(device, "atlas", ATLAS_SIZE, ATLAS_SIZE, wgpu::TextureFormat::Rgba8Unorm, TEX_USAGE);
        let atlas_view = atlas_tex.create_view(&Default::default());
        let atlas_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atlas"),
            layout: &layout_atlas,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&atlas_view) }],
        });
        let blank_rgba = tex(device, "blank", 1, 1, wgpu::TextureFormat::Rgba8Unorm, TEX_USAGE);
        write_tex(&gpu.queue, &blank_rgba, &[0, 0, 0, 255], 4, 1, 1, (0, 0));
        let blank_rgba_view = blank_rgba.create_view(&Default::default());
        let inst_cap = 256;
        let inst_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: (inst_cap * std::mem::size_of::<Inst>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let blank_nv12 = Self::make_nv12(device, &layout_nv12, 0, 2, 2);
        write_tex(&gpu.queue, &blank_nv12.y, &[16; 4], 2, 2, 2, (0, 0));
        write_tex(&gpu.queue, &blank_nv12.uv, &[128; 2], 2, 1, 1, (0, 0));
        Self {
            gpu,
            pipeline,
            globals,
            sampler,
            layout0,
            layout_nv12,
            group0: None,
            next_tex_id: 1,
            screen: None,
            screen_gen: None,
            screen_upload_serial: 0,
            cam: None,
            cam_gen: None,
            blank_nv12,
            atlas_tex,
            atlas_group,
            atlas: Atlas::new(),
            text: Text::new(),
            cursors: Vec::new(),
            cursors_key: None,
            bg_image: None,
            blur: None,
            _blank_rgba: blank_rgba,
            blank_rgba_view,
            pass_layout,
            pass_cover,
            pass_blur,
            pass_y,
            pass_uv,
            pass_params,
            target: None,
            instances: Vec::new(),
            inst_buf,
            inst_cap,
            frame_seed: 0,
        }
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    fn make_nv12(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, tex_id: u64, w: u32, h: u32) -> Nv12Tex {
        let y = tex(device, "y", w, h, wgpu::TextureFormat::R8Unorm, TEX_USAGE);
        let uv = tex(device, "uv", w.div_ceil(2), h.div_ceil(2), wgpu::TextureFormat::Rg8Unorm, TEX_USAGE);
        let (y_view, uv_view) = (y.create_view(&Default::default()), uv.create_view(&Default::default()));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nv12"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&y_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&uv_view) },
            ],
        });
        Nv12Tex { tex_id, w, h, y, uv, y_view, uv_view, group }
    }

    fn upload_nv12(&mut self, which: u8, f: Nv12<'_>, frame_gen: Option<u64>) {
        let (slot, last_gen) = if which == 0 { (&mut self.screen, &mut self.screen_gen) } else { (&mut self.cam, &mut self.cam_gen) };
        if let Some(id) = frame_gen
            && *last_gen == Some(id)
            && slot.as_ref().is_some_and(|t| t.w == f.width && t.h == f.height)
        {
            return;
        }
        if slot.as_ref().is_none_or(|t| t.w != f.width || t.h != f.height) {
            let tex_id = self.next_tex_id;
            self.next_tex_id = self.next_tex_id.wrapping_add(1);
            *slot = Some(Self::make_nv12(&self.gpu.device, &self.layout_nv12, tex_id, f.width, f.height));
        }
        let t = slot.as_ref().unwrap();
        let (cw, ch) = (f.width.div_ceil(2), f.height.div_ceil(2));
        if f.y.len() >= (f.width * f.height) as usize && f.uv.len() >= (cw * ch * 2) as usize {
            write_tex(&self.gpu.queue, &t.y, f.y, f.width, f.width, f.height, (0, 0));
            write_tex(&self.gpu.queue, &t.uv, f.uv, cw * 2, cw, ch, (0, 0));
            *last_gen = frame_gen;
            if which == 0 {
                self.screen_upload_serial = self.screen_upload_serial.wrapping_add(1);
            }
        }
    }

    fn ensure_target(&mut self, w: u32, h: u32) {
        if self.target.as_ref().is_some_and(|t| t.w == w && t.h == h) {
            return;
        }
        let device = &self.gpu.device;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        let rgba = tex(device, "output", w, h, wgpu::TextureFormat::Rgba8Unorm, usage);
        let rgba_view = rgba.create_view(&Default::default());
        let y = tex(device, "output y", w, h, wgpu::TextureFormat::R8Unorm, usage);
        let y_view = y.create_view(&Default::default());
        let uv = tex(device, "output uv", w / 2, h / 2, wgpu::TextureFormat::Rg8Unorm, usage);
        let uv_view = uv.create_view(&Default::default());
        let nv12_groups = self.pass_group(0, &rgba_view, &rgba_view);
        self.gpu.queue.write_buffer(&self.pass_params[0], 0, bytemuck::bytes_of(&PassParams { a: [0.0; 4], b: [w as f32, h as f32, 0.0, 0.0] }));
        self.target = Some(Target { w, h, rgba, rgba_view, y, y_view, uv, uv_view, nv12_groups, rgba_readback: None, nv12_readback: None });
    }

    fn pass_group(&self, params: usize, a: &wgpu::TextureView, b: &wgpu::TextureView) -> wgpu::BindGroup {
        self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pass"),
            layout: &self.pass_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.pass_params[params].as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(a) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(b) },
            ],
        })
    }

    /// Loads (or reuses) cursor images for a project.
    pub fn prepare_cursors(&mut self, comp: &Composition, project_dir: Option<&Path>) {
        let dir = project_dir.unwrap_or(Path::new(""));
        let shapes_len = comp.input.shapes.len();
        let crisp = comp.project.cursor.crisp;
        if self.cursors_key.as_ref().is_some_and(|(p, len, c)| p.as_path() == dir && *len == shapes_len && *c == crisp) {
            return;
        }
        if self.atlas.is_full_enough_to_reset() {
            self.atlas.clear();
        }
        self.cursors = cursors::load(&mut self.atlas, &comp.input.shapes, project_dir, crisp);
        self.cursors_key = Some((dir.to_path_buf(), shapes_len, crisp));
    }

    fn flush_atlas(&mut self) {
        for (slot, rgba) in std::mem::take(&mut self.atlas.pending) {
            if rgba.len() as u32 >= slot.w * slot.h * 4 {
                write_tex(&self.gpu.queue, &self.atlas_tex, &rgba, slot.w * 4, slot.w, slot.h, (slot.x, slot.y));
            }
        }
    }

    fn ensure_bg_image(&mut self, path: &str) -> Option<(u32, u32)> {
        if let Some((p, _, _, w, h)) = &self.bg_image
            && p == path
        {
            return Some((*w, *h));
        }
        let img = image::open(path).ok()?.to_rgba8();
        let max = self.gpu.max_texture_size().min(4096);
        let (tw, th) = fit_within(img.width(), img.height(), max);
        let img = if tw != img.width() || th != img.height() { image::imageops::resize(&img, tw, th, image::imageops::FilterType::Triangle) } else { img };
        let (w, h) = img.dimensions();
        let t = tex(&self.gpu.device, "background image", w, h, wgpu::TextureFormat::Rgba8Unorm, TEX_USAGE);
        write_tex(&self.gpu.queue, &t, img.as_raw(), w * 4, w, h, (0, 0));
        let view = t.create_view(&Default::default());
        self.bg_image = Some((path.to_string(), t, view, w, h));
        self.group0 = None;
        Some((w, h))
    }

    /// Group 0 with the right background texture bound (image, blur result or a blank).
    fn group0(&mut self, which: u64) -> &wgpu::BindGroup {
        if self.group0.as_ref().is_none_or(|(k, _)| *k != which) {
            let view = match which {
                1 => self.bg_image.as_ref().map(|b| &b.2),
                2 => self.blur.as_ref().map(|b| &b.a_view),
                _ => None,
            }
            .unwrap_or(&self.blank_rgba_view);
            let g = self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("globals"),
                layout: &self.layout0,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.globals.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(view) },
                ],
            });
            self.group0 = Some((which, g));
        }
        &self.group0.as_ref().unwrap().1
    }

    /// Renders one frame at `size` (pixels). Read it back with [`Renderer::read_rgba`] or
    /// [`Renderer::read_nv12`].
    pub fn render(&mut self, comp: &Composition, frame: &FrameState, src: Sources<'_>, size: (u32, u32)) {
        self.render_with_ids(comp, frame, src, FrameIds::default(), size);
    }

    /// Renders one frame at `size`, using optional monotonic frame IDs in `ids` to avoid
    /// re-uploading unchanged NV12 frames or re-running the blurred-backdrop passes.
    pub fn render_with_ids(&mut self, comp: &Composition, frame: &FrameState, src: Sources<'_>, ids: FrameIds, size: (u32, u32)) {
        let (w, h) = (size.0.max(2), size.1.max(2));
        self.ensure_target(w, h);
        if let Some(s) = src.screen {
            self.upload_nv12(0, s, ids.screen);
        }
        if let Some(c) = src.webcam {
            self.upload_nv12(1, c, ids.webcam);
        }
        self.frame_seed = self.frame_seed.wrapping_add(1);

        let canvas = &comp.canvas;
        let view = frame.view;
        let (vw, vh) = (canvas.width / view.zoom, 1.0 / view.zoom);
        let origin = (view.cx - vw * 0.5, view.cy - vh * 0.5);
        let s = h as f64 / vh; // output px per canvas unit
        let to_px = |x: f64, y: f64| (((x - origin.0) * s) as f32, ((y - origin.1) * s) as f32);
        let ref_scale = h as f32 / 1080.0;

        let card = canvas.card;
        let (cx0, cy0) = to_px(card.x, card.y);
        let (cx1, cy1) = to_px(card.right(), card.bottom());
        let card_px = [cx0, cy0, cx1 - cx0, cy1 - cy0];
        let radius = (canvas.radius * s) as f32;
        // When the opaque screen card covers every pixel center of the output without visible
        // rounded corners, the background and drop shadows behind it are completely occluded.
        let card_covers_viewport = self.screen.is_some() && cx0 + radius <= 0.0 && cy0 + radius <= 0.0 && cx1 - radius >= w as f32 && cy1 - radius >= h as f32;

        // ---- background ----
        let mut g = Globals {
            a: [w as f32, h as f32, (1.0 / s) as f32, canvas.width as f32],
            b: [origin.0 as f32, origin.1 as f32, self.screen.as_ref().map_or(2.0, |t| t.w as f32), self.screen.as_ref().map_or(2.0, |t| t.h as f32)],
            c: [self.cam.as_ref().map_or(2.0, |t| t.w as f32), self.cam.as_ref().map_or(2.0, |t| t.h as f32), 0.0, 1.4 / 255.0],
            d: [0, 0, self.frame_seed % 997, 0],
            base: [0.0; 4],
            img: [0.0; 4],
            stops: [[0.0; 4]; 8],
            blobs: [[0.0; 4]; 8],
        };
        let mut bg_group = 0u64;
        let mut run_blur = false;
        if !card_covers_viewport {
            match &comp.project.background {
                Background::Solid { color } => {
                    g.d[0] = 0;
                    g.base = color.0;
                }
                Background::Gradient { angle, stops } => {
                    g.d[0] = 1;
                    g.c[2] = angle.to_radians();
                    let n = stops.len().clamp(1, 8);
                    g.d[1] = n as u32;
                    for (i, (t, c)) in stops.iter().take(8).enumerate() {
                        let lab = backgrounds::to_oklab([c.0[0], c.0[1], c.0[2]]);
                        g.stops[i] = [lab[0], lab[1], lab[2], t.clamp(0.0, 1.0)];
                    }
                }
                Background::Preset { id } => {
                    let p = backgrounds::preset_oklab(id);
                    g.d[0] = 2;
                    g.base = p.base;
                    g.d[1] = p.count;
                    g.stops = p.stops;
                    g.blobs = p.blobs;
                }
                Background::Image { path } => {
                    if let Some((iw, ih)) = self.ensure_bg_image(path) {
                        g.d[0] = 3;
                        g.img = cover_mapping(canvas.width, iw as f64 / ih as f64);
                        bg_group = 1;
                    } else {
                        g.d[0] = 0;
                        g.base = [0.08, 0.08, 0.1, 1.0];
                    }
                }
                Background::Blur { amount } => {
                    if self.screen.is_some() {
                        run_blur = self.prepare_blur(canvas.width, *amount);
                        g.d[0] = 4;
                        g.img = [0.0, 0.0, (1.0 / canvas.width) as f32, 1.0];
                        bg_group = 2;
                        // A dim veil keeps the blurred screen from competing with the recording.
                        g.c[3] = 1.0 / 255.0;
                    } else {
                        g.d[0] = 0;
                        g.base = [0.1, 0.1, 0.12, 1.0];
                    }
                }
            }
        }
        self.gpu.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));

        // ---- instances ----
        let mut inst = std::mem::take(&mut self.instances);
        inst.clear();
        if !card_covers_viewport {
            inst.push(Inst::new(KIND_BG, [0.0, 0.0, w as f32, h as f32]));

            let shadow = comp.project.layout.shadow;
            if shadow > 0.0 {
                // An ambient shadow and a tighter contact shadow, both scaled with the canvas.
                for (sigma_c, dy_c, alpha) in [(0.028 * shadow as f64, 0.016 * shadow as f64, 0.42 * shadow), (0.006, 0.003, 0.22 * shadow)] {
                    let sigma = (sigma_c * s) as f32;
                    let dy = (dy_c * s) as f32;
                    let pad = sigma * 3.0 + dy.abs();
                    let mut i = Inst::new(KIND_SHADOW, [card_px[0] - pad, card_px[1] - pad, card_px[2] + 2.0 * pad, card_px[3] + 2.0 * pad]);
                    i.q = [card_px[0], card_px[1] + dy, card_px[2], card_px[3]];
                    i.p = [radius, sigma, 0.0, 0.0];
                    i.color = [0.0, 0.0, 0.0, alpha];
                    inst.push(i);
                }
            }
        }
        let crop = canvas.source_crop;
        let mut c = Inst::new(KIND_CARD, card_px);
        c.uv = [
            (crop.x / canvas.source_w) as f32,
            (crop.y / canvas.source_h) as f32,
            ((crop.x + crop.w) / canvas.source_w) as f32,
            ((crop.y + crop.h) / canvas.source_h) as f32,
        ];
        c.p = [radius, 0.0, 0.0, 0.0];
        c.color = [1.0, 1.0, 1.0, if self.screen.is_some() { 1.0 } else { 0.0 }];
        if self.screen.is_some() {
            inst.push(c);
        } else {
            let mut placeholder = Inst::new(KIND_RECT, card_px);
            placeholder.color = [0.06, 0.06, 0.07, 1.0];
            placeholder.p = [radius, 0.0, 0.0, 0.0];
            inst.push(placeholder);
        }

        // Ripples under the cursor.
        let ripple = comp.project.cursor.ripple_color.0;
        for r in &frame.ripples {
            let (x, y) = to_px(r.x, r.y);
            let rad = (r.radius * s) as f32;
            let mut i = Inst::new(KIND_RING, [x - rad - 4.0, y - rad - 4.0, 2.0 * rad + 8.0, 2.0 * rad + 8.0]);
            i.p = [rad, 2.5 * ref_scale * (view.zoom as f32).sqrt(), 0.22, 0.35];
            i.color = premul([ripple[0], ripple[1], ripple[2], ripple[3] * r.alpha]);
            inst.push(i);
        }

        // Cursor.
        if let Some(cur) = &frame.cursor
            && let Some(Some(art)) = self.cursors.get(cur.shape as usize).or_else(|| self.cursors.first())
        {
            let k = (cur.scale * comp.source_scale * s / art.px_per_point as f64) as f32;
            let (hx, hy) = to_px(cur.x, cur.y);
            let (iw, ih) = (art.slot.w as f32 * k, art.slot.h as f32 * k);
            let x = hx - art.hotspot[0] * k;
            let y = hy - art.hotspot[1] * k;
            if let Some(sh) = art.shadow {
                let pad = (sh.w - art.slot.w) as f32 * 0.5 * k;
                let mut i = Inst::new(KIND_SPRITE, [x - pad, y - pad + ih * 0.05, sh.w as f32 * k, sh.h as f32 * k]);
                i.uv = sh.uv();
                i.color = [0.0, 0.0, 0.0, 0.45 * cur.opacity];
                inst.push(i);
            }
            let mut i = Inst::new(KIND_SPRITE, [x, y, iw, ih]);
            i.uv = art.slot.uv();
            i.color = [cur.opacity, cur.opacity, cur.opacity, cur.opacity];
            inst.push(i);
        }

        // Webcam bubble (in output space: not affected by the camera).
        if let (Some(cam), Some(tex)) = (&frame.webcam, &self.cam) {
            let size = (cam.size * h as f32).round();
            let margin = 0.025 * h as f32;
            let cx = (cam.cx * w as f32).clamp(size * 0.5 + margin, w as f32 - size * 0.5 - margin);
            let cy = (cam.cy * h as f32).clamp(size * 0.5 + margin, h as f32 - size * 0.5 - margin);
            let rect = [cx - size * 0.5, cy - size * 0.5, size, size];
            let r = if cam.shape == CameraShape::Circle { size * 0.5 } else { size * 0.18 };
            let pad = size * 0.12;
            let mut sh = Inst::new(KIND_SHADOW, [rect[0] - pad, rect[1] - pad, rect[2] + 2.0 * pad, rect[3] + 2.0 * pad]);
            sh.q = [rect[0], rect[1] + size * 0.02, rect[2], rect[3]];
            sh.p = [r, size * 0.04, 0.0, 0.0];
            sh.color = [0.0, 0.0, 0.0, 0.5];
            inst.push(sh);
            let (tw, th) = (tex.w as f32, tex.h as f32);
            let side = tw.min(th);
            let (u0, v0) = ((tw - side) * 0.5 / tw, (th - side) * 0.5 / th);
            let mut i = Inst::new(KIND_CAM, rect);
            i.uv = [u0, v0, 1.0 - u0, 1.0 - v0];
            i.p = [r, if cam.mirror { 1.0 } else { 0.0 }, 0.0, 0.0];
            inst.push(i);
            let mut border = Inst::new(KIND_RECT, rect);
            border.color = [0.0; 4];
            border.q = premul([1.0, 1.0, 1.0, 0.85]);
            border.p = [r, 2.0 * ref_scale, 0.0, 0.0];
            inst.push(border);
        }

        // Keystroke chips.
        if !frame.chips.is_empty() {
            let px = (36.0 * ref_scale).round();
            let pad_x = 0.55 * px;
            let pad_y = 0.32 * px;
            let gap = 0.35 * px;
            let mut laid: [Option<(std::sync::Arc<text::Laid>, f32)>; effects::keys::MAX_CHIPS] = [const { None }; effects::keys::MAX_CHIPS];
            let mut laid_n = 0usize;
            for (t, a) in frame.chips.iter().take(effects::keys::MAX_CHIPS) {
                laid[laid_n] = Some((self.text.layout(&mut self.atlas, t, px, 0.0), *a));
                laid_n += 1;
            }
            let laid_slice = &laid[..laid_n];
            let total: f32 =
                laid_slice.iter().flatten().map(|(l, _)| l.width + 2.0 * pad_x).sum::<f32>() + gap * (laid_n.saturating_sub(1)) as f32;
            let chip_h = px * 1.25 + 2.0 * pad_y;
            let y = match frame.chip_position {
                OverlayPosition::Bottom => h as f32 - chip_h - 0.06 * h as f32,
                OverlayPosition::Top => 0.06 * h as f32,
            };
            let mut x = (w as f32 - total) * 0.5;
            for (l, a) in laid_slice.iter().flatten() {
                let cw = l.width + 2.0 * pad_x;
                let mut bg = Inst::new(KIND_RECT, [x, y, cw, chip_h]);
                bg.color = premul([0.07, 0.07, 0.08, 0.82 * a]);
                bg.q = premul([1.0, 1.0, 1.0, 0.14 * a]);
                bg.p = [chip_h * 0.28, 1.0 * ref_scale.max(1.0), 0.0, 0.0];
                inst.push(bg);
                push_text(&mut inst, l, x + pad_x, y + pad_y, [1.0, 1.0, 1.0, *a]);
                x += cw + gap;
            }
        }

        // Caption.
        if let Some(cap) = &frame.caption {
            let px = (comp.project.captions.size * ref_scale).round();
            let l = self.text.layout(&mut self.atlas, cap, px, w as f32 * 0.78);
            let (pad_x, pad_y) = (0.6 * px, 0.35 * px);
            let bw = l.width + 2.0 * pad_x;
            let bh = l.height + 2.0 * pad_y;
            let bx = (w as f32 - bw) * 0.5;
            let lift = if frame.chips.is_empty() || frame.chip_position != OverlayPosition::Bottom { 0.0 } else { 70.0 * ref_scale };
            let by = match comp.project.captions.position {
                OverlayPosition::Bottom => h as f32 - bh - 0.07 * h as f32 - lift,
                OverlayPosition::Top => 0.07 * h as f32,
            };
            let mut bg = Inst::new(KIND_RECT, [bx, by, bw, bh]);
            bg.color = premul([0.0, 0.0, 0.0, 0.72]);
            bg.p = [0.3 * px, 0.0, 0.0, 0.0];
            inst.push(bg);
            push_text(&mut inst, &l, bx + pad_x, by + pad_y, [1.0, 1.0, 1.0, 1.0]);
        }

        self.flush_atlas();

        // ---- draw ----
        if inst.len() > self.inst_cap {
            self.inst_cap = inst.len().next_power_of_two();
            self.inst_buf = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances"),
                size: (self.inst_cap * std::mem::size_of::<Inst>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.gpu.queue.write_buffer(&self.inst_buf, 0, bytemuck::cast_slice(&inst));
        let n = inst.len() as u32;
        self.instances = inst;
        self.group0(bg_group);
        let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        if run_blur {
            self.encode_blur(&mut enc);
        }
        let target = self.target.as_ref().unwrap();
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.rgba_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group0.as_ref().unwrap().1, &[]);
            pass.set_bind_group(1, &self.screen.as_ref().unwrap_or(&self.blank_nv12).group, &[]);
            pass.set_bind_group(2, &self.cam.as_ref().unwrap_or(&self.blank_nv12).group, &[]);
            pass.set_bind_group(3, &self.atlas_group, &[]);
            pass.set_vertex_buffer(0, self.inst_buf.slice(..));
            pass.draw(0..6, 0..n);
        }
        self.gpu.queue.submit([enc.finish()]);
    }

    /// Prepares cached textures, views, bind groups, and uniforms for the blurred-backdrop passes.
    /// Returns `true` if the blur result needs to be re-rendered into the current command encoder.
    fn prepare_blur(&mut self, canvas_w: f64, amount: f32) -> bool {
        let Some(screen) = &self.screen else { return false };
        let screen_tex_id = screen.tex_id;
        let screen_w = screen.w;
        let screen_h = screen.h;
        let bh = 150u32;
        let bw = ((bh as f64 * canvas_w).round() as u32).clamp(32, 1024);
        if self.blur.as_ref().is_none_or(|b| b.w != bw || b.h != bh) {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let a = tex(&self.gpu.device, "blur a", bw, bh, wgpu::TextureFormat::Rgba8Unorm, usage);
            let b = tex(&self.gpu.device, "blur b", bw, bh, wgpu::TextureFormat::Rgba8Unorm, usage);
            let a_view = a.create_view(&Default::default());
            let b_view = b.create_view(&Default::default());
            let g_h = self.pass_group(2, &a_view, &a_view);
            let g_v = self.pass_group(3, &b_view, &b_view);
            self.blur = Some(BlurState { _a: a, _b: b, a_view, b_view, g_h, g_v, g_cover: None, w: bw, h: bh, last_key: None });
            self.group0 = None;
        }
        let key = (self.screen_upload_serial, canvas_w.to_bits(), amount.to_bits());
        let blur_cached = self.blur.as_ref().unwrap();
        if blur_cached.last_key == Some(key) && blur_cached.g_cover.as_ref().is_some_and(|(id, _)| *id == screen_tex_id) {
            return false;
        }
        let need_cover_bg = blur_cached.g_cover.as_ref().is_none_or(|(id, _)| *id != screen_tex_id);
        let new_cover = if need_cover_bg {
            let screen = self.screen.as_ref().unwrap();
            Some(self.pass_group(1, &screen.y_view, &screen.uv_view))
        } else {
            None
        };
        let blur = self.blur.as_mut().unwrap();
        if let Some(bg) = new_cover {
            blur.g_cover = Some((screen_tex_id, bg));
        }
        blur.last_key = Some(key);

        let screen_aspect = screen_w as f64 / screen_h as f64;
        // Cover: the screen fills the canvas, centred, cropping the overflow.
        let (su, sv) = if screen_aspect > canvas_w { (canvas_w / screen_aspect, 1.0) } else { (1.0, screen_aspect / canvas_w) };
        let cover = PassParams {
            a: [((1.0 - su) * 0.5) as f32, ((1.0 - sv) * 0.5) as f32, su as f32, sv as f32],
            b: [1.0 / screen_w as f32, 1.0 / screen_h as f32, 0.0, 0.0],
        };
        let sigma = 2.0 + 10.0 * amount.clamp(0.0, 1.0);
        let blur_h = PassParams { a: [1.0 / bw as f32, 0.0, sigma, 0.0], b: [0.0; 4] };
        let blur_v = PassParams { a: [0.0, 1.0 / bh as f32, sigma, 0.0], b: [0.0; 4] };
        let q = &self.gpu.queue;
        q.write_buffer(&self.pass_params[1], 0, bytemuck::bytes_of(&cover));
        q.write_buffer(&self.pass_params[2], 0, bytemuck::bytes_of(&blur_h));
        q.write_buffer(&self.pass_params[3], 0, bytemuck::bytes_of(&blur_v));
        true
    }

    fn encode_blur(&self, enc: &mut wgpu::CommandEncoder) {
        let Some(blur) = &self.blur else { return };
        let Some((_, g_cover)) = &blur.g_cover else { return };
        let steps: [(&wgpu::RenderPipeline, &wgpu::BindGroup, &wgpu::TextureView); 5] = [
            (&self.pass_cover, g_cover, &blur.a_view),
            (&self.pass_blur, &blur.g_h, &blur.b_view),
            (&self.pass_blur, &blur.g_v, &blur.a_view),
            (&self.pass_blur, &blur.g_h, &blur.b_view),
            (&self.pass_blur, &blur.g_v, &blur.a_view),
        ];
        for (pipe, group, view) in steps {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blur step"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Reads the last rendered frame as tightly packed RGBA into `out` (reusing its allocation).
    pub fn read_rgba_into(&mut self, out: &mut Vec<u8>) {
        let device = &self.gpu.device;
        let t = self.target.as_mut().expect("render first");
        let rb = t.rgba_readback.get_or_insert_with(|| ReadbackBuf::new(device, "readback rgba", t.w, t.h, 4));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("readback") });
        rb.encode_copy(&mut enc, &t.rgba, t.w);
        self.gpu.queue.submit([enc.finish()]);
        rb.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rb.copy_mapped_into(out);
    }

    /// The last rendered frame as tightly packed RGBA (sRGB, opaque).
    pub fn read_rgba(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        self.read_rgba_into(&mut out);
        out
    }

    /// Converts the last rendered frame to NV12 on the GPU (BT.709, limited range) and copies
    /// the Y and UV planes into `y_out` and `uv_out` in a single command submission and poll.
    pub fn read_nv12_into(&mut self, y_out: &mut Vec<u8>, uv_out: &mut Vec<u8>) {
        let device = &self.gpu.device;
        let t = self.target.as_mut().expect("render first");
        let (cw, ch) = (t.w / 2, t.h / 2);
        let (y_rb, uv_rb) =
            t.nv12_readback.get_or_insert_with(|| (ReadbackBuf::new(device, "readback y", t.w, t.h, 1), ReadbackBuf::new(device, "readback uv", cw, ch, 2)));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nv12") });
        for (pipe, view) in [(&self.pass_y, &t.y_view), (&self.pass_uv, &t.uv_view)] {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nv12"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &t.nv12_groups, &[]);
            pass.draw(0..3, 0..1);
        }
        y_rb.encode_copy(&mut enc, &t.y, t.w);
        uv_rb.encode_copy(&mut enc, &t.uv, cw);
        self.gpu.queue.submit([enc.finish()]);
        y_rb.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        uv_rb.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        y_rb.copy_mapped_into(y_out);
        uv_rb.copy_mapped_into(uv_out);
    }

    /// The last rendered frame converted to NV12 on the GPU (BT.709, limited range).
    pub fn read_nv12(&mut self) -> (Vec<u8>, Vec<u8>) {
        let (mut y, mut uv) = (Vec::new(), Vec::new());
        self.read_nv12_into(&mut y, &mut uv);
        (y, uv)
    }
}

/// Scales `(w, h)` proportionally so neither dimension exceeds `max`.
fn fit_within(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max {
        return (w, h);
    }
    let scale = (max as f64 / w as f64).min(max as f64 / h as f64);
    (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1))
}

fn push_text(inst: &mut Vec<Inst>, l: &text::Laid, x: f32, y: f32, color: [f32; 4]) {
    let c = premul(color);
    for q in &l.quads {
        let mut i = Inst::new(KIND_SPRITE, [x + q.x, y + q.y, q.w, q.h]);
        i.uv = q.slot.uv();
        i.color = c;
        inst.push(i);
    }
}

/// Canvas → texture UV mapping that makes an image of `image_aspect` cover a canvas of width
/// `canvas_w` (height 1): `(offset.xy, scale.xy)` with `uv = (c - offset) * scale`.
fn cover_mapping(canvas_w: f64, image_aspect: f64) -> [f32; 4] {
    if image_aspect > canvas_w {
        // Image is wider: fit height, crop sides.
        let shown_w = image_aspect; // canvas units the full image width spans
        let off = (canvas_w - shown_w) * 0.5;
        [off as f32, 0.0, (1.0 / shown_w) as f32, 1.0]
    } else {
        let shown_h = canvas_w / image_aspect;
        let off = (1.0 - shown_h) * 0.5;
        [0.0, off as f32, (1.0 / canvas_w) as f32, (1.0 / shown_h) as f32]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_within_preserves_aspect_ratio() {
        assert_eq!(fit_within(1920, 1080, 4096), (1920, 1080));
        assert_eq!(fit_within(6000, 3000, 4096), (4096, 2048));
        assert_eq!(fit_within(2000, 8000, 4096), (1024, 4096));
        assert_eq!(fit_within(10000, 10, 4096), (4096, 4));
    }

    #[test]
    fn preset_oklab_cache_matches_direct_conversion() {
        for p in backgrounds::PRESETS {
            let cached = backgrounds::preset_oklab(p.id);
            let direct_base = backgrounds::to_oklab(backgrounds::hex(p.base));
            assert_eq!(cached.base, [direct_base[0], direct_base[1], direct_base[2], 1.0]);
            assert_eq!(cached.count, p.blobs.len() as u32);
            for (i, b) in p.blobs.iter().enumerate() {
                let direct = backgrounds::to_oklab(backgrounds::hex(b.color));
                assert_eq!(cached.blobs[i], [direct[0], direct[1], direct[2], 1.0]);
            }
        }
    }
}
