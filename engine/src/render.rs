//! The picture as characters, drawn by the GPU.

use std::sync::{PoisonError, RwLock};

use wgpu::util::DeviceExt as _;

mod html;

use crate::{
    Frame,
    font::Atlas,
    grid::Grid,
    look::{Ink, Look, MOST_COLOURS, Style},
};

/// Samples of a cell, across and down: as `PER_CELL` in the shader.
const PER_CELL: (u32, u32) = (4, 6);
/// For each cell or dot when to take the next step up: blue noise (Ulichney's void and cluster), 64 x 64, so that it
/// has neither a pattern nor clumps.
const NOISE: &[u8; 64 * 64] = include_bytes!("shaders/noise.bin");
const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const COLOUR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The picture as it comes in.
const SOURCE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// By how much a new character must fit better than the one a cell has, for `draw_next`: a part of the way from no ink
/// to the fullest.
const MARGIN: f32 = 0.02;

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    average: wgpu::RenderPipeline,
    gradient: wgpu::RenderPipeline,
    detail: wgpu::RenderPipeline,
    choose: wgpu::RenderPipeline,
    paint: wgpu::RenderPipeline,
    original: wgpu::RenderPipeline,
    clear: wgpu::RenderPipeline,
    /// The picture, then each half as large as the one before.
    picture: Vec<wgpu::TextureView>,
    characters: Vec<char>,
    glyphs: wgpu::Buffer,
    atlas: wgpu::TextureView,
    noise: wgpu::TextureView,
    /// A character and its colour for each cell of the last drawing.
    cells: wgpu::Texture,
    drawing: wgpu::Texture,
    /// The settings of the last drawing.
    painted: Settings,
    /// What the cells are of, as long as the atlas is the same.
    drawn: Option<(Look, Grid)>,
}

/// `Settings` of the shader. All of it is `f32`, so nothing has to be aligned but by the order.
#[derive(Clone, Copy)]
struct Settings([f32; 28 + 4 * MOST_COLOURS]);

impl Default for Settings {
    fn default() -> Self {
        Self([0.0; _])
    }
}

impl Settings {
    /// For a pass that shrinks the picture to `size`.
    fn size(mut self, (width, height): (u32, u32)) -> Self {
        self.0[16] = width as f32;
        self.0[17] = height as f32;
        self
    }

    /// The source has straight alpha: only the picture itself.
    fn straight(mut self, straight: bool) -> Self {
        self.0[11] = f32::from(u8::from(straight));
        self
    }

    fn margin(mut self, margin: f32) -> Self {
        self.0[7] = margin;
        self
    }

    fn ground(mut self, ground: [u8; 3]) -> Self {
        self.0[8..11].copy_from_slice(&ground.map(linear));
        self
    }
}

fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn bytes(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn texture(device: &wgpu::Device, (width, height): (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&Default::default())
}

/// Held for reading while work is handed to the GPU. Who changes the size of a window holds it for writing: wgpu panics
/// when another thread hands in work meanwhile.
pub static SUBMITTING: RwLock<()> = RwLock::new(());

impl Renderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/glyph.wgsl"));
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let image = |view_dimension| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(0, uniform),
                entry(1, uniform),
                entry(2, image(wgpu::TextureViewDimension::D2)),
                entry(3, image(wgpu::TextureViewDimension::D2)),
                entry(4, image(wgpu::TextureViewDimension::D2Array)),
                entry(5, image(wgpu::TextureViewDimension::D2)),
                entry(6, image(wgpu::TextureViewDimension::D2)),
            ],
        });
        let pipelines = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |name, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&pipelines),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("cover"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(name),
                    targets: &[Some(format.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let empty = texture(device, (1, 1), COLOUR);
        let noise = texture(device, (64, 64), wgpu::TextureFormat::R8Unorm);
        let mut renderer = Self {
            device: device.clone(),
            queue: queue.clone(),
            average: pipeline("average", LIGHT),
            gradient: pipeline("gradient", LIGHT),
            detail: pipeline("detail", LIGHT),
            choose: pipeline("choose", COLOUR),
            paint: pipeline("paint", COLOUR),
            original: pipeline("original", COLOUR),
            clear: pipeline("clear", COLOUR),
            layout,
            picture: vec![view(&empty)],
            characters: Vec::new(),
            glyphs: device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 256 * 32,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            atlas: view(&empty),
            noise: view(&noise),
            cells: empty.clone(),
            drawing: empty,
            painted: Settings::default(),
            drawn: None,
        };
        renderer.upload(&noise, NOISE, 1);
        renderer.set_atlas(&Atlas {
            cell: (1, 1),
            characters: vec![' '],
            ink: vec![0.0],
            shape: vec![[0.0; 6]],
            pixels: vec![0],
        });
        renderer
    }

    /// At most as large as the device takes: 8192 a side everywhere.
    pub fn set_picture(&mut self, frame: &Frame) {
        let mut size = (frame.width, frame.height);
        let whole = self.picture[0].texture();
        // The frames of a video are of one size: they go into the textures of the one before.
        if (whole.format(), whole.width(), whole.height()) != (SOURCE, size.0, size.1) {
            self.picture = vec![view(&texture(&self.device, size, SOURCE))];
            while size.0.min(size.1) > 1 {
                size = (size.0 / 2, size.1 / 2);
                self.picture.push(view(&texture(&self.device, size, LIGHT)));
            }
        }
        self.upload(self.picture[0].texture(), &frame.rgba, 4);
        for (level, pair) in self.picture.windows(2).enumerate() {
            let half = pair[1].texture();
            let settings = Settings::default().size((half.width(), half.height())).straight(level == 0);
            self.pass(&self.average, settings, &[&pair[0]], half);
        }
    }

    pub fn set_atlas(&mut self, atlas: &Atlas) {
        let mut most = [f32::MIN_POSITIVE; 6];
        for shape in &atlas.shape {
            for (most, ink) in most.iter_mut().zip(shape) {
                *most = most.max(*ink);
            }
        }
        // Each region by its fullest: letters have little ink at the bottom, which would never be called full.
        let glyphs = atlas.shape.iter().zip(&atlas.ink).flat_map(|(shape, ink)| {
            let s: [f32; 6] = std::array::from_fn(|i| shape[i] / most[i]);
            [s[0], s[1], s[2], s[3], s[4], s[5], *ink, 0.0]
        });
        self.drawn = None;
        self.queue.write_buffer(&self.glyphs, 0, &bytes(glyphs));
        self.characters.clone_from(&atlas.characters);
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: atlas.cell.0,
                height: atlas.cell.1,
                depth_or_array_layers: atlas.characters.len() as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.upload(&texture, &atlas.pixels, 1);
        self.atlas = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
    }

    /// The atlas must be that of `look`, with the cells of `grid`. What is larger than a texture may be is cut off.
    pub fn draw(&mut self, look: &Look, grid: Grid) -> wgpu::Texture {
        self.drawn = None;
        self.draw_next(look, grid)
    }

    /// `draw` for the next frame of a video: a cell keeps its character until another fits clearly better, so that
    /// noise doesn't make it flicker. The same as `draw` after another grid, atlas or look.
    pub fn draw_next(&mut self, look: &Look, grid: Grid) -> wgpu::Texture {
        let steady = self.drawn.take().is_some_and(|(of, on)| of == *look && on == grid);
        let limit = self.device.limits().max_texture_dimension_2d;
        // Not by the cells' pixels: those cut the drawing below, and must not change which characters it has.
        let cells = (grid.columns.min(limit / PER_CELL.0), grid.rows.min(limit / PER_CELL.1));
        let parts = match look.style {
            Style::Dots => (2, 4),
            Style::Blocks => (2, 2),
            _ => PER_CELL,
        };
        let fine = (cells.0 * parts.0, cells.1 * parts.1);
        let settings = self.settings(look, grid);

        let samples = texture(&self.device, fine, LIGHT);
        let (level, shrink) = self.level(fine, settings);
        self.pass(&self.average, shrink, &[level], &samples);
        let around = match look.style {
            Style::Shading | Style::Shape => None,
            Style::Edges => Some(&self.gradient),
            Style::Dots | Style::Blocks => Some(&self.detail),
        };
        let edges = texture(&self.device, if around.is_some() { fine } else { (1, 1) }, LIGHT);
        if let Some(pipeline) = around {
            self.pass(pipeline, settings, &[&view(&samples)], &edges);
        }
        // A new texture: the cells before are read while these are written.
        let before = std::mem::replace(&mut self.cells, texture(&self.device, cells, COLOUR));
        let choosing = settings.margin(if steady { MARGIN } else { 0.0 });
        self.pass(&self.choose, choosing, &[&view(&samples), &view(&edges), &view(&before)], &self.cells);
        let size = ((cells.0 * grid.cell_width).min(limit), (cells.1 * grid.cell_height).min(limit));
        self.drawing = texture(&self.device, size, COLOUR);
        self.pass(&self.paint, settings, &[&view(&self.cells)], &self.drawing);
        self.painted = settings;
        self.drawn = Some((look.clone(), grid));
        self.drawing.clone()
    }

    /// The picture as it is, at the size of a drawing.
    pub fn original(&self, look: &Look, size: (u32, u32)) -> wgpu::Texture {
        let limit = self.device.limits().max_texture_dimension_2d;
        let size = (size.0.clamp(1, limit), size.1.clamp(1, limit));
        let target = texture(&self.device, size, COLOUR);
        let (level, settings) = self.level(size, Settings::default().ground(look.ground));
        self.pass(&self.original, settings, &[level], &target);
        target
    }

    /// The last drawing. Waits for the GPU.
    pub fn read(&self) -> Frame {
        Frame { width: self.drawing.width(), height: self.drawing.height(), rgba: self.download(&self.drawing) }
    }

    /// The last drawing with only its characters opaque, in straight alpha, for a file to lay over something else. Over
    /// the ground colour it is the drawing again. As `text`, it needs the atlas of that drawing. Waits for the GPU.
    pub fn read_transparent(&self) -> Frame {
        let (width, height) = (self.drawing.width(), self.drawing.height());
        let target = texture(&self.device, (width, height), COLOUR);
        self.pass(&self.clear, self.painted, &[&view(&self.cells)], &target);
        Frame { width, height, rgba: self.download(&target) }
    }

    /// The last drawing as a web page of its own, with the `look` and `grid` it was drawn with. Waits for the GPU.
    pub fn html(&self, look: &Look, grid: Grid) -> String {
        html::page(&self.download(&self.cells), self.cells.width(), &self.characters, look, grid.aspect)
    }

    /// The last drawing as lines of characters. Waits for the GPU.
    pub fn text(&self) -> String {
        let cells = self.download(&self.cells);
        let lines = cells.chunks_exact(self.cells.width() as usize * 4);
        let lines = lines.map(|line| -> String {
            line.as_chunks::<4>().0.iter().map(|cell| self.characters[usize::from(cell[3])]).collect()
        });
        lines.collect::<Vec<_>>().join("\n")
    }

    fn settings(&self, look: &Look, grid: Grid) -> Settings {
        let (kind, colours) = match &look.ink {
            Ink::One(colour) => (1.0, std::slice::from_ref(colour)),
            Ink::Scale(colours) if !colours.is_empty() => (2.0, &colours[..]),
            Ink::Nearest(colours) if !colours.is_empty() => (3.0, &colours[..]),
            _ => (0.0, &[][..]),
        };
        let place = |c| self.characters.iter().position(|&other| other == c).map_or(-1.0, |i| i as f32);
        let mut settings = Settings::default();
        settings.0[..28].copy_from_slice(&[
            grid.columns as f32,
            grid.rows as f32,
            grid.cell_width as f32,
            grid.cell_height as f32,
            kind,
            colours.len().min(MOST_COLOURS) as f32,
            look.dithering.clamp(0.0, 1.0),
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            look.exposure,
            look.contrast,
            look.gamma,
            f32::from(u8::from(look.invert)),
            0.0,
            0.0,
            match look.style {
                Style::Shading => 0.0,
                Style::Shape => 1.0,
                Style::Edges => 2.0,
                Style::Dots => 3.0,
                Style::Blocks => 4.0,
            },
            self.characters.len() as f32,
            place('|'),
            place('/'),
            place('-'),
            place('\\'),
            place('_'),
            grid.aspect,
            0.0,
            0.0,
        ]);
        for (to, colour) in settings.0[28..].as_chunks_mut::<4>().0.iter_mut().zip(colours) {
            to[..3].copy_from_slice(&colour.map(linear));
        }
        settings.ground(look.ground)
    }

    /// The smallest copy of the picture that still has two pixels for each of `size`, and the settings to shrink it.
    fn level(&self, size: (u32, u32), settings: Settings) -> (&wgpu::TextureView, Settings) {
        let whole = self.picture[0].texture();
        let part = (whole.width() / size.0).min(whole.height() / size.1);
        let level = (part.max(2).ilog2() as usize - 1).min(self.picture.len() - 1);
        (&self.picture[level], settings.size(size).straight(level == 0))
    }

    fn pass(
        &self,
        pipeline: &wgpu::RenderPipeline,
        settings: Settings,
        // What the shader calls `first`, `second` and `before`; a pass gets the first where it has no other.
        inputs: &[&wgpu::TextureView],
        target: &wgpu::Texture,
    ) {
        let settings = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &bytes(settings.0),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let resources = [
            settings.as_entire_binding(),
            self.glyphs.as_entire_binding(),
            wgpu::BindingResource::TextureView(inputs[0]),
            wgpu::BindingResource::TextureView(inputs.get(1).unwrap_or(&inputs[0])),
            wgpu::BindingResource::TextureView(&self.atlas),
            wgpu::BindingResource::TextureView(inputs.get(2).unwrap_or(&inputs[0])),
            wgpu::BindingResource::TextureView(&self.noise),
        ];
        let entries: Vec<_> =
            (0..).zip(resources).map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource }).collect();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &entries,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view(target),
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.submit(encoder);
    }

    fn submit(&self, encoder: wgpu::CommandEncoder) {
        let _submitting = SUBMITTING.read().unwrap_or_else(PoisonError::into_inner);
        self.queue.submit([encoder.finish()]);
    }

    fn upload(&self, texture: &wgpu::Texture, pixels: &[u8], bytes_each: u32) {
        self.queue.write_texture(
            texture.as_image_copy(),
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(texture.width() * bytes_each),
                rows_per_image: Some(texture.height()),
            },
            texture.size(),
        );
    }

    fn download(&self, texture: &wgpu::Texture) -> Vec<u8> {
        let row = texture.width() * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(padded) * u64::from(texture.height()),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: None },
            },
            texture.size(),
        );
        self.submit(encoder);
        buffer.map_async(wgpu::MapMode::Read, .., |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("the GPU is gone");
        let mapped = buffer.get_mapped_range(..).expect("mapped just now");
        // Row by row, not byte by byte: a video reads every frame back.
        let mut pixels = Vec::with_capacity(row as usize * texture.height() as usize);
        for line in mapped.chunks_exact(padded as usize) {
            pixels.extend_from_slice(&line[..row as usize]);
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use std::{
        pin::pin,
        sync::LazyLock,
        task::{Context, Poll, Waker},
    };

    use super::*;
    use crate::{font::Fonts, look::Font};

    fn now<T>(future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
                return value;
            }
        }
    }

    /// One device for all tests, as weak as the one the window gives.
    // Devices made side by side deadlock Windows' loader while the drivers load.
    static GPU: LazyLock<(wgpu::Device, wgpu::Queue)> = LazyLock::new(|| {
        let adapter = now(wgpu::Instance::default().request_adapter(&Default::default())).expect("a graphics card");
        now(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("a device")
    });

    /// With an atlas whose characters are blocks of ink.
    fn renderer(characters: &str) -> Renderer {
        let mut renderer = Renderer::new(&GPU.0, &GPU.1);
        renderer.set_atlas(&blocks(characters));
        renderer
    }

    fn blocks(characters: &str) -> Atlas {
        let characters: Vec<char> = characters.chars().collect();
        let most = (characters.len() - 1).max(1) as f32;
        let ink: Vec<f32> = (0..characters.len()).map(|i| i as f32 / most).collect();
        Atlas {
            cell: (4, 8),
            shape: ink.iter().map(|&ink| [ink; 6]).collect(),
            pixels: ink.iter().flat_map(|ink| [(ink * 255.0) as u8; 32]).collect(),
            characters,
            ink,
        }
    }

    fn picture(width: u32, height: u32, grey: impl Fn(u32, u32) -> u8) -> Frame {
        let pixels = (0..width * height).flat_map(|i| {
            let v = grey(i % width, i / width);
            [v, v, v, 255]
        });
        Frame { width, height, rgba: pixels.collect() }
    }

    /// Without dithering, so that each cell has what fits it best.
    fn look(style: Style) -> Look {
        Look { style, ground: [0; 3], dithering: 0.0, ..Look::default() }
    }

    fn grid(columns: u32, rows: u32) -> Grid {
        Grid { columns, rows, cell_width: 4, cell_height: 8, aspect: 2.0 }
    }

    #[test]
    fn a_drawing_too_tall_for_a_texture_loses_pixels_not_rows() {
        let mut renderer = renderer(" @");
        renderer.set_picture(&picture(4, 4, |_, _| 255));
        let limit = renderer.device.limits().max_texture_dimension_2d;
        let tall = Grid { cell_height: limit / 50, ..grid(4, 100) };
        let drawing = renderer.draw(&look(Style::Shading), tall);
        assert_eq!((renderer.text().lines().count(), drawing.height()), (100, limit));
    }

    #[test]
    fn a_ramp_goes_from_the_emptiest_to_the_fullest_and_invert_turns_it_round() {
        let mut renderer = renderer(" .:-=+*#%@");
        renderer.set_picture(&picture(1000, 200, |x, _| (x * 255 / 999) as u8));
        for style in [Style::Shading, Style::Shape] {
            let mut look = look(style);
            renderer.draw(&look, grid(40, 4));
            let text = renderer.text();
            let lines: Vec<_> = text.lines().collect();
            assert_eq!(lines.len(), 4);
            for line in lines {
                let places: Vec<_> = line.chars().map(|c| " .:-=+*#%@".find(c)).collect();
                assert_eq!(places.len(), 40);
                assert!(places.is_sorted(), "{line}");
                assert!(line.starts_with(' ') && line.ends_with('@'), "{line}");
            }
            look.invert = true;
            renderer.draw(&look, grid(40, 4));
            let text = renderer.text();
            assert!(text.starts_with('@') && text.ends_with(' '), "{text}");
        }
    }

    #[test]
    fn a_diagonal_edge_gives_slashes_only_if_the_atlas_has_them() {
        // From corner to corner of cells twice as high as wide.
        let diagonal = picture(400, 400, |x, y| if x + y < 400 { 0 } else { 255 });
        for (characters, slash) in [(" |/-\\_@", true), (" .@", false)] {
            let mut renderer = renderer(characters);
            renderer.set_picture(&diagonal);
            renderer.draw(&look(Style::Edges), grid(40, 20));
            let text = renderer.text();
            assert!(!text.contains(['|', '\\', '_']), "{text}");
            assert_eq!(text.lines().all(|line| line.contains('/')), slash, "{text}");
        }
    }

    #[test]
    fn one_colour_is_drawn_as_it_is_and_the_picture_keeps_its_hue() {
        let mut renderer = renderer(" @");
        renderer.set_picture(&Frame {
            width: 40,
            height: 1,
            rgba: [[255, 0, 0, 255].repeat(20), [255, 255, 255, 0].repeat(20)].concat(),
        });
        let mut look = look(Style::Shading);
        look.exposure = 3.0;
        renderer.draw(&look, grid(2, 1));
        let frame = renderer.read();
        assert_eq!((frame.width, frame.height), (8, 8));
        assert_eq!(frame.rgba[..4], [255, 0, 0, 255]);
        assert_eq!(frame.rgba[28..32], [0, 0, 0, 255], "clear is the ground");
        look.ink = Ink::One([10, 200, 90]);
        renderer.draw(&look, grid(2, 1));
        assert_eq!(renderer.read().rgba[..4], [10, 200, 90, 255]);
    }

    #[test]
    fn the_characters_do_not_depend_on_the_size_of_a_cell() {
        let mut renderer = renderer(" ");
        // Light from left to right, a circle and diagonal lines.
        let drawn = picture(400, 300, |x, y| {
            let (dx, dy) = (x as f32 - 130.0, y as f32 - 150.0);
            if (dx * dx + dy * dy).sqrt() < 90.0 {
                255
            } else if x > 220 && ((x + y) % 60 < 9 || (x + 300 - y) % 90 < 5) {
                0
            } else {
                (x * 255 / 399) as u8
            }
        });
        renderer.set_picture(&drawn);
        let fonts = Fonts::load();
        for name in ["JetBrains Mono", "VT323"] {
            for line_height in [1.0, 1.15] {
                for style in [Style::Shading, Style::Shape, Style::Edges, Style::Dots, Style::Blocks] {
                    let look = Look { font: Font::Named(name.into()), line_height, dithering: 0.8, ..look(style) };
                    let aspect = fonts.aspect(&look).unwrap();
                    let texts = [5, 7, 12, 24].map(|cell| {
                        let grid = Grid::new((400, 300), 80, aspect, 80 * cell);
                        let cell = (grid.cell_width, grid.cell_height);
                        renderer.set_atlas(&fonts.atlas(&look, cell).unwrap());
                        renderer.draw(&look, grid);
                        renderer.text()
                    });
                    assert!(texts.iter().all(|text| *text == texts[0]), "{name} {line_height} {style:?}");
                }
            }
        }
    }

    /// A faint slanted edge under noise that is new in every frame.
    fn noisy(number: u32, (dark, bright, noise, slant): (u8, u8, u32, f32)) -> Frame {
        picture(160, 120, |x, y| {
            let base = if x as f32 + y as f32 * slant < 90.0 { dark } else { bright };
            let seed = x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ number.wrapping_mul(83_492_791);
            (u32::from(base) + (seed.wrapping_mul(2_654_435_761) >> 16) % noise - noise / 2) as u8
        })
    }

    /// How many cells change from frame to frame, and how many of those begin or stop being a line.
    fn changes(renderer: &mut Renderer, frames: &[Frame], look: &Look, steady: bool) -> (usize, usize) {
        let texts: Vec<String> = frames
            .iter()
            .map(|frame| {
                renderer.set_picture(frame);
                let grid = grid(40, 20);
                if steady {
                    renderer.draw_next(look, grid)
                } else {
                    renderer.draw(look, grid)
                };
                renderer.text()
            })
            .collect();
        let line = |c| "|/-\\_".contains(c);
        let cells = |w: &[String]| w[0].chars().zip(w[1].chars()).collect::<Vec<_>>();
        let pairs: Vec<_> = texts.windows(2).flat_map(cells).collect();
        (pairs.iter().filter(|(a, b)| a != b).count(), pairs.iter().filter(|&&(a, b)| line(a) != line(b)).count())
    }

    #[test]
    fn a_noisy_still_scene_is_steady_with_draw_next() {
        let mut renderer = renderer(" .:-=+*#%@|/\\_");
        let frames: Vec<_> = (0..8).map(|n| noisy(n, (100, 130, 12, 0.5))).collect();
        for style in [Style::Shading, Style::Shape, Style::Edges] {
            let plain = changes(&mut renderer, &frames, &look(style), false).0;
            let steady = changes(&mut renderer, &frames, &look(style), true).0;
            assert!(plain > 500 && steady < plain / 20, "{style:?}: {plain} -> {steady}");
        }
        // Noise strong enough to make and unmake lines.
        let frames: Vec<_> = (0..8).map(|n| noisy(n, (80, 150, 40, 0.3))).collect();
        let plain = changes(&mut renderer, &frames, &look(Style::Edges), false).1;
        let steady = changes(&mut renderer, &frames, &look(Style::Edges), true).1;
        assert!(plain > 10 && steady < plain / 2, "lines: {plain} -> {steady}");
    }

    #[test]
    fn dithering_dots_blocks_and_palettes_are_steady_with_draw_next() {
        let mut renderer = renderer(" ");
        let fonts = Fonts::load();
        let frames: Vec<_> = (0..8).map(|n| noisy(n, (100, 130, 12, 0.5))).collect();
        for style in [Style::Shading, Style::Shape, Style::Dots, Style::Blocks] {
            let look = Look { ink: crate::palettes::PALETTES[5].ink(), dithering: 0.8, ..look(style) };
            renderer.set_atlas(&fonts.atlas(&look, (4, 8)).unwrap());
            let [plain, steady] = [false, true].map(|steady| {
                let cells = frames.iter().map(|frame| {
                    renderer.set_picture(frame);
                    if steady {
                        renderer.draw_next(&look, grid(40, 20))
                    } else {
                        renderer.draw(&look, grid(40, 20))
                    };
                    renderer.download(&renderer.cells)
                });
                let cells: Vec<_> = cells.collect();
                let changed = |w: &[Vec<u8>]| w[0].chunks(4).zip(w[1].chunks(4)).filter(|(a, b)| a != b).count();
                cells.windows(2).map(changed).sum::<usize>()
            });
            assert!(plain > 50 && steady < plain / 10, "{style:?}: {plain} -> {steady}");
        }
    }

    #[test]
    fn a_dot_of_the_picture_is_that_dot_of_braille() {
        let mut renderer = renderer(" ");
        let look = look(Style::Dots);
        renderer.set_atlas(&Fonts::load().atlas(&look, (6, 12)).unwrap());
        // As Unicode has them.
        for (x, y, bit) in [(0, 0, 0), (0, 1, 1), (0, 2, 2), (1, 0, 3), (1, 1, 4), (1, 2, 5), (0, 3, 6), (1, 3, 7)] {
            renderer.set_picture(&picture(2, 4, |px, py| if (px, py) == (x, y) { 255 } else { 0 }));
            renderer.draw(&look, Grid { cell_width: 6, cell_height: 12, ..grid(1, 1) });
            assert_eq!(renderer.text(), char::from_u32(0x2800 + (1 << bit)).unwrap().to_string());
            let drawn = renderer.read();
            for (px, py) in (0..2).flat_map(|px| (0..4).map(move |py| (px, py))) {
                let middle = drawn.rgba[(((py * 3 + 1) * 6 + px * 3 + 1) * 4) as usize];
                assert_eq!(middle, if (px, py) == (x, y) { 255 } else { 0 }, "{px} {py} of {bit}");
            }
        }
        renderer.set_picture(&picture(2, 4, |_, _| 0));
        renderer.draw(&look, grid(1, 1));
        assert_eq!(renderer.text(), "\u{2800}");
    }

    #[test]
    fn any_list_of_colours_draws() {
        let mut renderer = renderer(" .:@");
        renderer.set_picture(&picture(40, 20, |x, _| (x * 6) as u8));
        let mut drawn = |ink| {
            renderer.draw(&Look { ink, ..look(Style::Shading) }, grid(20, 5));
            renderer.read()
        };
        let picture = drawn(Ink::Picture);
        for ink in [Ink::Scale, Ink::Nearest] {
            assert!(drawn(ink(Vec::new())) == picture);
            assert!(drawn(ink(vec![[200, 0, 0]])).rgba.as_chunks::<4>().0.iter().all(|p| p[1] == 0));
            let many: Vec<_> = (0..40).map(|i| [i * 6, 0, 0]).collect();
            assert!(drawn(ink(many.clone())) == drawn(ink(many[..MOST_COLOURS].to_vec())));
        }
    }

    #[test]
    fn a_cut_is_followed_at_once() {
        for style in [Style::Shading, Style::Shape, Style::Edges] {
            let (mut renderer, mut fresh) = (renderer(" .:-=+*#%@|/\\_"), renderer(" .:-=+*#%@|/\\_"));
            // Large enough that the cells come from the smaller copies of the picture, which are reused.
            let large = |bright: u8| picture(640, 480, |x, y| if x + y / 2 < 360 { bright / 2 } else { bright });
            renderer.set_picture(&large(0));
            renderer.draw_next(&look(style), grid(20, 10));
            renderer.set_picture(&large(240));
            renderer.draw_next(&look(style), grid(20, 10));
            fresh.set_picture(&large(240));
            fresh.draw(&look(style), grid(20, 10));
            assert!(renderer.read() == fresh.read(), "{style:?}");
        }
    }

    #[test]
    fn another_grid_atlas_or_look_leaves_no_cells_to_keep() {
        let characters = " .:-=+*#%@|/\\_";
        let mut renderer = renderer(characters);
        let (first, second) = (noisy(0, (100, 130, 12, 0.5)), noisy(1, (100, 130, 12, 0.5)));
        let (look, grid_of_it) = (look(Style::Shading), grid(40, 20));
        renderer.set_picture(&second);
        renderer.draw(&look, grid_of_it);
        let plain = renderer.text();
        for between in ["nothing", "grid", "atlas", "look"] {
            renderer.set_picture(&first);
            renderer.draw(&look, grid_of_it);
            match between {
                "grid" => drop(renderer.draw_next(&look, grid(20, 10))),
                "atlas" => renderer.set_atlas(&blocks(characters)),
                "look" => drop(renderer.draw_next(&Look { exposure: 1.0, ..look.clone() }, grid_of_it)),
                _ => {}
            }
            renderer.set_picture(&second);
            renderer.draw_next(&look, grid_of_it);
            assert_eq!(renderer.text() == plain, between != "nothing", "{between}");
        }
    }

    #[test]
    fn the_transparent_drawing_over_its_ground_is_the_drawing() {
        let mut renderer = renderer(" ");
        let colours = |x: u32, y: u32| [(x * 6) as u8, (y * 8) as u8, 255 - (x * 4) as u8, 255];
        let rgba = (0..40 * 30).flat_map(|i| colours(i % 40, i / 40)).collect();
        renderer.set_picture(&Frame { width: 40, height: 30, rgba });
        let fonts = Fonts::load();
        let grid = Grid::new((40, 30), 20, 2.0, 240);
        let looks = [Style::Shape, Style::Dots, Style::Blocks].into_iter().flat_map(|style| {
            [
                (style, Ink::Picture, [12, 11, 10]),
                (style, Ink::Picture, [240, 235, 220]),
                (style, Ink::One([250, 180, 20]), [20, 40, 90]),
            ]
        });
        for (style, ink, ground) in looks {
            let look = Look { style, ink: ink.clone(), ground, ..Look::default() };
            renderer.set_atlas(&fonts.atlas(&look, (grid.cell_width, grid.cell_height)).unwrap());
            renderer.draw(&look, grid);
            let (drawn, clear) = (renderer.read(), renderer.read_transparent());
            assert_eq!((clear.width, clear.height), (drawn.width, drawn.height));
            let (mut empty, mut soft, mut full) = (0, 0, 0);
            for (over, under) in clear.rgba.as_chunks::<4>().0.iter().zip(drawn.rgba.as_chunks::<4>().0) {
                let alpha = f32::from(over[3]) / 255.0;
                for channel in 0..3 {
                    let seen = f32::from(over[channel]) * alpha + f32::from(ground[channel]) * (1.0 - alpha);
                    assert!((seen - f32::from(under[channel])).abs() <= 1.6, "{over:?} over {ground:?}: {under:?}");
                }
                match over[3] {
                    0 => empty += 1,
                    255 => full += 1,
                    _ => soft += 1,
                }
                if let (Ink::One(colour), 255) = (&ink, over[3]) {
                    assert!((0..3).all(|i| over[i].abs_diff(colour[i]) <= 1), "{over:?}");
                }
            }
            // Blocks may fill every cell.
            let gaps = empty > 0 || style == Style::Blocks;
            assert!(gaps && soft > 0 && full > 0, "{style:?}: {empty} {soft} {full}");
        }
    }

    #[test]
    fn the_page_has_a_line_for_each_row() {
        let mut renderer = renderer(" <");
        renderer.set_picture(&picture(8, 8, |_, _| 255));
        let look = look(Style::Shading);
        renderer.draw(&look, grid(4, 3));
        let page = renderer.html(&look, grid(4, 3));
        let pre = &page[page.find("<pre>").unwrap()..page.find("</pre>").unwrap()];
        assert_eq!((pre.lines().count(), pre.matches("&lt;").count()), (3, 12), "{page}");
    }
    #[test]
    fn any_size_of_picture_draws() {
        let mut renderer = renderer(" /@");
        for (width, height) in [(1, 1), (1, 8192), (8192, 1), (3, 5)] {
            renderer.set_picture(&picture(width, height, |_, _| 255));
            for style in [Style::Shading, Style::Shape, Style::Edges] {
                let grid = Grid::new((width, height), 40, 2.0, 160);
                let drawing = renderer.draw(&look(style), grid);
                assert_eq!(drawing.width(), 160);
                assert!(renderer.text().starts_with("@@@@"));
            }
            assert_eq!(renderer.original(&look(Style::Shape), (7, 9)).height(), 9);
        }
    }
}
