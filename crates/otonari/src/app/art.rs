//! Covers, loaded once and kept in the size they are shown in.

use std::collections::{HashMap, HashSet};

use iced::Color;
use iced::widget::image::Handle;
use otonari_core::MediaKind;

use crate::link::Link;

/// More than anybody scrolls through. Then what is not on screen is forgotten.
const MOST: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    Row,
    Card,
    Full,
}

impl Size {
    /// The size that lists already show such a thing in.
    pub const fn listed(kind: MediaKind) -> Self {
        match kind {
            MediaKind::Track | MediaKind::Episode => Self::Row,
            _ => Self::Card,
        }
    }

    const fn pixels(self) -> u32 {
        match self {
            Self::Row => 96,
            Self::Card => 360,
            Self::Full => 900,
        }
    }
}

pub type Key = (String, Size);

#[derive(Debug, Clone)]
pub struct Picture {
    pub handle: Handle,
    /// Its overall color.
    pub tint: Color,
}

#[derive(Debug, Default)]
pub struct Covers(HashMap<Key, Option<Picture>>);

impl Covers {
    pub fn get(&self, url: Option<&String>, size: Size) -> Option<&Picture> {
        self.0.get(&(url?.clone(), size))?.as_ref()
    }

    /// Those of `wanted` that nobody loads yet.
    pub fn missing(&mut self, wanted: Vec<Key>) -> Vec<Key> {
        let is_full = self.0.len() > MOST;
        let shown: HashSet<_> = wanted.iter().collect();
        // A few big ones need as much memory as all the others.
        self.0
            .retain(|key, _| shown.contains(key) || !(is_full || key.1 == Size::Full));
        let mut missing = Vec::new();
        for key in wanted {
            if !self.0.contains_key(&key) {
                self.0.insert(key.clone(), None);
                missing.push(key);
            }
        }
        missing
    }

    /// One that could not be loaded keeps its placeholder.
    pub fn insert(&mut self, key: Key, picture: Option<Picture>) {
        self.0.insert(key, picture);
    }
}

pub async fn load(link: Link, key: Key) -> (Key, Option<Picture>) {
    static AT_ONCE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    let _turn = AT_ONCE.acquire().await;
    let (url, size) = key.clone();
    let picture = match link.art(url).await {
        Ok(bytes) => tokio::task::spawn_blocking(move || decode(&bytes, size)).await,
        Err(_) => Ok(None),
    };
    (key, picture.ok().flatten())
}

fn decode(bytes: &[u8], size: Size) -> Option<Picture> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let side = size
        .pixels()
        .min(picture.width().min(picture.height()))
        .max(1);
    let filter = image::imageops::FilterType::Triangle;
    let picture = picture.resize_to_fill(side, side, filter).into_rgba8();
    let tint = tint(picture.pixels().map(|pixel| pixel.0));
    Some(Picture {
        handle: Handle::from_rgba(side, side, picture.into_raw()),
        tint,
    })
}

/// The average, with colorful pixels counting more, so that it does not end up gray.
fn tint(pixels: impl Iterator<Item = [u8; 4]>) -> Color {
    let (mut sum, mut weights) = ([0.0_f32; 3], 0.0_f32);
    for [r, g, b, _] in pixels.step_by(7) {
        let pixel = [r, g, b].map(|channel| f32::from(channel) / 255.0);
        let (low, high) = (r.min(g).min(b), r.max(g).max(b));
        let weight = 0.05 + f32::from(high - low) / 255.0;
        for (sum, channel) in sum.iter_mut().zip(pixel) {
            *sum += channel * weight;
        }
        weights += weight;
    }
    let [r, g, b] = sum.map(|sum| sum / weights.max(f32::EPSILON));
    Color::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let picture = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
        let mut bytes = std::io::Cursor::new(Vec::new());
        picture
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn covers_are_square_and_no_larger_than_shown() {
        let picture = decode(&png(300, 200, [200, 40, 40, 255]), Size::Row).unwrap();
        let Handle::Rgba { width, height, .. } = picture.handle else {
            panic!("not decoded")
        };
        assert_eq!((width, height), (96, 96));
        assert!(picture.tint.r > 0.7 && picture.tint.g < 0.2);
        assert!(decode(b"not a picture", Size::Row).is_none());
    }

    #[test]
    fn each_cover_is_asked_for_once() {
        let mut covers = Covers::default();
        let key = ("a".to_owned(), Size::Row);
        assert_eq!(covers.missing(vec![key.clone(), key.clone()]).len(), 1);
        assert!(covers.missing(vec![key.clone()]).is_empty());
        covers.insert(key.clone(), None);
        assert!(covers.missing(vec![key]).is_empty());
        let many = (0..=MOST).map(|index| (index.to_string(), Size::Row));
        covers.missing(many.collect());
        covers.missing(vec![("b".to_owned(), Size::Row)]);
        assert_eq!(covers.0.len(), 1);
        covers.missing(vec![("big".to_owned(), Size::Full)]);
        covers.missing(vec![("c".to_owned(), Size::Row)]);
        assert_eq!(covers.0.len(), 2, "b and c");
    }
}
