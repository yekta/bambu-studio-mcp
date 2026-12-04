//! The render thread: the UI submits frame requests and gets frames back
//! through a callback without ever waiting on the GPU.
//!
//! Requests are coalesced: while a frame renders, newer requests replace older
//! ones, so only the newest view is drawn. Picks and thumbnails are answered in
//! order after the pending frame.

use crate::camera::Camera;
use crate::gpu::RenderError;
use crate::renderer::{Frame, PickHit, Renderer, RendererOptions};
use crate::scene::Scene;
use std::sync::Arc;
use std::sync::mpsc;

/// One frame to draw.
#[derive(Clone, Debug)]
pub struct FrameRequest {
    /// What to draw.
    pub scene: Arc<Scene>,
    /// From where.
    pub camera: Camera,
    /// Frame width in pixels (logical width × scale).
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Pixels per logical point (2.0 on Retina).
    pub scale: f32,
    /// Echoed back with the frame.
    pub seq: u64,
}

type PickReply = mpsc::Sender<Result<Option<PickHit>, RenderError>>;
type RectReply = mpsc::Sender<Result<Vec<PickHit>, RenderError>>;
type PngReply = mpsc::Sender<Result<Vec<u8>, RenderError>>;

enum Msg {
    Render(FrameRequest),
    Pick(f64, f64, PickReply),
    PickRect([f64; 4], RectReply),
    Png(Arc<Scene>, Camera, u32, u32, PngReply),
    ClearCache,
}

/// A renderer on its own thread.
pub struct RenderWorker {
    tx: Option<mpsc::Sender<Msg>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RenderWorker {
    /// Start the thread; `on_frame(seq, result)` runs on it for every finished frame.
    pub fn spawn(options: RendererOptions, on_frame: impl Fn(u64, Result<Frame, RenderError>) + Send + 'static) -> Result<Self, RenderError> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("bambu-render".into())
            .spawn(move || {
                let mut r = match Renderer::with_options(options) {
                    Ok(r) => {
                        let _ = ready_tx.send(Ok(()));
                        r
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                while let Ok(first) = rx.recv() {
                    let mut batch = vec![first];
                    while let Ok(m) = rx.try_recv() {
                        batch.push(m);
                    }
                    // The newest frame request wins; everything else keeps its order after it.
                    let newest = batch.iter().rposition(|m| matches!(m, Msg::Render(_)));
                    let mut rest = vec![];
                    let mut frame = None;
                    for (i, m) in batch.into_iter().enumerate() {
                        match m {
                            Msg::Render(req) if Some(i) == newest => frame = Some(req),
                            Msg::Render(_) => {}
                            other => rest.push(other),
                        }
                    }
                    if let Some(req) = frame {
                        let res = r.render(&req.scene, &req.camera, req.width, req.height, req.scale);
                        on_frame(req.seq, res);
                    }
                    for m in rest {
                        match m {
                            Msg::Pick(x, y, reply) => {
                                let _ = reply.send(r.pick(x, y));
                            }
                            Msg::PickRect(rc, reply) => {
                                let _ = reply.send(r.pick_rect(rc[0], rc[1], rc[2], rc[3]));
                            }
                            Msg::Png(scene, cam, w, h, reply) => {
                                // A thumbnail must not become the frame picks refer to: render with a scratch renderer state.
                                let _ = reply.send(r.render_png(&scene, &cam, w, h));
                            }
                            Msg::ClearCache => r.clear_cache(),
                            Msg::Render(_) => {}
                        }
                    }
                }
            })
            .map_err(|e| RenderError::Device(e.to_string()))?;
        ready_rx.recv().map_err(|_| RenderError::Stopped)??;
        Ok(Self { tx: Some(tx), thread: Some(thread) })
    }

    fn send(&self, m: Msg) -> Result<(), RenderError> {
        self.tx.as_ref().ok_or(RenderError::Stopped)?.send(m).map_err(|_| RenderError::Stopped)
    }

    /// Queue a frame (never blocks).
    pub fn request(&self, req: FrameRequest) {
        let _ = self.send(Msg::Render(req));
    }

    /// Pick at a logical point of the last frame; the answer arrives on the receiver.
    pub fn pick(&self, x: f64, y: f64) -> mpsc::Receiver<Result<Option<PickHit>, RenderError>> {
        let (tx, rx) = mpsc::channel();
        if self.send(Msg::Pick(x, y, tx.clone())).is_err() {
            let _ = tx.send(Err(RenderError::Stopped));
        }
        rx
    }

    /// Box-select pick in logical coordinates (x0, y0, x1, y1).
    pub fn pick_rect(&self, rect: [f64; 4]) -> mpsc::Receiver<Result<Vec<PickHit>, RenderError>> {
        let (tx, rx) = mpsc::channel();
        if self.send(Msg::PickRect(rect, tx.clone())).is_err() {
            let _ = tx.send(Err(RenderError::Stopped));
        }
        rx
    }

    /// Render a PNG (thumbnail, MCP render_image) on the render thread.
    pub fn render_png(&self, scene: Arc<Scene>, camera: Camera, width: u32, height: u32) -> mpsc::Receiver<Result<Vec<u8>, RenderError>> {
        let (tx, rx) = mpsc::channel();
        if self.send(Msg::Png(scene, camera, width, height, tx.clone())).is_err() {
            let _ = tx.send(Err(RenderError::Stopped));
        }
        rx
    }

    /// Free cached GPU meshes and toolpaths.
    pub fn clear_cache(&self) {
        let _ = self.send(Msg::ClearCache);
    }
}

impl Drop for RenderWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
