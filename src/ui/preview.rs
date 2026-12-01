use std::{
    sync::{Arc, Mutex, OnceLock, Weak, mpsc},
    thread,
};

use eframe::egui::{ColorImage, Context, ViewportId};
use image::RgbaImage;

pub(super) struct Preview(Arc<Request>);

struct Request {
    image: Arc<RgbaImage>,
    output: Mutex<Option<ColorImage>>,
}

struct Job {
    request: Weak<Request>,
    ctx: Context,
    viewport: ViewportId,
    bounds: [u32; 2],
}

impl Preview {
    pub(super) fn start(
        ctx: &Context,
        viewport: ViewportId,
        image: Arc<RgbaImage>,
        bounds: [u32; 2],
    ) -> Option<Self> {
        if image.width() == 0 || image.height() == 0 {
            return None;
        }
        let request = Arc::new(Request {
            image,
            output: Mutex::new(None),
        });
        static WORKER: OnceLock<Option<mpsc::Sender<Job>>> = OnceLock::new();
        let sender = WORKER
            .get_or_init(|| {
                let (sender, receiver) = mpsc::channel::<Job>();
                thread::Builder::new()
                    .name("image-preview".into())
                    .spawn(move || receiver.into_iter().for_each(Job::render))
                    .ok()
                    .map(|_| sender)
            })
            .as_ref()?;
        sender
            .send(Job {
                request: Arc::downgrade(&request),
                ctx: ctx.clone(),
                viewport,
                bounds,
            })
            .ok()?;
        Some(Self(request))
    }

    pub(super) fn take_ready(&mut self) -> Option<ColorImage> {
        self.0.output.lock().unwrap().take()
    }
}

impl Job {
    fn render(self) {
        // The preview owner drops the request when replaced or closed. Queued jobs hold
        // only a weak reference, so cancelled work does not retain the source pixels.
        let Some(image) = self.request.upgrade().map(|request| request.image.clone()) else {
            return;
        };
        let scale = (self.bounds[0] as f64 / image.width() as f64)
            .min(self.bounds[1] as f64 / image.height() as f64)
            .min(1.0);
        let resized;
        let image = if scale < 1.0 {
            let width = (image.width() as f64 * scale).round().max(1.0) as u32;
            let height = (image.height() as f64 * scale).round().max(1.0) as u32;
            resized = image::imageops::thumbnail(&*image, width, height);
            &resized
        } else {
            &image
        };
        let output = ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        );
        if let Some(request) = self.request.upgrade() {
            *request.output.lock().unwrap() = Some(output);
            self.ctx.request_repaint_of(self.viewport);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use std::time::{Duration, Instant};

    #[test]
    fn rapid_replacements_upload_only_the_current_large_preview() {
        let ctx = Context::default();
        let viewport = ViewportId::from_hash_of("preview-test");
        for index in 0..8 {
            let image = Arc::new(RgbaImage::from_pixel(2400, 1300, Rgba([index, 0, 0, 255])));
            drop(Preview::start(&ctx, viewport, image, [46, 28]).unwrap());
        }
        let current = Arc::new(RgbaImage::from_pixel(4000, 3000, Rgba([0, 170, 40, 255])));
        let mut preview = Preview::start(&ctx, viewport, current, [2048, 2048]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let ready = loop {
            if let Some(image) = preview.take_ready() {
                break image;
            }
            assert!(Instant::now() < deadline, "preview worker did not finish");
            thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(ready.size, [2048, 1536]);
        assert_eq!(ready.pixels[0].to_array(), [0, 170, 40, 255]);
        assert!(preview.take_ready().is_none());
    }
}
