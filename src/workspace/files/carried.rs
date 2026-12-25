//! What is seen beside the pointer while files are dragged. Windows shows their
//! card over every program. Over this window own words tell what a release does.
use super::{drag::work_area, overlay::Layer};
use crate::{
    clipboard::hush_drop,
    surface::Surface,
    workspace::chrome::{self, Beside, FileOverlay},
};
use new_win::start::menu::pixels;
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, POINT, POINTL, RECT, SIZE},
        Graphics::Gdi::DeleteObject,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject},
            Ole::{DROPEFFECT, DROPEFFECT_NONE},
        },
        UI::Shell::{CLSID_DragDropHelper, IDragSourceHelper, IDropTargetHelper, SHDRAGIMAGE},
    },
    core::Result,
};

/// The files that were taken in this window.
pub(super) struct Own {
    pub(super) paths: Vec<PathBuf>,
    /// The sign, the name and a note.
    pub(super) text: String,
    pub(super) beside: Beside,
}

/// The card for other programs. Without it Windows shows its own picture.
pub(super) fn attach(data: &IDataObject, own: &Own, dpi: u32) -> Result<()> {
    let (w, h) = chrome::card_size(dpi);
    let area = RECT {
        right: w,
        bottom: h,
        ..Default::default()
    };
    let card = Surface::lifted((w, h), |dc| {
        chrome::file_overlay(dc, area, dpi, FileOverlay::Files(&own.text, &own.beside));
    });
    let Some(card) = card else { return Ok(()) };
    unsafe {
        let class = &CLSID_DragDropHelper;
        let helper: IDragSourceHelper = CoCreateInstance(class, None, CLSCTX_INPROC_SERVER)?;
        let image = SHDRAGIMAGE {
            sizeDragImage: SIZE { cx: w, cy: h },
            // Above the pointer, so that the row below it can be read.
            ptOffset: POINT { x: w / 2, y: h + 3 },
            hbmpDragImage: card.into_bitmap(),
            crColorKey: COLORREF(u32::MAX),
        };
        helper
            .InitializeFromBitmap(&image, data)
            .inspect_err(|_| _ = DeleteObject(image.hbmpDragImage.into()))
    }
}

/// The card above the pointer and the words below it. At the upper edge of the
/// display both are below, at the lower edge the words are above the card.
fn places(at: POINT, work: RECT, tip: (i32, i32), dpi: u32) -> (RECT, RECT) {
    let p = |v| pixels(v, dpi);
    let put = |(w, h): (i32, i32), x: i32, top| {
        let left = x.min(work.right - w).max(work.left);
        RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        }
    };
    let card = chrome::card_size(dpi);
    let above = at.y - p(3) - card.1;
    let top = if above >= work.top {
        above
    } else {
        at.y + p(20)
    };
    let card = put(card, at.x - card.0 / 2, top);
    let below = (at.y + p(20)).max(if top == above { 0 } else { card.bottom + p(6) });
    let top = if below + tip.1 <= work.bottom {
        below
    } else {
        card.top - p(6) - tip.1
    };
    (card, put(tip, at.x + p(14), top))
}

#[derive(Default)]
pub(super) struct Carried {
    helper: Option<IDropTargetHelper>,
    /// While the picture belongs to Windows.
    data: Option<IDataObject>,
    card: Option<Layer>,
    tip: Option<(String, Layer)>,
}

impl Carried {
    /// The card that Windows shows lets half of the light through, so over this
    /// window the own files have their own card. Without the helper everything
    /// works, only no picture is seen.
    pub(super) fn enter(&mut self, owner: HWND, data: &IDataObject, own: Option<&Own>, at: POINTL) {
        if let Some(own) = own {
            let card = Layer::new(owner, FileOverlay::Files(&own.text, &own.beside));
            self.card = card.ok().map(Layer::untouchable);
            return;
        }
        if self.helper.is_none() {
            let class = &CLSID_DragDropHelper;
            self.helper = unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) }.ok();
        }
        if let Some(helper) = &self.helper {
            let _ = hush_drop(data, true);
            let at = POINT { x: at.x, y: at.y };
            let _ = unsafe { helper.DragEnter(owner, data, &at, DROPEFFECT_NONE) };
            self.data = Some(data.clone());
        }
    }

    pub(super) fn over(&mut self, owner: HWND, at: POINTL, words: Option<String>) {
        let at = POINT { x: at.x, y: at.y };
        let Some(work) = work_area(at) else { return };
        let dpi = crate::theme::dpi(owner);
        let size = words.as_ref().map(|words| chrome::name_size(words, dpi));
        let (card, tip) = places(at, work, size.unwrap_or_default(), dpi);
        if let Some(layer) = &mut self.card {
            let _ = layer.place(card, pixels(20, dpi));
        }
        match (words, &mut self.tip) {
            (None, _) => self.tip = None,
            (Some(words), Some((old, layer))) if *old != words => {
                layer.say(&words);
                *old = words;
            }
            (Some(_), Some(_)) => {}
            (Some(words), None) => {
                let layer = Layer::new(owner, FileOverlay::Name(&words));
                self.tip = layer.ok().map(|layer| (words, layer.untouchable()));
            }
        }
        if let Some((_, layer)) = &mut self.tip {
            let _ = layer.place(tip, pixels(16, dpi));
        }
    }

    /// What the picture of Windows shows by itself.
    pub(super) fn allow(&self, at: POINTL, effect: DROPEFFECT) {
        if let (Some(helper), Some(_)) = (&self.helper, &self.data) {
            let at = POINT { x: at.x, y: at.y };
            let _ = unsafe { helper.DragOver(&at, effect) };
        }
    }

    /// `dropped` has the place and the effect of a release here.
    pub(super) fn end(&mut self, dropped: Option<(POINTL, DROPEFFECT)>) {
        (self.card, self.tip) = (None, None);
        let (Some(helper), Some(data)) = (&self.helper, self.data.take()) else {
            return;
        };
        unsafe {
            let _ = match dropped {
                Some((at, effect)) => helper.Drop(&data, &POINT { x: at.x, y: at.y }, effect),
                None => {
                    // The next program under the pointer has its own words.
                    let _ = hush_drop(&data, false);
                    helper.DragLeave()
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_and_the_words_stay_on_the_display_and_away_from_the_pointer() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        for dpi in [96, 144] {
            for (x, y) in [(500, 400), (995, 400), (500, 795), (999, 799), (0, 0)] {
                let (card, tip) = places(POINT { x, y }, work, (200, 28), dpi);
                for r in [card, tip] {
                    assert!(r.left >= 0 && r.right <= 1000 && r.top >= 0 && r.bottom <= 800);
                    assert!(r.top > y || r.bottom < y);
                }
                assert!(tip.top >= card.bottom || tip.bottom <= card.top);
            }
        }
    }
}
