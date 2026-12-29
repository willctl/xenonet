use crate::{
    mesh,
    window::{doc, el, listen, win},
};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{HtmlCanvasElement, MouseEvent};
use wgpu::{util::DeviceExt, *};

pub async fn mount() -> Option<()> {
    let canvas = el("stone").dyn_into::<HtmlCanvasElement>().ok()?;
    let instance = util::new_instance_with_webgpu_detection(&InstanceDescriptor { backends: Backends::BROWSER_WEBGPU | Backends::GL, ..Default::default() }).await;
    let surface = instance.create_surface(SurfaceTarget::Canvas(canvas.clone())).ok()?;
    let adapter =
        instance.request_adapter(&RequestAdapterOptions { compatible_surface: Some(&surface), power_preference: PowerPreference::LowPower, ..Default::default() }).await.ok()?;
    let (device, queue) =
        adapter.request_device(&DeviceDescriptor { required_limits: Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()), ..Default::default() }).await.ok()?;
    let mut cfg = surface.get_default_config(&adapter, 256, 256)?;
    if let Some(format) = surface.get_capabilities(&adapter).formats.into_iter().find(|f| !f.is_srgb()) {
        cfg.format = format;
    }
    // The browser backend accepts premultiplied alpha even when only opaque
    // is advertised. WebGL uses its own canvas alpha configuration.
    if adapter.get_info().backend == Backend::BrowserWebGpu {
        cfg.alpha_mode = CompositeAlphaMode::PreMultiplied;
    }
    surface.configure(&device, &cfg);
    let shader = device.create_shader_module(include_wgsl!("stone.wgsl"));
    let vertices = mesh::stone();
    let mesh = device.create_buffer_init(&util::BufferInitDescriptor { label: Some("Split stone"), contents: bytemuck::cast_slice(&vertices), usage: BufferUsages::VERTEX });
    let motion = device.create_buffer(&BufferDescriptor { label: None, size: 16, usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST, mapped_at_creation: false });
    // Allocate the larger targets only while the inspector is open.
    let targets = |device: &Device, side, format| {
        device
            .create_texture(&TextureDescriptor {
                label: None,
                size: Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 4,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };
    let mut depth = targets(&device, cfg.width, TextureFormat::Depth24Plus);
    let mut color = targets(&device, cfg.width, cfg.format);
    let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[VertexBufferLayout {
                array_stride: 40,
                step_mode: VertexStepMode::Vertex,
                attributes: &vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x3,3=>Float32],
            }],
        },
        fragment: Some(FragmentState { module: &shader, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(cfg.format.into())] }),
        primitive: Default::default(),
        depth_stencil: Some(DepthStencilState {
            format: TextureFormat::Depth24Plus,
            depth_write_enabled: true,
            depth_compare: CompareFunction::Less,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: MultisampleState { count: 4, ..Default::default() },
        multiview: None,
        cache: None,
    });
    let group = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[BindGroupEntry { binding: 0, resource: motion.as_entire_binding() }],
    });
    let target = Rc::new(Cell::new([0f32; 3]));
    let t = target.clone();
    listen(&el("mineral"), "mousemove", move |e| {
        if let Some(m) = e.dyn_ref::<MouseEvent>() {
            let b = el("mineral").get_bounding_client_rect();
            t.set([((m.client_x() as f64 - b.left()) / b.width() - 0.5) as f32 * 0.7, ((m.client_y() as f64 - b.top()) / b.height() - 0.5) as f32 * 0.6, 1.]);
        }
    });
    let t = target.clone();
    listen(&el("mineral"), "mouseleave", move |_| t.set([0.; 3]));
    let mut state = [0f32; 4];
    let reduce = win().match_media("(prefers-reduced-motion: reduce)").ok().flatten()?;
    let backend = if adapter.get_info().backend == Backend::Gl { "WebGL2" } else { "WebGPU" };
    let mut shown = false;
    let mut last = 0.;
    let draw = Closure::<dyn FnMut()>::new(move || {
        if doc().hidden() {
            return;
        }
        let side = if el("observatory").has_attribute("open") { 512 } else { 256 };
        if cfg.width != side {
            cfg.width = side;
            cfg.height = side;
            canvas.set_width(side);
            canvas.set_height(side);
            surface.configure(&device, &cfg);
            depth = targets(&device, side, TextureFormat::Depth24Plus);
            color = targets(&device, side, cfg.format);
            shown = false;
        }
        let still = reduce.matches() || el("brand").has_attribute("data-still");
        if still && shown && state[0] == 0. {
            return;
        }
        let now = js_sys::Date::now();
        let delta = ((now - last) * 0.001f64).min(0.1) as f32;
        last = now;
        if still {
            state = [0.; 4]
        } else {
            state[0] += delta;
            for (k, v) in target.get().iter().enumerate() {
                state[k + 1] += (*v - state[k + 1]) * 0.21;
            }
        }
        let output = match surface.get_current_texture() {
            Ok(v) => v,
            Err(SurfaceError::Lost | SurfaceError::Outdated) => {
                surface.configure(&device, &cfg);
                return;
            }
            Err(_) => {
                let _ = canvas.remove_attribute("data-renderer");
                el("engine").set_text_content(Some("SVG"));
                shown = false;
                return;
            }
        };
        queue.write_buffer(&motion, 0, bytemuck::cast_slice(&state));
        let view = output.texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &color,
                    depth_slice: None,
                    resolve_target: Some(&view),
                    ops: Operations { load: LoadOp::Clear(Color::TRANSPARENT), store: StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(Operations { load: LoadOp::Clear(1.), store: StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_vertex_buffer(0, mesh.slice(..));
            pass.draw(0..(vertices.len() / 10) as u32, 0..1);
        }
        queue.submit([encoder.finish()]);
        output.present();
        if !shown {
            let _ = canvas.set_attribute("data-renderer", backend);
            el("engine").set_text_content(Some(backend));
            shown = true;
        }
    });
    win().set_interval_with_callback_and_timeout_and_arguments_0(draw.as_ref().unchecked_ref(), 40).ok()?;
    draw.forget();
    Some(())
}
