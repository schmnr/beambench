//! Canvas2D rasterization for the isolated QuickJS renderer. The engine
//! receives opaque image handles, never arbitrary paths or a file loader.
use super::text;
use resvg::usvg;
use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Promise, Runtime, TypedArray};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};
use tiny_skia::{
    BlendMode, Color, ColorU8, FillRule, FilterQuality, GradientStop, LineCap, LineJoin,
    LinearGradient, Mask, Paint, Path, PathBuilder, Pattern, Pixmap, Point, RadialGradient, Rect,
    Shader, SpreadMode, Stroke, StrokeDash, Transform,
};

#[derive(Default)]
pub(super) struct Surfaces {
    buffers: Vec<Option<Pixmap>>,
    released: Rc<RefCell<Vec<usize>>>,
    pixels: u64,
    // Reuse the bed clip while drawing all the individual grid lines.
    mask: Option<(usize, Clip, Mask)>,
}

// A tiny JS function retains this token for the lifetime of a picture or
// canvas. Queue reclamation so GC never has to reborrow the drawing store.
struct Lease {
    id: usize,
    released: Rc<RefCell<Vec<usize>>>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.released.borrow_mut().push(self.id);
    }
}

fn set_pixels(target: &mut Pixmap, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() != target.data().len() {
        return Err("Incorrect RGBA image dimensions".into());
    }
    for (dst, p) in target.pixels_mut().iter_mut().zip(bytes.as_chunks::<4>().0) {
        *dst = ColorU8::from_rgba(p[0], p[1], p[2], p[3]).premultiply();
    }
    Ok(())
}

impl Surfaces {
    fn allocate(&mut self, w: u32, h: u32) -> Result<usize, String> {
        for id in self.released.borrow_mut().drain(..) {
            if let Some(image) = self.buffers.get_mut(id).and_then(Option::take) {
                self.pixels -= u64::from(image.width()) * u64::from(image.height());
            }
        }
        let area = u64::from(w) * u64::from(h);
        // Account for native buffers separately from the JS heap.
        if area > 128 * 1024 * 1024 - self.pixels {
            return Err("Canvas image buffers exceed available render memory".into());
        }
        let id = self.buffers.len();
        self.buffers
            .push(Some(Pixmap::new(w, h).ok_or("Invalid canvas dimensions")?));
        self.pixels += area;
        Ok(id)
    }

    pub(super) fn decode(&mut self, bytes: &[u8], svg: bool) -> Result<Value, String> {
        let id = if svg {
            let mut opts = usvg::Options {
                font_family: "Liberation Sans".into(),
                ..Default::default()
            };
            opts.image_href_resolver.resolve_string = Box::new(|_, _| None);
            let db = opts.fontdb_mut();
            db.load_font_data(text::FALLBACK.to_vec());
            db.set_sans_serif_family("Liberation Sans");
            db.set_serif_family("Liberation Sans");
            db.set_monospace_family("Liberation Sans");
            let tree = usvg::Tree::from_data(bytes, &opts).map_err(|e| e.to_string())?;
            let size = tree.size().to_int_size();
            let id = self.allocate(size.width(), size.height())?;
            resvg::render(
                &tree,
                Transform::identity(),
                &mut self.buffers[id].as_mut().unwrap().as_mut(),
            );
            id
        } else {
            let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some((128 * 1024 * 1024 - self.pixels) * 4);
            reader.limits(limits);
            use image::ImageDecoder;
            let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
            let (w, h) = decoder.dimensions();
            if u64::from(w) * u64::from(h) > 128 * 1024 * 1024 - self.pixels {
                return Err("Canvas image buffers exceed available render memory".into());
            }
            let orientation = decoder.orientation().map_err(|e| e.to_string())?;
            let mut src = image::DynamicImage::from_decoder(decoder)
                .map_err(|e| format!("Cannot decode canvas image. {e}"))?;
            src.apply_orientation(orientation);
            let src = src.into_rgba8();
            let id = self.allocate(src.width(), src.height())?;
            set_pixels(self.buffers[id].as_mut().unwrap(), &src)?;
            id
        };
        let image = self.buffers[id].as_ref().unwrap();
        Ok(json!({"id":id,"width":image.width(),"height":image.height()}))
    }

    fn draw(&mut self, id: usize, op: Command) -> Result<(), String> {
        let matrix = transform(op.matrix);
        let blend = match op.blend.as_str() {
            _ if op.clear => BlendMode::Clear,
            "source-in" => BlendMode::SourceIn,
            "multiply" => BlendMode::Multiply,
            "destination-in" => BlendMode::DestinationIn,
            "destination-out" => BlendMode::DestinationOut,
            _ => BlendMode::SourceOver,
        };
        let triangle = op.image.is_some()
            && op
                .clip
                .as_ref()
                .is_some_and(|c| c.outer.is_none() && !c.even && c.path.len() <= 10);
        let mask = if let Some(clip) = op.clip.as_ref().filter(|_| !triangle) {
            if self
                .mask
                .as_ref()
                .is_none_or(|(target, prev, _)| *target != id || prev != clip)
            {
                let dst = self
                    .buffers
                    .get(id)
                    .and_then(Option::as_ref)
                    .ok_or("Invalid canvas handle")?;
                let mut mask =
                    Mask::new(dst.width(), dst.height()).ok_or("Invalid clip dimensions")?;
                let mut layer = Some(clip);
                let mut first = true;
                while let Some(current) = layer {
                    let Some(shape) = path(&current.path) else {
                        return Ok(());
                    };
                    let rule = if current.even {
                        FillRule::EvenOdd
                    } else {
                        FillRule::Winding
                    };
                    if first {
                        mask.fill_path(&shape, rule, true, transform(current.matrix));
                    } else {
                        mask.intersect_path(&shape, rule, true, transform(current.matrix));
                    }
                    layer = current.outer.as_deref();
                    first = false;
                }
                self.mask = Some((id, clip.clone(), mask));
            }
            self.mask.as_ref().map(|(_, _, mask)| mask)
        } else {
            None
        };
        if let Some(src) = op.image {
            let [Some(dst), Some(source)] = self
                .buffers
                .get_disjoint_mut([id, src])
                .map_err(|_| "Invalid canvas image handle")?
            else {
                return Err("Expired canvas image handle".into());
            };
            // Invert straight RGB while keeping alpha and premultiplication.
            let mut inverted;
            let source = if op.invert {
                inverted = source.clone();
                for rgba in inverted.data_mut().as_chunks_mut::<4>().0 {
                    let alpha = rgba[3];
                    for channel in &mut rgba[..3] {
                        *channel = alpha.saturating_sub(*channel)
                    }
                }
                &inverted
            } else {
                &*source
            };
            let [x, y, w, h] = op.rect.ok_or("Missing image placement")?;
            let placement = matrix
                .pre_translate(x, y)
                .pre_scale(w / source.width() as f32, h / source.height() as f32);
            let filter = if op.smooth {
                FilterQuality::Bilinear
            } else {
                FilterQuality::Nearest
            };
            if let Some(clip) = op.clip.filter(|_| triangle) {
                // Camera correction paints the source through a mesh of
                // triangles. Shade just that triangle, without a full-size
                // temporary mask for every triangle in the mesh.
                if let Some(path) = path(&clip.path) {
                    let shader = Pattern::new(
                        source.as_ref(),
                        SpreadMode::Pad,
                        filter,
                        op.alpha,
                        placement,
                    );
                    let paint = Paint {
                        shader,
                        blend_mode: blend,
                        anti_alias: false,
                        ..Default::default()
                    };
                    if let Some(triangle) = path.transform(transform(clip.matrix)) {
                        dst.fill_path(
                            &triangle,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            } else {
                let paint = tiny_skia::PixmapPaint {
                    opacity: op.alpha,
                    blend_mode: blend,
                    quality: filter,
                };
                dst.draw_pixmap(0, 0, source.as_ref(), &paint, placement, mask);
            }
            return Ok(());
        }

        let dst = self
            .buffers
            .get_mut(id)
            .and_then(Option::as_mut)
            .ok_or("Invalid canvas handle")?;
        let shape = if let Some([x, y, w, h]) = op.rect {
            Rect::from_xywh(x.min(x + w), y.min(y + h), w.abs(), h.abs())
                .map(PathBuilder::from_rect)
        } else if let Some(label) = op.text {
            label.path()
        } else {
            path(&op.path)
        };
        let Some(shape) = shape else { return Ok(()) };
        let paint = Paint {
            shader: op.style.shader(op.alpha)?,
            blend_mode: blend,
            ..Default::default()
        };
        if let Some(line) = op.stroke {
            let stroke = Stroke {
                width: line.width,
                line_cap: match line.cap.as_str() {
                    "round" => LineCap::Round,
                    "square" => LineCap::Square,
                    _ => LineCap::Butt,
                },
                line_join: match line.join.as_str() {
                    "round" => LineJoin::Round,
                    "bevel" => LineJoin::Bevel,
                    _ => LineJoin::Miter,
                },
                dash: StrokeDash::new(line.dash, 0.),
                ..Default::default()
            };
            dst.stroke_path(&shape, &paint, &stroke, matrix, mask);
        } else {
            let rule = if op.evenodd {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            };
            dst.fill_path(&shape, &paint, rule, matrix, mask);
        }
        Ok(())
    }
}

fn transform([a, b, c, d, x, y]: [f32; 6]) -> Transform {
    Transform::from_row(a, b, c, d, x, y)
}

fn path(data: &[f32]) -> Option<Path> {
    let mut builder = PathBuilder::new();
    let mut values = data.iter().copied();
    while let Some(kind) = values.next() {
        match kind {
            0. => builder.move_to(values.next()?, values.next()?),
            1. => builder.line_to(values.next()?, values.next()?),
            2. => builder.quad_to(
                values.next()?,
                values.next()?,
                values.next()?,
                values.next()?,
            ),
            3. => builder.cubic_to(
                values.next()?,
                values.next()?,
                values.next()?,
                values.next()?,
                values.next()?,
                values.next()?,
            ),
            4. => builder.close(),
            _ => return None,
        }
    }
    builder.finish()
}

#[derive(Deserialize)]
struct Command {
    matrix: [f32; 6],
    alpha: f32,
    blend: String,
    #[serde(default)]
    invert: bool,
    style: Style,
    clip: Option<Clip>,
    rect: Option<[f32; 4]>,
    image: Option<usize>,
    text: Option<text::Label>,
    stroke: Option<Line>,
    #[serde(default)]
    path: Vec<f32>,
    #[serde(default)]
    clear: bool,
    #[serde(default)]
    smooth: bool,
    #[serde(default)]
    evenodd: bool,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Clip {
    outer: Option<Box<Clip>>,
    #[serde(default)]
    even: bool,
    matrix: [f32; 6],
    path: Vec<f32>,
}
#[derive(Deserialize)]
struct Line {
    width: f32,
    cap: String,
    join: String,
    dash: Vec<f32>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Style {
    Solid(String),
    Gradient {
        points: Vec<f32>,
        stops: Vec<(f32, String)>,
    },
}
impl Style {
    fn shader(self, alpha: f32) -> Result<Shader<'static>, String> {
        let color = |value: &str| {
            let c = value
                .parse::<svgtypes::Color>()
                .unwrap_or(svgtypes::Color::black());
            Color::from_rgba8(
                c.red,
                c.green,
                c.blue,
                (f32::from(c.alpha) * alpha).round() as u8,
            )
        };
        match self {
            Self::Solid(c) => Ok(Shader::SolidColor(color(&c))),
            Self::Gradient { points, stops } => {
                let stops = stops
                    .into_iter()
                    .map(|(at, c)| GradientStop::new(at, color(&c)))
                    .collect();
                match points[..] {
                    [a, b, c, d] => LinearGradient::new(
                        Point::from_xy(a, b),
                        Point::from_xy(c, d),
                        stops,
                        SpreadMode::Pad,
                        Transform::identity(),
                    ),
                    [a, b, 0., c, d, r] => RadialGradient::new(
                        Point::from_xy(a, b),
                        Point::from_xy(c, d),
                        r,
                        stops,
                        SpreadMode::Pad,
                        Transform::identity(),
                    ),
                    _ => None,
                }
                .ok_or_else(|| "Invalid canvas gradient".into())
            }
        }
    }
}

pub(crate) fn install_editor(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    install(ctx, &Rc::new(RefCell::new(Surfaces::default())))?;
    ctx.globals().set(
        "containsPoint",
        Function::new(
            ctx.clone(),
            |commands: Vec<f32>, x: f32, y: f32, width: f32, even: bool| {
                let Some(shape) = path(&commands) else {
                    return false;
                };
                let mut pixel = Pixmap::new(1, 1).unwrap();
                let paint = Paint {
                    anti_alias: false,
                    ..Default::default()
                };
                let transform = Transform::from_translate(0.5 - x, 0.5 - y);
                if width > 0.0 {
                    pixel.stroke_path(
                        &shape,
                        &paint,
                        &Stroke {
                            width,
                            ..Default::default()
                        },
                        transform,
                        None,
                    )
                } else {
                    pixel.fill_path(
                        &shape,
                        &paint,
                        if even {
                            FillRule::EvenOdd
                        } else {
                            FillRule::Winding
                        },
                        transform,
                        None,
                    )
                }
                pixel.data()[3] > 0
            },
        )?,
    )
}

fn install<'js>(ctx: &Ctx<'js>, surfaces: &Rc<RefCell<Surfaces>>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    let released = surfaces.borrow().released.clone();
    globals.set(
        "retainSurface",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: usize| {
            let lease = Lease {
                id,
                released: released.clone(),
            };
            Function::new(ctx, move || {
                let _keep_alive = &lease;
                id
            })
        })?,
    )?;
    let store = surfaces.clone();
    globals.set(
        "allocate",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, w: u32, h: u32| {
            store
                .borrow_mut()
                .allocate(w, h)
                .map_err(|e| Exception::throw_message(&ctx, &e))
        })?,
    )?;
    let store = surfaces.clone();
    globals.set(
        "draw",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: usize, json: String| {
                let command = serde_json::from_str(&json).map_err(|e| {
                    Exception::throw_message(&ctx, &format!("Invalid canvas command. {e}"))
                })?;
                store
                    .borrow_mut()
                    .draw(id, command)
                    .map_err(|e| Exception::throw_message(&ctx, &e))
            },
        )?,
    )?;
    let store = surfaces.clone();
    globals.set(
        "pixels",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: usize| {
            let data = store.borrow();
            let image = data
                .buffers
                .get(id)
                .and_then(Option::as_ref)
                .ok_or_else(|| Exception::throw_message(&ctx, "Invalid image handle"))?;
            let mut bytes = Vec::with_capacity(image.data().len());
            for p in image.pixels() {
                let c = p.demultiply();
                bytes.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
            }
            TypedArray::new(ctx, bytes)
        })?,
    )?;
    let store = surfaces.clone();
    globals.set(
        "replacePixels",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: usize, data: TypedArray<'js, u8>| {
                let mut store = store.borrow_mut();
                let target = store
                    .buffers
                    .get_mut(id)
                    .and_then(Option::as_mut)
                    .ok_or_else(|| Exception::throw_message(&ctx, "Invalid image handle"))?;
                // SAFETY: set_pixels only reads the borrowed slice and writes a
                // native pixmap. No re-entry into JS until the borrow ends.
                let result = {
                    let bytes =
                        unsafe { data.as_bytes() }.ok_or(rquickjs::Error::UnrelatedRuntime)?;
                    set_pixels(target, bytes)
                };
                result.map_err(|e| Exception::throw_message(&ctx, &e))
            },
        )?,
    )?;
    globals.set("textWidth", Function::new(ctx.clone(), text::width)?)?;
    Ok(())
}

// The desktop fallback path parser accepts absolute M/L/Q/C/Z commands.
// Expand SVG shorthand and arcs on the snapshot only, never in the project.
fn expand_path(data: &str) -> Option<String> {
    use std::fmt::Write;
    use svgtypes::SimplePathSegment::*;
    let mut path = String::with_capacity(data.len());
    for part in svgtypes::SimplifyingPathParser::from(data) {
        match part.ok()? {
            MoveTo { x, y } => write!(path, "M{x} {y}"),
            LineTo { x, y } => write!(path, "L{x} {y}"),
            CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => write!(path, "C{x1} {y1} {x2} {y2} {x} {y}"),
            Quadratic { x1, y1, x, y } => write!(path, "Q{x1} {y1} {x} {y}"),
            ClosePath => path.write_char('Z'),
        }
        .ok()?;
    }
    Some(path)
}

pub(crate) fn expand_paths(scene: &mut Value) {
    if let Some(objects) = scene["objects"].as_array_mut() {
        for object in objects {
            for key in ["path_data", "resolved_path_data"] {
                if let Some(Value::String(path)) = object["data"].get_mut(key)
                    && let Some(expanded) = expand_path(path)
                {
                    *path = expanded;
                }
            }
        }
    }
}
pub(super) fn paint(surfaces: Surfaces, mut scene: Value) -> Result<Vec<u8>, String> {
    expand_paths(&mut scene);
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(384 * 1024 * 1024);
    let started = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        started.elapsed() >= Duration::from_secs(25)
    })));
    let vm = Context::full(&runtime).map_err(|e| e.to_string())?;
    let surfaces = Rc::new(RefCell::new(surfaces));
    let id: usize = vm.with(|ctx| {
        let run = || -> rquickjs::Result<usize> {
            install(&ctx, &surfaces)?;
            ctx.eval::<(), _>(include_str!(concat!(env!("OUT_DIR"), "/canvas.js")))?;
            let render: Function = ctx.globals().get("renderScene")?;
            let promise: Promise = render.call((scene.to_string(),))?;
            promise.finish()
        };
        run()
            .catch(&ctx)
            .map_err(|e| format!("Could not render canvas. {e}"))
    })?;
    let mut surfaces = surfaces.borrow_mut();
    let canvas = surfaces
        .buffers
        .get_mut(id)
        .and_then(Option::take)
        .ok_or("Missing canvas image")?;
    if scene["width"] != canvas.width() || scene["height"] != canvas.height() {
        return Err("Incomplete canvas render".into());
    }
    surfaces.buffers.clear();
    canvas.encode_png().map_err(|e| e.to_string())
}
