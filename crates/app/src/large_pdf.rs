//! Load the document once from the selected host. Only the requested page is rasterized.
//! A burst of page changes queues at most one more render and never displays an old page.
use super::*;
use crate::i18n::t;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;

pub(super) struct Document {
    pdf: Arc<Pdf>,
    pub(super) page: usize,
    pub(super) count: usize,
    rendering: bool,
}

fn read_pdf(host: &dyn Host, path: &str) -> Result<(Document, u64), String> {
    let check = |size| {
        if size > crate::image_size::MAX_BYTES { Err(t("PDF exceeds 20 MB.").to_owned()) } else { Ok(()) }
    };
    check(host.stat(path).map_err(|e| e.to_string())?.size)?;
    let (bytes, _) = host.read(path).map_err(|e| e.to_string())?;
    let size = bytes.len() as u64;
    check(size)?;
    let pdf = Pdf::new(bytes).map_err(|err| match err {
        LoadPdfError::Decryption(_) => t("This PDF is encrypted and cannot be previewed."),
        LoadPdfError::Invalid => t("Could not read this PDF."),
    })?;
    let count = pdf.pages().len();
    if count == 0 {
        return Err(t("This PDF has no pages.").to_owned());
    }
    Ok((Document { pdf: Arc::new(pdf), page: 0, count, rendering: false }, size))
}

pub(in crate::large) fn spawn_pdf(host: Arc<dyn Host>, path: String, cx: &mut Context<LargeFileView>) {
    let task = cx.background_executor().spawn(async move {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_pdf(host.as_ref(), &path)))
            .unwrap_or_else(|_| Err(t("Could not read this PDF.").to_owned()))
    });
    cx.spawn(async move |this, cx| {
        let result = task.await;
        this.update(cx, |view, cx| {
            match result {
                Ok((doc, bytes)) => {
                    view.size = bytes;
                    view.pic.pdf = Some(doc);
                    view.draw_pdf_page(cx);
                }
                Err(message) => view.error = Some(message.into()),
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

// Two samples per CSS pixel at 100% zoom, capped before the renderer allocates a bitmap.
fn render_page(pdf: &Pdf, page: usize, bytes: u64) -> Option<Loaded> {
    let page = pdf.pages().get(page)?;
    let (w, h) = page.render_dimensions();
    if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
        return None;
    }
    let scale = (8_f32 / 3.).min(3072. / w.max(h));
    if w * scale < 1. || h * scale < 1. {
        return None;
    }
    let pixmap = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &hayro::PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
    );
    let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    // The page is opaque white behind the artwork. GPUI expects BGRA.
    let mut data = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::AlphaPremultiplied);
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frame = image::Frame::new(image::RgbaImage::from_raw(width, height, data)?);
    Some(Loaded {
        source: None,
        picture: Arc::new(RenderImage::new([frame])),
        still: None,
        size: (width as f32 / 2., height as f32 / 2.),
        bytes,
        motion: Motion::Still,
    })
}

impl LargeFileView {
    pub(super) fn change_pdf_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(doc) = &mut self.pic.pdf else { return };
        let page = doc.page.saturating_add_signed(delta).min(doc.count - 1);
        if page == doc.page {
            return;
        }
        doc.page = page;
        self.pic.loaded = None;
        self.pic.drag = None;
        self.pic.view.pan = (0., 0.);
        self.error = None;
        if !doc.rendering {
            self.draw_pdf_page(cx);
        }
        cx.notify();
    }

    fn draw_pdf_page(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &mut self.pic.pdf else { return };
        doc.rendering = true;
        let (pdf, page, bytes) = (doc.pdf.clone(), doc.page, self.size);
        let task = cx
            .background_executor()
            .spawn(async move { std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| render_page(&pdf, page, bytes))).ok().flatten() });
        cx.spawn(async move |this, cx| {
            let loaded = task.await;
            this.update(cx, |view, cx| {
                let Some(doc) = &mut view.pic.pdf else { return };
                doc.rendering = false;
                if doc.page != page {
                    view.draw_pdf_page(cx);
                    return;
                }
                if loaded.is_none() {
                    view.error = Some(t("Could not display this PDF page.").into());
                }
                view.pic.loaded = loaded;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
