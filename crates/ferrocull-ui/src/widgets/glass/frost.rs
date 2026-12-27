//! Draws a glass surface on the GPU.
//!
//! Each surface copies the part of the frame it covers, blurs the copy at a
//! quarter of its size, and draws it back tinted. The copy is kept until the
//! end of the frame so that [`Step::Veil`] can lay it over the finished surface
//! to fade it as a whole.

use std::collections::HashMap;

use iced::{Rectangle, Size};
use iced_wgpu::{graphics::Viewport, primitive, wgpu};

use super::{Material, Pane};

/// Bytes of the shader's uniforms: six vectors of four numbers.
const UNIFORMS: usize = 24;

/// How far the blurred copy is scaled down.
const REDUCTION: u32 = 4;

/// The two draws of a surface, before and after its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Surface,
    Veil,
}

/// One draw of the glass surface `pane`, `inset` into the bounds it is drawn
/// with, which leave room for its shadow.
#[derive(Debug, Clone, Copy)]
pub(super) struct Frost {
    pub(super) pane: Pane,
    pub(super) step: Step,
    pub(super) material: Material,
    pub(super) inset: f32,
    pub(super) shown: f32,
}

/// The copy of the frame behind one surface, and what draws from it.
#[derive(Debug)]
struct Backdrop {
    origin: (u32, u32),
    size: (u32, u32),
    copy: wgpu::Texture,
    /// The two small textures the blur passes alternate between.
    small: [wgpu::TextureView; 2],
    uniforms: [wgpu::Buffer; 3],
    /// What each draw reads, by [`Read`].
    reads: [wgpu::BindGroup; 4],
    in_use: bool,
}

/// The bind groups of a [`Backdrop`]: a uniform buffer and a texture.
#[derive(Debug, Clone, Copy)]
enum Read {
    /// The copy, for the first horizontal pass and the veil.
    Copy,
    /// The first small texture, for a horizontal pass.
    SmallAcross,
    /// The second small texture, for a vertical pass.
    SmallDown,
    /// The finished blur.
    Blurred,
}

#[derive(Debug)]
pub(super) struct Pipeline {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    blur: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    solid: wgpu::RenderPipeline,
    veil: wgpu::RenderPipeline,
    backdrops: HashMap<Pane, Backdrop>,
}

impl primitive::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("frost.wgsl"));
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glass"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = |entry_point, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("cover"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry_point),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);

        Self {
            format,
            blur: pipeline("blur", None),
            glass: pipeline("glass", over),
            solid: pipeline("solid", over),
            veil: pipeline("veil", over),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("glass"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..wgpu::SamplerDescriptor::default()
            }),
            layout,
            backdrops: HashMap::new(),
        }
    }

    /// Frees the textures of every surface the frame did not show.
    fn trim(&mut self) {
        self.backdrops
            .retain(|_, backdrop| std::mem::take(&mut backdrop.in_use));
    }
}

impl Pipeline {
    fn backdrop(&self, device: &wgpu::Device, size: (u32, u32)) -> Backdrop {
        let texture = |(width, height), usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("glass"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let view = |of: &wgpu::Texture| of.create_view(&wgpu::TextureViewDescriptor::default());
        let copy = texture(size, wgpu::TextureUsages::COPY_DST);
        let copy_view = view(&copy);
        let reduced = (size.0.div_ceil(REDUCTION), size.1.div_ceil(REDUCTION));
        let small =
            [(); 2].map(|()| view(&texture(reduced, wgpu::TextureUsages::RENDER_ATTACHMENT)));

        let uniforms = [(); 3].map(|()| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("glass"),
                size: (UNIFORMS * size_of::<f32>()) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let read = |uniform: &wgpu::Buffer, source| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glass"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        };
        // In the order of `Read`.
        let reads = [
            read(&uniforms[0], &copy_view),
            read(&uniforms[1], &small[0]),
            read(&uniforms[2], &small[1]),
            read(&uniforms[0], &small[0]),
        ];

        Backdrop {
            origin: (0, 0),
            size,
            copy,
            small,
            uniforms,
            reads,
            in_use: true,
        }
    }
}

/// The part of a window `target` in size that `bounds` covers, in whole
/// physical pixels: its origin and size, or `None` when it covers nothing.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to the window, whose size fits u32"
)]
fn covered(bounds: Rectangle, target: Size<u32>) -> Option<((u32, u32), (u32, u32))> {
    let span = |start: f32, length: f32, limit: u32| {
        let from = (start.floor().max(0.0) as u32).min(limit);
        let to = ((start + length).ceil().max(0.0) as u32).min(limit);
        (from, to - from)
    };
    let (x, width) = span(bounds.x, bounds.width, target.width);
    let (y, height) = span(bounds.y, bounds.height, target.height);
    (width > 0 && height > 0).then_some(((x, y), (width, height)))
}

impl Frost {
    /// The shader's uniforms for a blur pass that samples `step` apart.
    #[expect(
        clippy::cast_precision_loss,
        reason = "texture sizes are far below f32's exact-integer range"
    )]
    fn uniforms(
        &self,
        step: [f32; 2],
        backdrop: &Backdrop,
        surface: Rectangle,
        scale: f32,
        is_srgb: bool,
    ) -> [f32; UNIFORMS] {
        let Material {
            tint,
            cover,
            limit,
            is_light,
            saturation,
            radius,
            shadow,
        } = self.material;
        let flag = |on| if on { 1.0 } else { 0.0 };
        [
            step[0],
            step[1],
            backdrop.size.0 as f32,
            backdrop.size.1 as f32,
            surface.x - backdrop.origin.0 as f32,
            surface.y - backdrop.origin.1 as f32,
            surface.width,
            surface.height,
            tint.r,
            tint.g,
            tint.b,
            cover,
            radius * scale,
            limit,
            flag(is_light),
            flag(is_srgb),
            shadow.color.a,
            shadow.blur_radius * scale,
            shadow.offset.y * scale,
            saturation,
            self.shown,
            0.0,
            0.0,
            0.0,
        ]
    }
}

impl iced_wgpu::Primitive for Frost {
    type Pipeline = Pipeline;

    #[expect(
        clippy::cast_precision_loss,
        reason = "texture sizes are far below f32's exact-integer range"
    )]
    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        // The veil reads what the surface before it prepared.
        if self.step == Step::Veil {
            return;
        }
        let scale = viewport.scale_factor();
        let Some((origin, size)) = covered(*bounds * scale, viewport.physical_size()) else {
            pipeline.backdrops.remove(&self.pane);
            return;
        };
        if pipeline
            .backdrops
            .get(&self.pane)
            .is_none_or(|backdrop| backdrop.size != size)
        {
            let backdrop = pipeline.backdrop(device, size);
            pipeline.backdrops.insert(self.pane, backdrop);
        }
        let is_srgb = pipeline.format.is_srgb();
        let backdrop = pipeline
            .backdrops
            .get_mut(&self.pane)
            .expect("the backdrop was just made");
        backdrop.origin = origin;
        backdrop.in_use = true;

        let surface = bounds.shrink(self.inset) * scale;
        let (across, down) = (scale / size.0 as f32, scale / size.1 as f32);
        // The first pass reads the full-size copy, so it steps half as far to
        // skip no pixel. The others step one pixel of the small textures.
        let steps = [[across * 2.0, 0.0], [across * 4.0, 0.0], [0.0, down * 4.0]];
        for (step, buffer) in steps.into_iter().zip(&backdrop.uniforms) {
            let numbers = self.uniforms(step, backdrop, surface, scale, is_srgb);
            let bytes: Vec<u8> = numbers.into_iter().flat_map(f32::to_ne_bytes).collect();
            queue.write_buffer(buffer, 0, &bytes);
        }
    }

    fn render(
        &self,
        pipeline: &Pipeline,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clip_bounds: &Rectangle<u32>,
    ) {
        // Nothing is kept for a surface outside the window.
        let Some(backdrop) = pipeline.backdrops.get(&self.pane) else {
            return;
        };
        let frame = target.texture();
        let can_copy = frame.usage().contains(wgpu::TextureUsages::COPY_SRC);

        let draw = |pass: &mut wgpu::RenderPass<'_>, with: &wgpu::RenderPipeline, read: Read| {
            pass.set_pipeline(with);
            pass.set_bind_group(0, &backdrop.reads[read as usize], &[]);
            pass.draw(0..3, 0..1);
        };
        let composed = match (self.step, can_copy) {
            (Step::Surface, true) => {
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: frame,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: backdrop.origin.0,
                            y: backdrop.origin.1,
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    backdrop.copy.as_image_copy(),
                    backdrop.copy.size(),
                );
                let [first, second] = &backdrop.small;
                // Across then down, twice.
                for (read, into) in [
                    (Read::Copy, second),
                    (Read::SmallDown, first),
                    (Read::SmallAcross, second),
                    (Read::SmallDown, first),
                ] {
                    draw(&mut begin(encoder, into), &pipeline.blur, read);
                }
                (&pipeline.glass, Read::Blurred)
            }
            (Step::Surface, false) => (&pipeline.solid, Read::Blurred),
            (Step::Veil, true) => (&pipeline.veil, Read::Copy),
            // There is no backdrop to lay over the surface and its content. Fading
            // the surface alone would leave the text on nothing, so neither fades.
            (Step::Veil, false) => return,
        };

        let mut pass = begin(encoder, target);
        #[expect(
            clippy::cast_precision_loss,
            reason = "window sizes are far below f32's exact-integer range"
        )]
        pass.set_viewport(
            backdrop.origin.0 as f32,
            backdrop.origin.1 as f32,
            backdrop.size.0 as f32,
            backdrop.size.1 as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(
            clip_bounds.x,
            clip_bounds.y,
            clip_bounds.width,
            clip_bounds.height,
        );
        draw(&mut pass, composed.0, composed.1);
    }
}

/// A pass that draws over what `target` holds.
fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("glass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

#[cfg(test)]
mod tests {
    use iced::{Point, Rectangle, Size};

    use super::covered;

    #[test]
    fn a_surface_partly_outside_the_window_copies_only_what_shows() {
        let window = Size::new(100, 80);
        let at = |x, y| Rectangle::new(Point::new(x, y), Size::new(40.5, 20.0));
        assert_eq!(covered(at(10.2, 5.0), window), Some(((10, 5), (41, 20))));
        assert_eq!(covered(at(-30.0, 70.0), window), Some(((0, 70), (11, 10))));
        assert_eq!(covered(at(-60.0, 0.0), window), None);
        assert_eq!(covered(at(200.0, 0.0), window), None);
    }
}
