//! Photos of products: from the camera, the photo library, a file or a drop, onto a product. They
//! stay on this till (CAT-010).

use super::errors::describe;
use super::native::native;
use super::state::Till;
use crate::ui::{self, Kind, icons};
use base64::Engine;
use nsh_core::element::{FileDropEvent, ImageSrc};
use nsh_core::geometry::DevicePixels;
use nsh_core::picker::{PickRequest, PickedFile};
use nsh_core::prelude::*;
use nsh_extra::camera::{self, DENIED, PhotoRequest};
use pos_domain::ProductId;
use pos_runtime::{ApiError, api};

/// Larger than a stored photo, so that cutting the middle out loses nothing, and small enough
/// that a hundred of them fit in memory.
const LONGEST_SIDE: i32 = 1024;

/// A file someone gave: its name and its bytes.
pub type Given = (String, Vec<u8>);

/// The picture of a JPEG as this app keeps them.
pub fn shown(jpeg: &[u8]) -> ImageSrc {
    let bytes = base64::engine::general_purpose::STANDARD.encode(jpeg);
    format!("data:image/jpeg;base64,{bytes}").into()
}

/// Lets every picture below find its photo.
pub fn provide(store: Till) {
    ui::Photos::provide(move |photo| async move {
        let found = store
            .ask(move |s| async move { api::product_photo_get(&s, photo.product_id).await })
            .await;
        match found {
            Ok(jpeg) => jpeg.map(|j| shown(&j)),
            Err(e) => {
                tracing::warn!(error = %e, "a photo was not read");
                None
            }
        }
    });
}

/// Pictures from the photo library, or files on a computer. Empty: someone changed their mind.
pub async fn choose(several: bool) -> Vec<Given> {
    let mut request = PickRequest::new(several, 0);
    request.max_dimension = Some(DevicePixels(LONGEST_SIDE));
    pick_images(request).await.into_iter().map(given).collect()
}

fn given(file: PickedFile) -> Given {
    (file.name, file.data.bytes().to_vec())
}

/// The files of a drop that are pictures by their name.
pub async fn dropped(event: &FileDropEvent) -> Vec<Given> {
    let mut all: Vec<Given> = event.files.iter().cloned().map(given).collect();
    let paths: Vec<_> = event
        .uris
        .iter()
        .filter_map(|u| url::Url::parse(u).ok()?.to_file_path().ok())
        .collect();
    let read = background(async move {
        let mut out = Vec::new();
        for path in paths {
            let known = path.extension().is_some_and(|e| {
                ["jpg", "jpeg", "png", "webp"]
                    .iter()
                    .any(|k| e.eq_ignore_ascii_case(k))
            });
            // A large file is refused by its size, not read into memory first.
            let small = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 25 * 1024 * 1024);
            if let (true, true, Ok(bytes)) = (known, small, std::fs::read(&path)) {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                out.push((name, bytes));
            }
        }
        out
    })
    .await;
    all.extend(read.unwrap_or_default());
    all
}

async fn taken(store: Till) -> Option<Given> {
    let mut request = PhotoRequest::default();
    request.max_dimension = Some(DevicePixels(LONGEST_SIDE));
    match camera::take_photo(request).await {
        Ok(photo) => photo.map(|p| (String::new(), p.data.to_vec())),
        Err(e) if e.code.as_deref() == Some(DENIED) => {
            store.notices.problem(t!("common.sale_os_may_not_use_the_camera"));
            None
        }
        Err(e) => {
            tracing::warn!(error = %e, "no photo of a product");
            store
                .notices
                .problem(t!("common.the_camera_did_not_give_a_photo"));
            None
        }
    }
}

/// Turned, cut square and made small, off the engine's thread.
pub async fn prepared(bytes: Vec<u8>) -> Result<Vec<u8>, ApiError> {
    background(async move { api::photo_prepare(&bytes) })
        .await
        .unwrap_or_else(|e| {
            tracing::error!(error = %e, "a picture stopped the till's work on it");
            Err(ApiError::coded(pos_domain::ErrorCode::Internal, "photo"))
        })
}

/// Why a picture was not taken, in words.
pub fn complaint(e: &ApiError) -> String {
    let details = e.details.as_ref();
    let field = details.and_then(|d| d.field.as_deref());
    match (field, details.and_then(|d| d.value.as_deref())) {
        (Some("photo"), Some("tooLarge")) => t!("catalog.that_picture_is_too_large"),
        (Some("photo"), Some("notAnImage")) => t!("catalog.that_file_is_not_a_picture"),
        (Some("photo"), _) => t!("catalog.that_picture_could_not_be_read"),
        _ => describe(e),
    }
}

/// One product's photo while someone changes it. A product that is not saved yet keeps it
/// waiting until it is.
#[derive(Clone, Copy)]
pub struct Sitting {
    store: Till,
    product: Signal<Option<ProductId>>,
    photo: Signal<Option<ImageSrc>>,
    waiting: Stored<Option<Vec<u8>>>,
    busy: Signal<bool>,
}

impl Sitting {
    pub fn new(store: Till, product: Option<ProductId>) -> Self {
        let sitting = Self {
            store,
            product: signal(product),
            photo: signal(None),
            waiting: stored(None),
            busy: signal(false),
        };
        if let Some(id) = product {
            spawn(async move {
                let kept = store
                    .ask(move |s| async move { api::product_photo_get(&s, id).await })
                    .await;
                if let Ok(Some(jpeg)) = kept {
                    sitting.photo.set(Some(shown(&jpeg)));
                }
            });
        }
        sitting
    }

    pub fn photo(self) -> Option<ImageSrc> {
        self.photo.get()
    }

    /// A photo waits for its product to be saved.
    pub fn waits(self) -> bool {
        self.product.with(Option::is_none) && self.photo.with(Option::is_some)
    }

    fn put(self, bytes: Vec<u8>) {
        self.store.start(async move {
            self.busy.try_set(true);
            let done = match prepared(bytes).await {
                Ok(jpeg) => self.keep(jpeg).await,
                Err(e) => Err(e),
            };
            self.busy.try_set(false);
            if let Err(e) = done {
                self.store.notices.problem(complaint(&e));
            }
        });
    }

    async fn keep(self, jpeg: Vec<u8>) -> Result<(), ApiError> {
        let picture = shown(&jpeg);
        match self.product.try_get().flatten() {
            Some(id) => {
                self.store
                    .ask(move |s| async move { api::product_photo_set(&s, id, jpeg).await })
                    .await?;
            }
            None => self.waiting.with(|w| *w = Some(jpeg)),
        }
        self.photo.try_set(Some(picture));
        Ok(())
    }

    /// The product has a number now: a photo that waited goes to it.
    pub fn saved(self, id: ProductId) {
        self.product.set(Some(id));
        if let Some(jpeg) = self.waiting.with(Option::take) {
            self.store.start(async move {
                let set = self
                    .store
                    .ask(move |s| async move { api::product_photo_set(&s, id, jpeg).await })
                    .await;
                if let Err(e) = set {
                    self.store.notices.problem(complaint(&e));
                }
            });
        }
    }

    fn take(self) {
        self.store.start(async move {
            if let Some((_, bytes)) = taken(self.store).await {
                self.put(bytes);
            }
        });
    }

    fn choose(self) {
        self.store.start(async move {
            if let Some((_, bytes)) = choose(false).await.pop() {
                self.put(bytes);
            }
        });
    }

    pub fn drop(self, event: &FileDropEvent) {
        let event = event.clone();
        self.store.start(async move {
            match dropped(&event).await.into_iter().next() {
                Some((_, bytes)) => self.put(bytes),
                None => self
                    .store
                    .notices
                    .problem(t!("catalog.that_file_is_not_a_picture")),
            }
        });
    }

    fn remove(self) {
        self.waiting.with(|w| *w = None);
        let Some(id) = self.product.get_untracked() else {
            self.photo.set(None);
            return;
        };
        self.store.start(async move {
            match self
                .store
                .ask(move |s| async move { api::product_photo_clear(&s, id).await })
                .await
            {
                Ok(()) => {
                    self.photo.try_set(None);
                }
                Err(e) => self.store.report(&e),
            }
        });
    }
}

/// What can be done about the photo, one press each.
pub fn buttons(of: Sitting) -> View {
    let here = native();
    let has = move || of.photo.with(Option::is_some);
    let off = move || of.busy.get();
    ui::row()
        .flex_wrap()
        .gap_2()
        .child(when(
            move || here.has_camera(),
            move || {
                ui::icon_button(
                    Kind::Secondary,
                    icons::CAMERA,
                    || t!("catalog.take_photo"),
                    move || of.take(),
                )
                .disabled(off)
            },
        ))
        .child(
            ui::icon_button(
                Kind::Secondary,
                icons::IMAGE,
                || t!("catalog.choose_photo"),
                move || of.choose(),
            )
            .disabled(off),
        )
        .child(when(has, move || {
            ui::icon_button(
                Kind::Ghost,
                icons::TRASH_2,
                || t!("catalog.remove_photo"),
                move || of.remove(),
            )
            .disabled(off)
        }))
}
